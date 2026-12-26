//! Changing the speed and the key of a sound apart from each other, and
//! finding out what key it is in.

use crate::media::{AudioSource, resample};
use crate::spectrum::Fft;
use std::f32::consts::TAU;

/// `speed` 2 takes half the time. `pitch` is in semitones.
pub fn change(sound: &AudioSource, pitch: f64, speed: f64) -> AudioSource {
    let up = (pitch / 12.0).exp2();
    let long = sound.channels.first().map_or(0, |c| c.len());
    let len = (long as f64 / speed).round() as usize;
    let mut out = vec![];
    for pair in sound.channels.chunks(2) {
        // Longer by as much as reading it faster makes it shorter again.
        let stretched = stretch(pair, up / speed, sound.rate);
        for ch in stretched.into_iter().take(pair.len()) {
            const BASE: f64 = 1_000_000.0;
            let mut ch = resample(ch, (up * BASE).round() as u32, BASE as u32);
            ch.resize(len, 0.0);
            out.push(ch);
        }
    }
    AudioSource::new(out, sound.rate)
}

/// A phase vocoder. Around each partial the phases stay locked to it, and both
/// channels turn by the same angle, so neither attacks nor the stereo picture
/// fall apart.
fn stretch(input: &[Vec<f32>], factor: f64, rate: u32) -> [Vec<f32>; 2] {
    let left = &input[0];
    let right = input.get(1);
    if (factor - 1.0).abs() < 1e-9 {
        return [left.clone(), right.unwrap_or(left).clone()];
    }
    let size = (4096 * (rate as usize).div_ceil(50_000)).next_power_of_two();
    let (hop, bins) = (size / 4, size / 2 + 1);
    let fft = Fft::new(size);
    let window: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()).collect();
    let len = (left.len() as f64 * factor).round() as usize;
    let mut out = [vec![0f32; len + size], vec![0f32; len + size]];
    // Both channels travel as one complex signal.
    let load = |from: i64, x: &mut [[f32; 2]]| {
        for (i, x) in x.iter_mut().enumerate() {
            let at = from + i as i64;
            let get = |c: &Vec<f32>| if at >= 0 { c.get(at as usize).copied().unwrap_or(0.0) } else { 0.0 };
            *x = [get(left) * window[i], right.map_or(0.0, get) * window[i]];
        }
        fft.run(x, false);
    };
    let mirror = |k: usize| (size - k) % size;
    let split = |x: &[[f32; 2]], k: usize| {
        let ([a, b], [c, d]) = (x[k], x[mirror(k)]);
        [[(a + c) / 2.0, (b - d) / 2.0], [(b + d) / 2.0, (c - a) / 2.0]]
    };
    let power = |x: [f32; 2]| x[0] * x[0] + x[1] * x[1];
    let zero = vec![[0f32; 2]; size];
    let (mut now, mut before, mut made) = (zero.clone(), zero.clone(), zero);
    let mut loud = vec![0f32; bins];
    let mut turn = vec![[1f32, 0.0]; bins];
    let mut peaks: Vec<usize> = vec![];
    let mut attack = false;
    for m in 0..(len + size / 2) / hop + 1 {
        let to = (m * hop) as i64 - size as i64 / 2;
        let from = ((m * hop) as f64 / factor).round() as i64 - size as i64 / 2;
        load(from, &mut now);
        load(from - hop as i64, &mut before);
        let (mut risen, mut total) = (0.0, 1e-9);
        for (k, loud) in loud.iter_mut().enumerate() {
            let sum = |x: &[[f32; 2]]| split(x, k).into_iter().map(power).sum::<f32>();
            *loud = sum(&now);
            let (a, b) = (loud.sqrt(), sum(&before).sqrt());
            risen += (a - b).max(0.0);
            total += a;
        }
        peaks.clear();
        peaks.extend((0..bins).filter(|k| {
            let near = &loud[k.saturating_sub(2)..(k + 3).min(bins)];
            loud[*k] > 0.0 && near.iter().all(|l| *l <= loud[*k])
        }));
        // An attack starts afresh, with its phases as they were played.
        let sudden = risen > 0.5 * total;
        if m == 0 || sudden && !attack {
            turn.fill([1.0, 0.0]);
        } else {
            let mut from = 0;
            for (i, k) in peaks.iter().enumerate() {
                let end = peaks.get(i + 1).map_or(bins, |n| (k + n) / 2 + 1);
                // How far the partial has turned since one step earlier, added to
                // where the last step left it.
                let (old, last, new) = (split(&before, *k), split(&made, *k), split(&now, *k));
                let c = (power(new[1]) > power(new[0])) as usize;
                let z = [last[c][0] * old[c][0] + last[c][1] * old[c][1], last[c][1] * old[c][0] - last[c][0] * old[c][1]];
                let size = power(z).sqrt();
                let z = if size > 1e-20 { [z[0] / size, z[1] / size] } else { [1.0, 0.0] };
                turn[from..end].fill(z);
                from = end;
            }
        }
        attack = sudden;
        for k in 0..size {
            let [x, y] = now[k];
            let [c, mut s] = turn[k.min(size - k)];
            if k > size / 2 {
                s = -s;
            }
            // The ends of the spectrum have no imaginary part to turn into.
            made[k] = if k == 0 || k == size / 2 { [x, y] } else { [x * c - y * s, x * s + y * c] };
        }
        before.copy_from_slice(&made);
        fft.run(&mut before, true);
        for i in 0..size {
            let at = to + i as i64;
            if at >= 0 && (at as usize) < out[0].len() {
                let w = window[i] / (1.5 * size as f32);
                out[0][at as usize] += before[i][0] * w;
                out[1][at as usize] += before[i][1] * w;
            }
        }
    }
    out.iter_mut().for_each(|o| o.truncate(len));
    out
}

/// Which notes a key uses, from listening tests by Krumhansl.
const MAJOR: [f32; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f32; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Key {
    /// Index into `tuner::KEYS`.
    pub note: usize,
    pub minor: bool,
}

impl Key {
    pub fn name(self) -> String {
        format!("{}{}", crate::tuner::KEYS[self.note], if self.minor { "m" } else { "" })
    }
}

/// The key of some parts of sounds, given in seconds.
pub fn find_key(parts: &[(std::sync::Arc<AudioSource>, f64, f64)]) -> Option<Key> {
    let mut notes = [0f32; 12];
    for (sound, from, to) in parts {
        let rate = sound.rate as f32;
        let size = if sound.rate > 50_000 { 16384 } else { 8192 };
        let fft = Fft::new(size);
        let window: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()).collect();
        let long = sound.channels.first().map_or(0, |c| c.len());
        let (mut at, end) = ((from * rate as f64) as usize, ((to * rate as f64) as usize).min(long));
        let mut x = vec![[0f32; 2]; size];
        while at + size <= end {
            for (i, x) in x.iter_mut().enumerate() {
                *x = [sound.channels.iter().map(|c| c[at + i]).sum::<f32>() * window[i], 0.0];
            }
            fft.run(&mut x, false);
            let bin = rate / size as f32;
            let level = |k: usize| x[k][0].hypot(x[k][1]);
            let mut found = [0f32; 12];
            for k in (65.0 / bin) as usize + 1..(2000.0 / bin) as usize {
                let (a, b, c) = (level(k - 1), level(k), level(k + 1));
                if b <= a || b < c || b < 1e-3 {
                    continue;
                }
                let place = k as f32 + 0.5 * (a - c) / (a - 2.0 * b + c);
                let note = 69.0 + 12.0 * (place * bin / 440.0).log2();
                if (note - note.round()).abs() < 0.4 {
                    found[note.round() as usize % 12] += b.sqrt();
                }
            }
            let sum: f32 = found.iter().sum();
            if sum > 0.0 {
                notes.iter_mut().zip(found).for_each(|(n, f)| *n += f / sum);
            }
            at += size;
        }
    }
    if notes.iter().sum::<f32>() <= 0.0 {
        return None;
    }
    let likeness = |note: usize, profile: &[f32; 12]| {
        let mean = |x: &[f32; 12]| x.iter().sum::<f32>() / 12.0;
        let (a, b) = (mean(&notes), mean(profile));
        let (mut both, mut one, mut two) = (0.0, 0.0, 0.0);
        for i in 0..12 {
            let (x, y) = (notes[(note + i) % 12] - a, profile[i] - b);
            (both, one, two) = (both + x * y, one + x * x, two + y * y);
        }
        both / (one * two).sqrt().max(1e-12)
    };
    let all = (0..12).flat_map(|note| [(note, false), (note, true)]);
    all.map(|(note, minor)| (likeness(note, if minor { &MINOR } else { &MAJOR }), Key { note, minor }))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sine(freq: f32, seconds: f32) -> Vec<f32> {
        (0..(48000.0 * seconds) as usize).map(|i| (TAU * (freq * i as f32 / 48000.0).fract()).sin() * 0.4).collect()
    }

    #[test]
    fn key_and_speed_change_apart_from_each_other() {
        let sound = AudioSource::new(vec![sine(440.0, 3.0), sine(660.0, 3.0)], 48000);
        for (pitch, speed) in [(3.0, 1.0), (-5.0, 1.0), (0.0, 0.8), (0.0, 1.5), (2.0, 0.9)] {
            let out = change(&sound, pitch, speed);
            assert_eq!(out.channels[0].len(), (144_000.0 / speed).round() as usize);
            for (ch, freq) in out.channels.iter().zip([440.0, 660.0]) {
                let part = &ch[24_000..72_000];
                let ups = part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64;
                let want = freq * (pitch / 12.0).exp2();
                assert!((ups - want).abs() < 2.0, "{pitch} {speed}: {ups} for {want}");
                let level = (part.iter().map(|s| s * s).sum::<f32>() / 24_000.0).sqrt();
                assert!((level - 0.4).abs() < 0.02, "{pitch} {speed}: {level}");
                // A steady tone stays steady.
                let peaks: Vec<f32> = part.chunks(480).map(|c| c.iter().fold(0f32, |m, s| m.max(s.abs()))).collect();
                assert!(peaks.iter().all(|p| (p - 0.4).abs() < 0.03), "{pitch} {speed}");
            }
        }
    }

    #[test]
    fn attacks_and_the_stereo_picture_stay() {
        let mut hit = vec![0f32; 144_000];
        for (i, s) in hit[48_000..52_000].iter_mut().enumerate() {
            *s = (TAU * 700.0 * i as f32 / 48000.0).sin() * (-(i as f32) / 900.0).exp();
        }
        let other = hit.iter().map(|s| -s * 0.5).collect();
        let out = change(&AudioSource::new(vec![hit, other], 48000), 0.0, 0.5);
        let ch = &out.channels[0];
        let top = (0..ch.len()).max_by(|a, b| ch[*a].abs().total_cmp(&ch[*b].abs())).unwrap();
        assert!((95_000..98_000).contains(&top) && ch[top].abs() > 0.5, "{top} {}", ch[top]);
        assert!(ch.iter().zip(&out.channels[1]).all(|(l, r)| (l * 0.5 + r).abs() < 1e-3));
    }

    #[test]
    fn finds_the_key_of_chords() {
        let chord = |notes: [i32; 3]| {
            let mut s = vec![0f32; 48000];
            for n in notes {
                for h in 1..5 {
                    let f = 440.0 * ((n - 69) as f32 / 12.0).exp2() * h as f32;
                    s.iter_mut().zip(sine(f, 1.0)).for_each(|(s, x)| *s += x * 0.3 / h as f32);
                }
            }
            s
        };
        let song = |chords: [[i32; 3]; 4]| Arc::new(AudioSource::new(vec![chords.into_iter().flat_map(chord).collect()], 48000));
        let (c, g, am, f) = ([60, 64, 67], [59, 62, 67], [57, 60, 64], [57, 60, 65]);
        let (dm, e) = ([57, 62, 65], [56, 59, 64]);
        let major = song([c, f, g, c]);
        assert_eq!(find_key(&[(major.clone(), 0.0, 4.0)]).unwrap().name(), "C");
        assert_eq!(find_key(&[(song([am, dm, e, am]), 0.0, 4.0)]).unwrap().name(), "Am");
        let up = Arc::new(change(&major, 2.0, 1.0));
        assert_eq!(find_key(&[(up, 0.0, 4.0)]).unwrap().name(), "D");
        assert_eq!(find_key(&[(Arc::new(AudioSource::new(vec![vec![0.0; 48000]], 48000)), 0.0, 1.0)]), None);
    }
}
