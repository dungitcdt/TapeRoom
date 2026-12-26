//! The fast Fourier transform, and noise reduction built on it.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};

/// Transforms blocks whose length is a power of two.
pub struct Fft {
    twiddles: Vec<[f32; 2]>,
    size: usize,
}

impl Fft {
    pub fn new(size: usize) -> Self {
        assert!(size.is_power_of_two());
        let angle = |i: usize| std::f64::consts::TAU * i as f64 / size as f64;
        Fft { twiddles: (0..size / 2).map(|i| [angle(i).cos() as f32, -angle(i).sin() as f32]).collect(), size }
    }

    /// In place, without scaling. `inverse` undoes it up to a factor of `size`.
    pub fn run(&self, x: &mut [[f32; 2]], inverse: bool) {
        let n = self.size;
        debug_assert_eq!(x.len(), n);
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if i < j {
                x.swap(i, j);
            }
        }
        let sign = if inverse { -1.0 } else { 1.0 };
        let mut half = 1;
        while half < n {
            let step = n / (2 * half);
            for block in x.chunks_exact_mut(2 * half) {
                let (a, b) = block.split_at_mut(half);
                for (k, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let [c, s] = self.twiddles[k * step];
                    let s = s * sign;
                    let t = [b[0] * c - b[1] * s, b[0] * s + b[1] * c];
                    *b = [a[0] - t[0], a[1] - t[1]];
                    *a = [a[0] + t[0], a[1] + t[1]];
                }
            }
            half *= 2;
        }
    }
}

/// Window for overlapping blocks. Used twice, at a quarter of its length apart,
/// the blocks add up to 2.
pub fn sqrt_hann(size: usize) -> Vec<f32> {
    (0..size).map(|i| (0.5 - 0.5 * (TAU * i as f32 / size as f32).cos()).sqrt()).collect()
}

/// Keeps the last moments of a sound for whoever wants to look at them. The
/// audio thread writes without ever waiting; a reader may catch a few samples
/// of the next block, which does not show in a picture.
pub struct Scope {
    ring: Vec<AtomicU32>,
    at: AtomicUsize,
}

impl Scope {
    /// Samples looked at together. Enough to tell low notes apart.
    pub const SIZE: usize = 4096;

    pub fn new() -> Self {
        Scope { ring: (0..Self::SIZE).map(|_| AtomicU32::new(0)).collect(), at: AtomicUsize::new(0) }
    }

    pub fn write(&self, l: &[f32], r: &[f32]) {
        let mut at = self.at.load(Relaxed);
        for (l, r) in l.iter().zip(r) {
            self.ring[at % Self::SIZE].store(((l + r) * 0.5).to_bits(), Relaxed);
            at = at.wrapping_add(1);
        }
        self.at.store(at, Relaxed);
    }

    /// Counts the samples written so far, to notice when the sound stops.
    pub fn count(&self) -> usize {
        self.at.load(Relaxed)
    }

    /// Level in dB for each of `Scope::SIZE / 2` frequencies. A full sine reads 0.
    pub fn levels(&self) -> Vec<f32> {
        thread_local!(static FFT: Fft = Fft::new(Scope::SIZE));
        let at = self.at.load(Relaxed);
        let mut x: Vec<[f32; 2]> = (0..Self::SIZE)
            .map(|i| {
                let hann = 0.5 - 0.5 * (TAU * i as f32 / Self::SIZE as f32).cos();
                [f32::from_bits(self.ring[at.wrapping_add(i) % Self::SIZE].load(Relaxed)) * hann, 0.0]
            })
            .collect();
        FFT.with(|f| f.run(&mut x, false));
        let full = (Self::SIZE as f32 / 4.0).powi(2);
        x[..Self::SIZE / 2].iter().map(|[a, b]| 10.0 * ((a * a + b * b) / full).max(1e-12).log10()).collect()
    }
}

pub const SIZE: usize = 1024;
const HOP: usize = SIZE / 4;
const BINS: usize = SIZE / 2 + 1;
/// The quietest moment of the last few seconds counts as noise. It is kept for
/// this many parts of that time, so that it can also rise again.
const PARTS: usize = 8;

/// Finds the steady noise in a sound and turns down what is not louder than it.
pub struct Denoiser {
    fft: Fft,
    window: Vec<f32>,
    input: Vec<[f32; 2]>,
    output: Vec<[f32; 2]>,
    at: usize,
    work: Vec<[f32; 2]>,
    smooth: Vec<f32>,
    lowest: Vec<[f32; PARTS]>,
    part: usize,
    frames: usize,
    /// Blocks since the last silence.
    sounding: usize,
    /// Signal to noise of the last block after cleaning, per frequency.
    clean: Vec<f32>,
    gain: Vec<f32>,
    /// Mean gain, for display.
    pub change: f32,
}

impl Denoiser {
    pub fn new() -> Self {
        Denoiser {
            fft: Fft::new(SIZE),
            window: sqrt_hann(SIZE),
            input: vec![[0.0; 2]; SIZE],
            output: vec![[0.0; 2]; SIZE],
            at: 0,
            work: vec![[0.0; 2]; SIZE],
            smooth: vec![0.0; BINS],
            lowest: vec![[f32::MAX; PARTS]; BINS],
            part: 0,
            frames: 0,
            sounding: 0,
            clean: vec![0.0; BINS],
            gain: vec![1.0; BINS],
            change: 1.0,
        }
    }

    /// `floor` is the gain for pure noise, `over` how much louder than measured
    /// the noise is taken to be. Both channels get the same treatment.
    pub fn run(&mut self, l: &mut [f32], r: &mut [f32], rate: f32, floor: f32, over: f32) {
        for (l, r) in l.iter_mut().zip(r) {
            self.input[self.at] = [*l, *r];
            [*l, *r] = std::mem::take(&mut self.output[self.at]);
            self.at = (self.at + 1) % SIZE;
            if self.at % HOP == 0 {
                self.block(rate, floor, over);
            }
        }
    }

    fn block(&mut self, rate: f32, floor: f32, over: f32) {
        // Both channels travel as one complex signal. That works because every
        // frequency gets a real gain, the same for its mirror image.
        for (i, w) in self.work.iter_mut().enumerate() {
            let [l, r] = self.input[(self.at + i) % SIZE];
            *w = [l * self.window[i], r * self.window[i]];
        }
        self.fft.run(&mut self.work, false);
        let power = |x: [f32; 2]| x[0] * x[0] + x[1] * x[1];
        let total: f32 = self.work.iter().map(|x| power(*x)).sum();
        // Digital silence says nothing about the noise in the room.
        // Neither do blocks that are only partly filled after it.
        self.sounding = if total > 1e-9 { self.sounding + 1 } else { 0 };
        let heard = self.sounding > 12;
        if heard {
            self.frames += 1;
            if self.frames as f32 * HOP as f32 > 0.5 * rate {
                self.frames = 0;
                self.part = (self.part + 1) % PARTS;
                self.lowest.iter_mut().for_each(|l| l[self.part] = f32::MAX);
            }
        }
        let mut sum = 0.0;
        let both = |k: usize| (power(self.work[k]) + power(self.work[(SIZE - k) % SIZE])) / 2.0;
        for k in 0..BINS {
            let p = both(k);
            // Neighbours and the past steady the estimate of the noise.
            let wide = (both(k.saturating_sub(1)) + p + both((k + 1).min(BINS - 1))) / 3.0;
            let s = &mut self.smooth[k];
            *s = if self.sounding < 5 { wide } else { *s * 0.92 + wide * 0.08 };
            let low = &mut self.lowest[k];
            if heard {
                low[self.part] = low[self.part].min(*s);
            }
            let least = low.iter().copied().fold(f32::MAX, f32::min);
            // The lowest value lies below the mean of the noise.
            let noise = if least == f32::MAX { 0.0 } else { least * 1.8 * over };
            let ratio = if noise > 0.0 { (p / noise).min(1e6) } else { 1e6 };
            // Leaning on the last block keeps single frequencies from chirping.
            let guess = 0.96 * self.clean[k] + 0.04 * (ratio - 1.0).max(0.0);
            let g = guess / (1.0 + guess);
            self.clean[k] = g * g * ratio;
            self.gain[k] = g.max(floor);
            sum += self.gain[k];
        }
        self.change = sum / BINS as f32;
        for k in 0..SIZE {
            let bin = k.min(SIZE - k);
            let near = |i: usize| self.gain[i.min(BINS - 1)];
            let g = 0.5 * near(bin) + 0.25 * (near(bin.saturating_sub(1)) + near(bin + 1));
            self.work[k][0] *= g;
            self.work[k][1] *= g;
        }
        self.fft.run(&mut self.work, true);
        for i in 0..SIZE {
            let o = &mut self.output[(self.at + i) % SIZE];
            let w = self.window[i] / (2.0 * SIZE as f32);
            o[0] += self.work[i][0] * w;
            o[1] += self.work[i][1] * w;
        }
        // One bad sample must not stay in the memory for good.
        if !total.is_finite() {
            *self = Denoiser { at: self.at, ..Denoiser::new() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_there_and_back() {
        let fft = Fft::new(64);
        let input: Vec<[f32; 2]> = (0..64).map(|i| [(TAU * 5.0 * i as f32 / 64.0).cos(), 0.0]).collect();
        let mut x = input.clone();
        fft.run(&mut x, false);
        for (k, v) in x.iter().enumerate() {
            let size = v[0].hypot(v[1]);
            assert!((size - if k == 5 || k == 59 { 32.0 } else { 0.0 }).abs() < 1e-3, "{k}: {size}");
        }
        fft.run(&mut x, true);
        for (a, b) in x.iter().zip(&input) {
            assert!((a[0] / 64.0 - b[0]).abs() < 1e-5 && (a[1] / 64.0).abs() < 1e-5);
        }
    }
}
