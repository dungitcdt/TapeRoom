//! Loudness the way listeners and streaming services measure it: LUFS, after
//! ITU-R BS.1770 and EBU R 128.

use std::sync::Mutex;

/// A second-order filter in 64 bits, which its low corner frequency needs.
#[derive(Clone, Copy, Default)]
struct Filter {
    b: [f64; 3],
    a: [f64; 2],
    m: [[f64; 2]; 2],
}

impl Filter {
    fn run(&mut self, x: f64, ch: usize) -> f64 {
        let m = &mut self.m[ch];
        let y = self.b[0] * x + m[0];
        m[0] = self.b[1] * x - self.a[0] * y + m[1];
        m[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Turns samples into the power of each tenth of a second.
pub struct Meter {
    shelf: Filter,
    cut: Filter,
    rate: f64,
    sum: f64,
    count: usize,
}

impl Meter {
    pub fn new(rate: f64) -> Self {
        // The head of a listener lifts the treble; very low notes hardly count.
        let k = (std::f64::consts::PI * 1681.974450955533 / rate).tan();
        let q = 0.7071752369554196;
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        let shelf = Filter {
            b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            ..Filter::default()
        };
        let k = (std::f64::consts::PI * 38.13547087602444 / rate).tan();
        let q = 0.5003270373238773;
        let a0 = 1.0 + k / q + k * k;
        let cut = Filter { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], ..Filter::default() };
        Meter { shelf, cut, rate, sum: 0.0, count: 0 }
    }

    /// Returns the power of a tenth of a second whenever one is complete.
    pub fn push(&mut self, frame: [f32; 2]) -> Option<f32> {
        for (ch, s) in frame.into_iter().enumerate() {
            let y = self.shelf.run(if s.is_finite() { s as f64 } else { 0.0 }, ch);
            let y = self.cut.run(y, ch);
            self.sum += y * y;
        }
        self.count += 1;
        if self.count < (self.rate / 10.0) as usize {
            return None;
        }
        let power = self.sum / self.count as f64;
        (self.sum, self.count) = (0.0, 0);
        Some(power as f32)
    }
}

fn lufs(power: f64) -> f32 {
    if power <= 0.0 { SILENT } else { (-0.691 + 10.0 * power.log10()).max(SILENT as f64) as f32 }
}

pub const SILENT: f32 = -70.0;

/// What has been measured so far.
#[derive(Default, Clone)]
pub struct History {
    parts: Vec<f32>,
}

impl History {
    pub fn add(&mut self, power: f32) {
        self.parts.push(power);
    }

    pub fn clear(&mut self) {
        self.parts.clear();
    }

    fn last(&self, n: usize) -> f32 {
        let part = &self.parts[self.parts.len().saturating_sub(n)..];
        lufs(part.iter().map(|p| *p as f64).sum::<f64>() / part.len().max(1) as f64)
    }

    /// Of the last 0.4 seconds.
    pub fn momentary(&self) -> f32 {
        self.last(4)
    }

    /// Of the last 3 seconds.
    pub fn short(&self) -> f32 {
        self.last(30)
    }

    /// Of everything, leaving out pauses.
    pub fn integrated(&self) -> f32 {
        let blocks: Vec<f64> = self.parts.windows(4).map(|w| w.iter().map(|p| *p as f64).sum::<f64>() / 4.0).collect();
        let mean = |above: f32| {
            let (sum, n) = blocks.iter().filter(|b| lufs(**b) > above).fold((0.0, 0), |(s, n), b| (s + b, n + 1));
            if n == 0 { 0.0 } else { sum / n as f64 }
        };
        lufs(mean((lufs(mean(SILENT)) - 10.0).max(SILENT)))
    }
}

/// Carries measurements from the audio thread to the interface.
pub struct Tap {
    /// Only the audio thread uses it while audio runs.
    meter: Mutex<Option<Meter>>,
    out: crossbeam_channel::Sender<f32>,
    pub parts: crossbeam_channel::Receiver<f32>,
}

impl Tap {
    pub fn new() -> Self {
        let (out, parts) = crossbeam_channel::bounded(256);
        Tap { meter: Mutex::new(None), out, parts }
    }

    pub fn feed(&self, l: &[f32], r: &[f32], rate: f64) {
        let Ok(mut meter) = self.meter.try_lock() else { return };
        if meter.as_ref().is_none_or(|m| m.rate != rate) {
            *meter = Some(Meter::new(rate));
        }
        let meter = meter.as_mut().unwrap();
        for (l, r) in l.iter().zip(r) {
            if let Some(power) = meter.push([*l, *r]) {
                let _ = self.out.try_send(power);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn measure(rate: f64, seconds: f64, sound: impl Fn(f64) -> f32) -> History {
        let (mut m, mut h) = (Meter::new(rate), History::default());
        for i in 0..(rate * seconds) as usize {
            let s = sound(i as f64 / rate);
            m.push([s, s]).into_iter().for_each(|p| h.add(p));
        }
        h
    }

    #[test]
    fn matches_the_reference_tones() {
        // A 1 kHz tone at -23 dB in both channels measures -23 LUFS, at any rate.
        let tone = |db: f64| move |t: f64| (10f64.powf(db / 20.0) * (std::f64::consts::TAU * 1000.0 * t).sin()) as f32;
        for rate in [44100.0, 48000.0, 96000.0] {
            let h = measure(rate, 5.0, tone(-23.0));
            for value in [h.momentary(), h.short(), h.integrated()] {
                assert!((value + 23.0).abs() < 0.1, "{rate}: {value}");
            }
        }
        // Quiet parts are left out: the second gate of EBU Tech 3341, test 3.
        let h = measure(48000.0, 80.0, |t| tone(if (10.0..70.0).contains(&t) { -23.0 } else { -36.0 })(t));
        assert!((h.integrated() + 23.0).abs() < 0.1, "{}", h.integrated());
        assert_eq!(measure(48000.0, 1.0, |_| 0.0).integrated(), SILENT);
    }
}
