//! Changing single notes of a recorded voice.
//!
//! The pitch is followed through the whole recording and divided into notes.
//! A changed note is put together again from its own periods, set closer or
//! further apart (PSOLA). Each period stays as it is, so the voice keeps its
//! character. Whatever was not changed is not touched at all.

use crate::media::AudioSource;
use crate::tuner::{self, Tuner};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// A sung note. Times are seconds in the source, pitches are MIDI numbers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub from: f64,
    pub to: f64,
    /// As it was sung, in the middle.
    pub sung: f32,
    /// Semitones up or down.
    #[serde(default)]
    pub shift: f32,
    /// How much of its wavering is taken away, 0 to 1.
    #[serde(default)]
    pub steady: f32,
}

impl Note {
    pub fn pitch(&self) -> f32 {
        self.sung + self.shift
    }

    fn middle(&self) -> f64 {
        (self.from + self.to) / 2.0
    }

    /// Two notes in place of one.
    pub fn split(self, at: f64, curve: &Voice) -> Option<[Note; 2]> {
        if at < self.from + SHORTEST || at > self.to - SHORTEST {
            return None;
        }
        let half = |from: f64, to: f64| {
            let sung = curve.middle(from, to).unwrap_or(self.sung);
            Note { from, to, sung, shift: self.shift, steady: self.steady }
        };
        Some([half(self.from, at), half(at, self.to)])
    }
}

/// Shorter notes are not told apart, in seconds.
const SHORTEST: f64 = 0.06;

/// The pitch of a voice over time.
#[derive(Debug)]
pub struct Voice {
    /// Seconds between two measurements.
    pub step: f64,
    /// MIDI numbers. NaN where there is no clear pitch.
    pub pitch: Vec<f32>,
}

impl Voice {
    pub fn of(sound: &AudioSource) -> Voice {
        let rate = sound.rate as f32;
        let hop = tuner::hop(rate);
        let (l, r) = (&sound.channels[0], sound.channels.get(1).unwrap_or(&sound.channels[0]));
        let count = l.len() / hop;
        let mut pitch = vec![f32::NAN; count];
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 9) - 1;
        // Each measurement needs a little of the sound before it.
        const BEFORE: usize = 24;
        // It tells the pitch of a moment that has just passed.
        let late = (0.012 * rate / hop as f32).round() as usize;
        std::thread::scope(|s| {
            let each = count.div_ceil(threads).max(1);
            for (n, part) in pitch.chunks_mut(each).enumerate() {
                s.spawn(move || {
                    let mut tuner = Tuner::new();
                    let from = (n * each + late).saturating_sub(BEFORE);
                    for i in from..(n * each + part.len() + late).min(count) {
                        let at = i * hop..(i + 1) * hop;
                        let found = tuner.listen(&l[at.clone()], &r[at], rate);
                        if let Some(p) = i.checked_sub(n * each + late).and_then(|i| part.get_mut(i)) {
                            *p = found.unwrap_or(f32::NAN);
                        }
                    }
                });
            }
        });
        let mut curve = Voice { step: hop as f64 / rate as f64, pitch };
        curve.clean();
        curve
    }

    /// Removes single wrong measurements.
    fn clean(&mut self) {
        let raw = self.pitch.clone();
        for (i, p) in self.pitch.iter_mut().enumerate() {
            if !p.is_nan() {
                let near = raw[i.saturating_sub(3)..(i + 4).min(raw.len())].iter().copied().filter(|p| !p.is_nan()).collect();
                *p = median(near).unwrap_or(*p);
            }
        }
        for (from, to) in self.runs(1) {
            if ((to - from) as f64) * self.step < 0.03 {
                self.pitch[from..to].fill(f32::NAN);
            }
        }
    }

    /// Stretches with a clear pitch, as places. Gaps shorter than `gap` do not end them.
    fn runs(&self, gap: usize) -> Vec<(usize, usize)> {
        let mut runs: Vec<(usize, usize)> = vec![];
        for (i, _) in self.pitch.iter().enumerate().filter(|(_, p)| !p.is_nan()) {
            match runs.last_mut() {
                Some(r) if i < r.1 + gap => r.1 = i + 1,
                _ => runs.push((i, i + 1)),
            }
        }
        runs
    }

    fn place(&self, t: f64) -> usize {
        ((t / self.step).round().max(0.0) as usize).min(self.pitch.len())
    }

    /// The usual pitch between two times.
    fn middle(&self, from: f64, to: f64) -> Option<f32> {
        let (from, to) = (self.place(from), self.place(to));
        median(self.pitch.get(from..to)?.iter().copied().filter(|p| !p.is_nan()).collect())
    }

    /// Divides the voice into notes. A path through the semitones is looked for
    /// that stays near the voice and changes seldom, so vibrato is one note.
    pub fn notes(&self) -> Vec<Note> {
        /// What a change costs, in semitones times measurements.
        const CHANGE: f32 = 9.0;
        let mut found = vec![];
        for (from, to) in self.runs(6) {
            let voice: Vec<f32> = self.pitch[from..to].iter().scan(0.0, |last, p| {
                *last = if p.is_nan() { *last } else { *p };
                Some(*last)
            }).collect();
            let low = voice.iter().copied().fold(f32::MAX, f32::min).floor() as i32;
            let count = (voice.iter().copied().fold(f32::MIN, f32::max).ceil() as i32 - low + 1) as usize;
            let mut cost = vec![0f32; count];
            let mut came = vec![0u8; count * voice.len()];
            for (i, p) in voice.iter().enumerate() {
                let best = (0..count).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).unwrap_or(0);
                let change = cost[best] + CHANGE;
                for n in 0..count {
                    let stay = cost[n] <= change;
                    came[i * count + n] = if stay { n } else { best } as u8;
                    cost[n] = cost[n].min(change) + (p - (low + n as i32) as f32).abs().min(3.0);
                }
            }
            let mut n = (0..count).min_by(|a, b| cost[*a].total_cmp(&cost[*b])).unwrap_or(0);
            let mut cuts = vec![to];
            for i in (1..voice.len()).rev() {
                let before = came[i * count + n] as usize;
                if before != n && (cuts[cuts.len() - 1] - from - i) as f64 * self.step >= SHORTEST {
                    cuts.push(from + i);
                }
                n = before;
            }
            cuts.push(from);
            cuts.reverse();
            if cuts.len() > 2 && (cuts[1] - cuts[0]) as f64 * self.step < SHORTEST {
                cuts.remove(1);
            }
            for c in cuts.windows(2) {
                let (from, to) = (c[0] as f64 * self.step, c[1] as f64 * self.step);
                // Slides at both ends say little about the note.
                let edge = (to - from) * 0.2;
                if let Some(sung) = self.middle(from + edge, to - edge).filter(|_| to - from >= SHORTEST * 0.8) {
                    found.push(Note { from, to, sung, shift: 0.0, steady: 0.0 });
                }
            }
        }
        found
    }
}

fn median(mut x: Vec<f32>) -> Option<f32> {
    x.sort_by(f32::total_cmp);
    x.get(x.len() / 2).copied()
}

/// All notes, with the changed ones in place of those that were found.
pub fn with_changes(found: &[Note], changed: &[Note]) -> Vec<Note> {
    let mut all: Vec<Note> = found.iter().filter(|n| !changed.iter().any(|c| (c.from..c.to).contains(&n.middle()))).chain(changed).copied().collect();
    all.sort_by(|a, b| a.from.total_cmp(&b.from));
    all
}

/// How far each measurement has to be moved, in semitones.
fn shifts(curve: &Voice, notes: &[Note]) -> Vec<f32> {
    let mut by = vec![0f32; curve.pitch.len()];
    for n in notes {
        let (from, to) = (curve.place(n.from), curve.place(n.to));
        for i in from..to.max(from) {
            let p = curve.pitch[i];
            let off = if p.is_nan() { 0.0 } else { (n.sung - p).clamp(-1.5, 1.5) };
            by[i] = n.shift + n.steady * off;
        }
    }
    // No sudden steps between notes that are sung in one breath.
    for (from, to) in curve.runs(4) {
        for _ in 0..2 {
            let old = by[from..to].to_vec();
            for (i, b) in by[from..to].iter_mut().enumerate() {
                let near = &old[i.saturating_sub(3)..(i + 4).min(old.len())];
                *b = near.iter().sum::<f32>() / near.len() as f32;
            }
        }
    }
    by
}

/// The sound with its changed notes.
pub fn apply(sound: &AudioSource, curve: &Voice, notes: &[Note]) -> AudioSource {
    let mut out = sound.channels.clone();
    let by = shifts(curve, notes);
    let mono: Vec<f32> = (0..sound.channels[0].len()).map(|i| sound.channels.iter().map(|c| c[i]).sum()).collect();
    for (from, to) in curve.runs(4) {
        if by[from..to].iter().any(|b| b.abs() > 0.005) {
            rebuild(sound, &mono, curve, &by, (from, to), &mut out);
        }
    }
    AudioSource::new(out, sound.rate)
}

fn rebuild(sound: &AudioSource, mono: &[f32], curve: &Voice, by: &[f32], run: (usize, usize), out: &mut [Vec<f32>]) {
    let rate = sound.rate as f64;
    let hop = curve.step * rate;
    let place = |at: f64| ((at / hop) as usize).clamp(run.0, run.1 - 1);
    let period = |at: f64| {
        // Short gaps take the pitch from before them.
        let p = curve.pitch[run.0..=place(at)].iter().rev().find(|p| !p.is_nan()).copied().unwrap_or(60.0);
        rate / (440.0 * ((p as f64 - 69.0) / 12.0).exp2())
    };
    let ratio = |at: f64| (by[place(at)] as f64 / 12.0).exp2();
    let (begin, end) = (run.0 as f64 * hop, (run.1 as f64 * hop).min(mono.len() as f64));
    // One mark in each period, all at the same place of the wave.
    let first = period(begin);
    let head = (begin + first) as usize..((begin + 2.0 * first) as usize).min(mono.len());
    let Some(top) = head.max_by(|a, b| mono[*a].abs().total_cmp(&mono[*b].abs())) else { return };
    let mut marks = vec![top as f64];
    while let Some(last) = marks.last().copied() {
        let p = period(last);
        if last + 2.5 * p >= end.min(mono.len() as f64 - 1.0) {
            break;
        }
        marks.push(last + refine(mono, last.round() as usize, p));
    }
    if marks.len() < 4 {
        return;
    }
    let mut pieces: Vec<Vec<f32>> = vec![vec![0.0; mono.len().min(end as usize + 2) - top]; out.len()];
    let len = pieces[0].len();
    let fade = |d: f64| 0.5 + 0.5 * (PI * d.clamp(0.0, 1.0)).cos();
    let (mut at, mut k) = (marks[0], 0);
    let last = marks.len() - 1;
    loop {
        // As far as to the next period in the source, divided by the change.
        let long = marks[(k + 1).min(last)] - marks[(k + 1).min(last) - 1];
        at += long / ratio(at);
        while k < last && (marks[k + 1] - at).abs() <= (marks[k] - at).abs() {
            k += 1;
        }
        if at >= marks[last - 1] {
            break;
        }
        let k = k.max(1);
        let (rise, fall) = (marks[k] - marks[k - 1], marks[k + 1] - marks[k]);
        // More periods in the same time must not make it louder.
        let gain = 1.0 / ratio(at);
        for i in (at - rise).ceil().max(top as f64) as usize..=(at + fall) as usize {
            let d = i as f64 - at;
            let w = (gain * fade(if d < 0.0 { -d / rise } else { d / fall })) as f32;
            if i - top < len {
                for (p, c) in pieces.iter_mut().zip(&sound.channels) {
                    p[i - top] += w * between(c, marks[k] + d);
                }
            }
        }
    }
    keep_level(&mut pieces, sound, top);
    // The untouched sound goes over into this one, and this one back into it.
    let first = marks[1] - marks[0];
    let (back, long) = (marks[last - 2], marks[last - 1] - marks[last - 2]);
    for (o, p) in out.iter_mut().zip(&pieces) {
        for (i, p) in p.iter().enumerate() {
            let t = (top + i) as f64;
            let new = 1.0 - fade((t - back) / long);
            let own = fade((t - marks[0]) / first).max(new);
            let made = if t > back { p * (1.0 - new) as f32 } else { *p };
            o[top + i] = o[top + i] * own as f32 + made;
        }
    }
}

/// Makes the new sound as loud as the old one was at each moment. The partials
/// have moved within the resonances of the mouth, which changes their sum.
fn keep_level(pieces: &mut [Vec<f32>], sound: &AudioSource, top: usize) {
    let block = sound.rate as usize / 50;
    let len = pieces[0].len();
    let power = |x: &[f32]| x.iter().map(|s| s * s).sum::<f32>();
    let (mut old, mut new) = (vec![], vec![]);
    for from in (0..len).step_by(block) {
        let to = (from + block).min(len);
        old.push(sound.channels.iter().map(|c| power(&c[top + from..top + to])).sum::<f32>());
        new.push(pieces.iter().map(|p| power(&p[from..to])).sum::<f32>());
    }
    let around = |x: &[f32], i: usize| x[i.saturating_sub(2)..(i + 3).min(x.len())].iter().sum::<f32>();
    let gain: Vec<f32> = (0..old.len()).map(|i| ((around(&old, i) + 1e-9) / (around(&new, i) + 1e-9)).sqrt().clamp(0.4, 2.5)).collect();
    for p in pieces {
        for (i, s) in p.iter_mut().enumerate() {
            let at = (i as f32 / block as f32 - 0.5).clamp(0.0, (gain.len() - 1) as f32);
            let (k, t) = (at as usize, at.fract());
            *s *= gain[k] + (gain[(k + 1).min(gain.len() - 1)] - gain[k]) * t;
        }
    }
}

/// Length of the period that begins at `at`, near `guess`: where the sound is
/// most like it was one period earlier.
fn refine(x: &[f32], at: usize, guess: f64) -> f64 {
    let half = (guess / 2.0) as usize;
    let (low, high) = ((guess * 0.9) as usize, (guess * 1.1).ceil() as usize);
    let from = at.saturating_sub(half);
    let long = 2 * half;
    if from + high + long + 1 > x.len() {
        return guess;
    }
    let here = &x[from..from + long];
    let like: Vec<f32> = (low..=high).map(|lag| {
        let there = &x[from + lag..from + lag + long];
        let (both, power) = here.iter().zip(there).fold((0f32, 1e-9f32), |(b, p), (a, c)| (b + a * c, p + c * c));
        both / power.sqrt()
    }).collect();
    let best = (0..like.len()).max_by(|a, b| like[*a].total_cmp(&like[*b])).unwrap_or(0);
    if best == 0 || best + 1 == like.len() {
        return guess;
    }
    let (a, b, c) = (like[best - 1], like[best], like[best + 1]);
    let bend = a - 2.0 * b + c;
    (low + best) as f64 + if bend < 0.0 { (0.5 * (a - c) / bend) as f64 } else { 0.0 }
}

const TAPS: usize = 16;
const PHASES: usize = 512;

/// The sound between two samples.
fn between(x: &[f32], at: f64) -> f32 {
    static TABLE: std::sync::LazyLock<Vec<[f32; TAPS]>> = std::sync::LazyLock::new(|| {
        (0..=PHASES).map(|p| std::array::from_fn(|i| {
            let d = i as f64 - (TAPS / 2 - 1) as f64 - p as f64 / PHASES as f64;
            let sinc = if d.abs() < 1e-9 { 1.0 } else { (PI * d).sin() / (PI * d) };
            (sinc * (0.5 + 0.5 * (PI * d / (TAPS / 2) as f64).cos())) as f32
        })).collect()
    });
    let whole = at.floor();
    let taps = &TABLE[((at - whole) * PHASES as f64).round() as usize];
    let from = whole as i64 - (TAPS / 2 - 1) as i64;
    if from < 0 || from as usize + TAPS > x.len() {
        return x.get(at.round().max(0.0) as usize).copied().unwrap_or(0.0);
    }
    x[from as usize..][..TAPS].iter().zip(taps).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// Sings the notes, each for a time, through the resonances of a mouth.
    pub fn sing(rate: u32, notes: &[(f64, f64)], vibrato: f64) -> AudioSource {
        let (mut x, mut phase) = (vec![], 0.0f64);
        for (note, long) in notes {
            for i in 0..(long * rate as f64) as usize {
                let t = i as f64 / rate as f64;
                if *note == 0.0 {
                    x.push(0.0);
                    continue;
                }
                let f = 440.0 * ((note + vibrato * (TAU * 5.5 * t).sin() - 69.0) / 12.0).exp2();
                phase += f / rate as f64;
                let s: f64 = (1..=20).map(|h| {
                    let at = f * h as f64;
                    let mouth = 1.0 / (1.0 + ((at - 700.0) / 150.0).powi(2)) + 0.5 / (1.0 + ((at - 1200.0) / 200.0).powi(2)) + 0.03;
                    mouth * (TAU * (phase * h as f64).fract()).sin()
                }).sum();
                x.push((s * 0.2 * (t.min(long - t) / 0.02).min(1.0)) as f32);
            }
        }
        AudioSource::new(vec![x], rate)
    }

    fn level(s: &AudioSource, from: f64, to: f64) -> f32 {
        let x = &s.channels[0][(from * s.rate as f64) as usize..(to * s.rate as f64) as usize];
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn notes_are_found() {
        for rate in [44100, 48000] {
            let song = sing(rate, &[(0.0, 0.3), (57.3, 0.5), (59.0, 0.4), (60.0, 0.6), (0.0, 0.2), (64.0, 0.12), (52.0, 0.7)], 0.45);
            let found = Voice::of(&song).notes();
            let want = [(0.3, 0.8, 57.3), (0.8, 1.2, 59.0), (1.2, 1.8, 60.0), (2.0, 2.12, 64.0), (2.12, 2.82, 52.0)];
            assert_eq!(found.len(), want.len(), "{found:#?}");
            for (n, w) in found.iter().zip(want) {
                assert!((n.from - w.0).abs() < 0.045 && (n.to - w.1).abs() < 0.045 && (n.sung - w.2).abs() < 0.4, "{n:?} {w:?}");
            }
        }
        assert!(Voice::of(&AudioSource::new(vec![vec![0.0; 48000]], 48000)).notes().is_empty());
        assert!(Voice::of(&AudioSource::new(vec![vec![0.0; 10]], 48000)).notes().is_empty());
    }

    #[test]
    fn one_note_moves_and_the_others_stay() {
        let song = sing(48000, &[(0.0, 0.2), (57.0, 0.6), (0.0, 0.2), (60.0, 0.6), (0.0, 0.2), (62.0, 0.6), (0.0, 0.2)], 0.0);
        let curve = Voice::of(&song);
        let found = curve.notes();
        assert_eq!(found.len(), 3);
        for shift in [-7.0, -2.0, -0.4, 0.3, 1.0, 3.0, 7.0] {
            let made = apply(&song, &curve, &[Note { shift, ..found[1] }]);
            let new = Voice::of(&made).notes();
            assert_eq!(new.len(), 3, "{shift}: {new:?}");
            // This plain voice is so strong in its second partial that it may be read an octave higher.
            let off = (new[1].sung - found[1].sung - shift + 6.0).rem_euclid(12.0) - 6.0;
            assert!(off.abs() < 0.03, "{shift}: {} from {}", new[1].sung, found[1].sung);
            let change = 20.0 * (level(&made, 1.1, 1.5) / level(&song, 1.1, 1.5)).log10();
            assert!(change.abs() < 1.0, "{shift}: {change} dB");
            let same = |t: std::ops::Range<usize>| made.channels[0][t.clone()] == song.channels[0][t];
            assert!(same(0..45_000) && same(80_000..115_200), "{shift}");
            // No clicks: no step larger than those of the voice itself.
            let step = |s: &AudioSource| s.channels[0].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(step(&made) < step(&song) * 1.8, "{shift}: {} {}", step(&made), step(&song));
        }
    }

    #[test]
    fn neighbours_in_one_breath_stay_in_tune_and_wavering_goes() {
        let song = sing(48000, &[(57.0, 0.7), (60.0, 0.7), (57.0, 0.7)], 0.4);
        let curve = Voice::of(&song);
        let found = curve.notes();
        assert_eq!(found.len(), 3, "{found:?}");
        let made = apply(&song, &curve, &[Note { shift: -1.0, steady: 1.0, ..found[1] }]);
        let new = Voice::of(&made);
        let spread = |c: &Voice, from: f64, to: f64| {
            let p = &c.pitch[c.place(from)..c.place(to)];
            p.iter().copied().fold(f32::MIN, f32::max) - p.iter().copied().fold(f32::MAX, f32::min)
        };
        assert!(spread(&curve, 0.85, 1.25) > 0.6 && spread(&new, 0.85, 1.25) < 0.25, "{} {}", spread(&curve, 0.85, 1.25), spread(&new, 0.85, 1.25));
        assert!((new.middle(0.85, 1.25).unwrap() - 59.0).abs() < 0.1);
        for (from, to) in [(0.1, 0.6), (1.5, 1.9)] {
            assert!((new.middle(from, to).unwrap() - curve.middle(from, to).unwrap()).abs() < 0.05);
        }
        let [a, b] = found[0].split(0.35, &curve).unwrap();
        assert!(a.to == b.from && with_changes(&found, &[a, b]).len() == 4);
        assert!(found[0].split(0.01, &curve).is_none());
    }

    #[test]
    fn a_whole_song_takes_seconds() {
        let song = sing(48000, &[(57.0, 0.5), (0.0, 0.1), (60.0, 0.4)].repeat(30), 0.2);
        let start = std::time::Instant::now();
        let curve = Voice::of(&song);
        let heard = start.elapsed();
        let all: Vec<Note> = curve.notes().into_iter().map(|n| Note { shift: 1.0, ..n }).collect();
        apply(&song, &curve, &all);
        println!("30 s: heard in {heard:?}, changed in {:?}", start.elapsed() - heard);
        assert!(start.elapsed().as_secs() < 10);
    }
}
