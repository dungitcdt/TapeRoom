//! Pitch correction for one voice at a time.
//!
//! The pitch is measured 200 times a second (YIN). The sound is then read from
//! a short memory a little faster or slower than it is written, and the reader
//! steps over or repeats whole periods to stay close behind. That needs only a
//! few milliseconds, so it can be used while singing.

const LOWEST: f32 = 70.0;
const HIGHEST: f32 = 1000.0;
/// Samples kept per channel, a power of two: several periods at 192 kHz.
const SIZE: usize = 16384;
/// Longest stretch looked at for the pitch, at the reduced rate.
const LOOK: usize = 640;
/// The reader keeps at least this distance from the newest sample.
const CLOSE: f32 = 64.0;
/// Usual distance of the reader, reported as the delay of the effect.
pub const DELAY: usize = 128;

pub const KEYS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
pub const SCALES: [&str; 5] = ["Chromatic", "Major", "Minor", "Penta maj", "Penta min"];
/// Notes of each scale above its key, one bit each.
const NOTES: [u16; 5] = [0b1111_1111_1111, 0b1010_1011_0101, 0b0101_1010_1101, 0b0010_1001_0101, 0b0100_1010_1001];

/// Samples from one measurement to the next.
pub fn hop(rate: f32) -> usize {
    (rate / 200.0) as usize
}

pub struct Settings {
    pub key: usize,
    pub scale: usize,
    /// Time to reach the right note, in ms.
    pub speed: f32,
    /// How much of the error is corrected, 0 to 1.
    pub amount: f32,
    /// Frequency of the A above middle C.
    pub a4: f32,
}

pub struct Tuner {
    ring: [Vec<f32>; 2],
    at: usize,
    /// Mono at a lower rate, newest last after `look` is filled from it.
    small: [f32; LOOK],
    small_at: usize,
    sum: f32,
    summed: usize,
    wait: usize,
    /// Length of one period in samples; the last known one while unvoiced.
    period: f32,
    voiced: bool,
    /// A leap in pitch counts once it is seen twice.
    leap: bool,
    /// Note sung and note wanted, as MIDI numbers.
    note: f32,
    target: Option<i32>,
    shift: f32,
    ratio: f32,
    lag: f32,
    /// Second reader during a step: distance, samples left, samples in all.
    next: Option<(f32, usize, usize)>,
}

impl Tuner {
    pub fn new() -> Self {
        Tuner {
            ring: [vec![0.0; SIZE], vec![0.0; SIZE]],
            at: 0,
            small: [0.0; LOOK],
            small_at: 0,
            sum: 0.0,
            summed: 0,
            wait: 0,
            period: 0.0,
            voiced: false,
            leap: false,
            note: 0.0,
            target: None,
            shift: 0.0,
            ratio: 1.0,
            lag: DELAY as f32,
            next: None,
        }
    }

    /// Note sung and correction in semitones, while there is a clear pitch.
    pub fn reading(&self) -> Option<(f32, f32)> {
        self.voiced.then_some((self.note, self.shift))
    }

    pub fn run(&mut self, l: &mut [f32], r: &mut [f32], rate: f32, set: &Settings) {
        let factor = ((rate / 16000.0).round() as usize).max(1);
        let hop = hop(rate);
        for (l, r) in l.iter_mut().zip(r) {
            self.keep(*l, *r, factor);
            self.wait += 1;
            if self.wait >= hop {
                self.wait = 0;
                self.follow(rate, factor, hop, set);
            }
            // Smooth between two measurements.
            self.ratio += ((self.shift / 12.0).exp2() - self.ratio) * 0.02;
            (*l, *r) = self.read(rate);
        }
    }

    fn keep(&mut self, l: f32, r: f32, factor: usize) {
        self.at = (self.at + 1) % SIZE;
        // One bad sample must not stay in the memory.
        self.ring[0][self.at] = if l.is_finite() { l } else { 0.0 };
        self.ring[1][self.at] = if r.is_finite() { r } else { 0.0 };
        self.sum += self.ring[0][self.at] + self.ring[1][self.at];
        self.summed += 1;
        if self.summed >= factor {
            self.small[self.small_at] = self.sum / factor as f32;
            self.small_at = (self.small_at + 1) % LOOK;
            (self.sum, self.summed) = (0.0, 0);
        }
    }

    /// Only tells the note at the end of some sound, as a MIDI number.
    pub fn listen(&mut self, l: &[f32], r: &[f32], rate: f32) -> Option<f32> {
        let factor = ((rate / 16000.0).round() as usize).max(1);
        l.iter().zip(r).for_each(|(l, r)| self.keep(*l, *r, factor));
        self.measure(rate, factor).map(|p| 69.0 + 12.0 * (rate / p / 440.0).log2())
    }

    fn follow(&mut self, rate: f32, factor: usize, hop: usize, set: &Settings) {
        let found = self.measure(rate, factor);
        if let Some(period) = found {
            let leap = self.voiced && !(0.75..1.33).contains(&(period / self.period));
            if leap && !self.leap {
                self.leap = true;
                return;
            }
            (self.period, self.voiced, self.leap) = (period, true, false);
            self.note = 69.0 + 12.0 * (rate / period / set.a4).log2();
            let target = nearest(self.note, set.key, set.scale, self.target);
            self.target = Some(target);
            let want = (target as f32 - self.note) * set.amount;
            let step = if set.speed < 1.0 { 1.0 } else { 1.0 - (-(hop as f32) / (set.speed * 0.001 * rate)).exp() };
            self.shift += (want - self.shift) * step;
        } else {
            // Breath and consonants pass as they are.
            (self.voiced, self.leap, self.target) = (false, false, None);
            self.shift *= 0.7;
        }
    }

    /// Length of a period in samples, if the sound has a clear pitch.
    fn measure(&self, rate: f32, factor: usize) -> Option<f32> {
        let small_rate = rate / factor as f32;
        let longest = ((small_rate / LOWEST) as usize).min(LOOK / 2 - 1);
        let shortest = ((small_rate / HIGHEST) as usize).max(2);
        let mut look = [0f32; LOOK];
        for (i, s) in look.iter_mut().enumerate() {
            *s = self.small[(self.small_at + i) % LOOK];
        }
        let window = ((small_rate * 0.018) as usize).min(LOOK - longest);
        let now = &look[LOOK - window..];
        if now.iter().map(|s| s * s).sum::<f32>() / (window as f32) < 4e-7 {
            return None;
        }
        // Difference to the sound one lag earlier, against the average so far.
        let mut even = [1f32; LOOK / 2];
        let mut total = 0.0;
        for lag in 1..=longest {
            let then = &look[LOOK - window - lag..LOOK - lag];
            let d: f32 = now.iter().zip(then).map(|(a, b)| (a - b) * (a - b)).sum();
            total += d;
            even[lag] = if total > 0.0 { d * lag as f32 / total } else { 1.0 };
        }
        let mut lag = (shortest..longest).find(|i| even[*i] < 0.15).or_else(|| {
            (shortest..longest).min_by(|a, b| even[*a].total_cmp(&even[*b])).filter(|i| even[*i] < 0.3)
        })?;
        while lag + 1 < longest && even[lag + 1] < even[lag] {
            lag += 1;
        }
        // Once more around that place with every sample.
        let (from, to) = ((lag - 1) * factor, (lag + 1) * factor);
        let window = window * factor;
        let mono = |back: usize| {
            let i = (self.at + SIZE - back) % SIZE;
            self.ring[0][i] + self.ring[1][i]
        };
        let apart = |lag: usize| (0..window).map(|i| (mono(i) - mono(i + lag)).powi(2)).sum::<f32>();
        let mut best = (from, f32::MAX);
        let mut all = [0f32; 64];
        let from = from.max(1);
        for lag in from..=to.min(from + 63) {
            let d = apart(lag);
            all[lag - from] = d;
            if d < best.1 {
                best = (lag, d);
            }
        }
        let i = best.0 - from.min(best.0);
        let mut period = best.0 as f32;
        if i > 0 && best.0 < to {
            let (a, b, c) = (all[i - 1], all[i], all[i + 1]);
            let bend = a - 2.0 * b + c;
            if bend > 0.0 {
                period += (0.5 * (a - c) / bend).clamp(-0.5, 0.5);
            }
        }
        Some(period)
    }

    fn read(&mut self, rate: f32) -> (f32, f32) {
        let drift = 1.0 - self.ratio;
        self.lag = (self.lag + drift).clamp(3.0, SIZE as f32 - 8.0);
        if let Some((lag, left, all)) = &mut self.next {
            *lag = (*lag + drift).clamp(3.0, SIZE as f32 - 8.0);
            *left -= 1;
            let (lag, share, done) = (*lag, *left as f32 / *all as f32, *left == 0);
            let (a, b) = (self.sample(self.lag), self.sample(lag));
            if done {
                (self.lag, self.next) = (lag, None);
            }
            return (b.0 + (a.0 - b.0) * share, b.1 + (a.1 - b.1) * share);
        }
        let period = if self.period > 0.0 { self.period } else { rate * 0.005 };
        let to = if self.lag < CLOSE {
            Some(self.lag + period)
        } else if self.lag > CLOSE + period + 16.0 {
            Some(self.lag - period)
        } else {
            None
        };
        if let Some(to) = to {
            let all = (period * 0.5).clamp(32.0, rate * 0.005) as usize;
            self.next = Some((to, all, all));
        }
        self.sample(self.lag)
    }

    /// Sound `lag` samples ago, on a curve through its four neighbours.
    fn sample(&self, lag: f32) -> (f32, f32) {
        let whole = lag as usize;
        let t = lag - whole as f32;
        let one = |ring: &[f32]| {
            let [a, b, c, d] = std::array::from_fn(|i| ring[(self.at + SIZE + 1 - whole - i) % SIZE]);
            let (m, n) = ((c - a) * 0.5, (d - b) * 0.5);
            ((2.0 * (b - c) + m + n) * t + 3.0 * (c - b) - 2.0 * m - n) * t * t + m * t + b
        };
        (one(&self.ring[0]), one(&self.ring[1]))
    }
}

/// The closest note of a scale. The present one is kept until another is
/// clearly closer, so that a note between two does not flutter.
pub fn nearest(note: f32, key: usize, scale: usize, present: Option<i32>) -> i32 {
    let allowed = |n: i32| NOTES[scale.min(4)] >> (n - key as i32).rem_euclid(12) & 1 == 1;
    let middle = note.round() as i32;
    let far = |n: &i32| (*n as f32 - note).abs();
    let best = (middle - 3..=middle + 3).filter(|n| allowed(*n)).min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(middle);
    present.filter(|p| allowed(*p) && far(p) < far(&best) + 0.2).unwrap_or(best)
}

pub fn note_name(note: i32) -> String {
    format!("{}{}", KEYS[note.rem_euclid(12) as usize], note.div_euclid(12) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const EXACT: Settings = Settings { key: 0, scale: 0, speed: 0.0, amount: 1.0, a4: 440.0 };

    /// A voice-like tone: overtones that get weaker, with a wandering pitch.
    fn voice(rate: f32, n: usize, freq: impl Fn(f32) -> f32) -> Vec<f32> {
        let mut phase = 0.0;
        (0..n)
            .map(|i| {
                phase = (phase + freq(i as f32 / rate) / rate) % 1.0;
                (1..=8).map(|h| (TAU * phase * h as f32).sin() / h as f32).sum::<f32>() * 0.2
            })
            .collect()
    }

    fn tune(input: &[f32], rate: f32, set: &Settings) -> Vec<f32> {
        let mut t = Tuner::new();
        let (mut l, mut r) = (input.to_vec(), input.to_vec());
        for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            t.run(l, r, rate, set);
        }
        assert_eq!(l, r);
        l
    }

    /// Pitch of the end of a sound, counted over many periods.
    fn pitch(s: &[f32], rate: f32) -> f32 {
        let rises: Vec<f32> = s.windows(2).enumerate().filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0).map(|(i, w)| i as f32 - w[0] / (w[1] - w[0])).collect();
        rate * (rises.len() - 1) as f32 / (rises.last().unwrap() - rises[0])
    }

    fn cents(a: f32, b: f32) -> f32 {
        1200.0 * (a / b).log2()
    }

    #[test]
    fn off_notes_land_on_the_scale() {
        for rate in [44100.0, 48000.0, 96000.0] {
            for (sung, wanted) in [(85.0, 87.307), (142.0, 138.591), (225.0, 220.0), (452.0, 440.0), (600.0, 587.33), (860.0, 880.0)] {
                let n = rate as usize;
                let out = tune(&voice(rate, n, |_| sung), rate, &EXACT);
                let got = pitch(&out[n / 2..], rate);
                assert!(cents(got, wanted).abs() < 5.0, "{rate}: {sung} became {got}, not {wanted}");
            }
        }
        // F sharp is not in C major.
        let major = Settings { scale: 1, ..EXACT };
        let out = tune(&voice(48000.0, 48000, |_| 372.0), 48000.0, &major);
        assert!(cents(pitch(&out[24000..], 48000.0), 391.995).abs() < 5.0);
    }

    #[test]
    fn steps_are_not_heard() {
        // Clean input has no jump between samples larger than this.
        let input = voice(48000.0, 96000, |_| 226.0);
        let most = |s: &[f32]| s.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let out = tune(&input, 48000.0, &EXACT);
        assert!(most(&out[4000..]) < most(&input) * 1.15, "{} {}", most(&out[4000..]), most(&input));
        let level = |s: &[f32]| (s.iter().map(|s| s * s).sum::<f32>() / s.len() as f32).sqrt();
        assert!((level(&out[4000..]) / level(&input) - 1.0).abs() < 0.03);
    }

    #[test]
    fn a_wavering_note_gets_steady_and_noise_passes() {
        let input = voice(48000.0, 96000, |t| 220.0 * (0.35 * (TAU * 5.0 * t).sin() / 12.0).exp2());
        let spread = |s: &[f32]| {
            let p: Vec<f32> = s.chunks(2400).map(|c| pitch(c, 48000.0)).collect();
            cents(p.iter().copied().fold(0.0, f32::max), p.iter().copied().fold(f32::MAX, f32::min))
        };
        let (before, after) = (spread(&input[24000..]), spread(&tune(&input, 48000.0, &EXACT)[24000..]));
        assert!(before > 40.0 && after < before * 0.5, "{before} {after}");
        // Noise is only delayed.
        let mut seed = 1u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 - 0.5
        };
        let noise: Vec<f32> = (0..24000).map(|_| next()).collect();
        let out = tune(&noise, 48000.0, &EXACT);
        let error = (DELAY..24000).map(|i| (out[i] - noise[i - DELAY]).abs()).fold(0.0, f32::max);
        assert!(error < 1e-3, "{error}");
    }

    #[test]
    fn it_is_fast_enough() {
        let input = voice(48000.0, 480_000, |_| 226.0);
        let start = std::time::Instant::now();
        tune(&input, 48000.0, &EXACT);
        let share = start.elapsed().as_secs_f32() / 10.0;
        println!("share of one processor core: {:.2} %", share * 100.0);
        assert!(share < 0.2);
    }
}
