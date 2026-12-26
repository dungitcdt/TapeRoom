//! Effects that come with TapeRoom. Settings live in the project (so undo and
//! saving just work) and are copied here as atomics for the audio thread.

use crate::engine::{Fx, FxContext};
use crate::tuner::{self, Tuner};
use std::f32::consts::{FRAC_1_SQRT_2, TAU};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Eq,
    Compressor,
    Gate,
    Delay,
    Reverb,
    Limiter,
    Tune,
}

pub struct Param {
    pub name: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Knob travel is logarithmic, for frequencies and times.
    pub log: bool,
    /// Names of the positions, for switches.
    pub steps: &'static [&'static str],
}

const fn lin(name: &'static str, unit: &'static str, min: f32, max: f32, default: f32) -> Param {
    Param { name, unit, min, max, default, log: false, steps: &[] }
}
const fn log(name: &'static str, unit: &'static str, min: f32, max: f32, default: f32) -> Param {
    Param { name, unit, min, max, default, log: true, steps: &[] }
}
const fn switch(name: &'static str, steps: &'static [&'static str]) -> Param {
    Param { name, unit: "", min: 0.0, max: steps.len() as f32 - 1.0, default: 0.0, log: false, steps }
}

const EQ: &[Param] = &[
    log("Low cut", "Hz", 20.0, 1000.0, 20.0),
    log("Low", "Hz", 30.0, 500.0, 120.0),
    lin("Low", "dB", -18.0, 18.0, 0.0),
    log("Mid 1", "Hz", 80.0, 8000.0, 400.0),
    lin("Mid 1", "dB", -18.0, 18.0, 0.0),
    log("Mid 1", "Q", 0.2, 10.0, 1.0),
    log("Mid 2", "Hz", 200.0, 16000.0, 3000.0),
    lin("Mid 2", "dB", -18.0, 18.0, 0.0),
    log("Mid 2", "Q", 0.2, 10.0, 1.0),
    log("High", "Hz", 1500.0, 18000.0, 9000.0),
    lin("High", "dB", -18.0, 18.0, 0.0),
    lin("Output", "dB", -18.0, 18.0, 0.0),
];
const COMPRESSOR: &[Param] = &[
    lin("Threshold", "dB", -60.0, 0.0, -18.0),
    log("Ratio", ":1", 1.0, 20.0, 3.0),
    log("Attack", "ms", 0.1, 100.0, 8.0),
    log("Release", "ms", 10.0, 1000.0, 120.0),
    lin("Knee", "dB", 0.0, 24.0, 6.0),
    lin("Makeup", "dB", 0.0, 24.0, 0.0),
    lin("Mix", "%", 0.0, 100.0, 100.0),
];
const GATE: &[Param] = &[
    lin("Threshold", "dB", -80.0, 0.0, -50.0),
    lin("Range", "dB", -80.0, 0.0, -40.0),
    log("Attack", "ms", 0.1, 50.0, 1.0),
    log("Hold", "ms", 1.0, 1000.0, 80.0),
    log("Release", "ms", 10.0, 2000.0, 200.0),
];
const DELAY: &[Param] = &[
    switch("Sync", &["Off", "1/2", "1/4", "1/8D", "1/8", "1/16"]),
    log("Time", "ms", 10.0, 2000.0, 350.0),
    lin("Feedback", "%", 0.0, 95.0, 35.0),
    log("High cut", "Hz", 500.0, 20000.0, 6000.0),
    switch("Ping-pong", &["Off", "On"]),
    lin("Mix", "%", 0.0, 100.0, 25.0),
];
const REVERB: &[Param] = &[
    lin("Size", "%", 0.0, 100.0, 60.0),
    lin("Damping", "%", 0.0, 100.0, 40.0),
    lin("Pre-delay", "ms", 0.0, 200.0, 20.0),
    log("Low cut", "Hz", 20.0, 1000.0, 180.0),
    lin("Width", "%", 0.0, 100.0, 100.0),
    lin("Mix", "%", 0.0, 100.0, 25.0),
];
const LIMITER: &[Param] = &[
    lin("Gain", "dB", 0.0, 24.0, 0.0),
    lin("Ceiling", "dB", -12.0, 0.0, -1.0),
    log("Release", "ms", 10.0, 1000.0, 100.0),
];
const TUNE: &[Param] = &[
    switch("Key", &tuner::KEYS),
    switch("Scale", &tuner::SCALES),
    lin("Speed", "ms", 0.0, 200.0, 20.0),
    lin("Amount", "%", 0.0, 100.0, 100.0),
    lin("A4", "Hz", 430.0, 450.0, 440.0),
];

pub const ALL: [Kind; 7] = [Kind::Eq, Kind::Compressor, Kind::Gate, Kind::Delay, Kind::Reverb, Kind::Limiter, Kind::Tune];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Eq => "Equalizer",
            Kind::Compressor => "Compressor",
            Kind::Gate => "Gate",
            Kind::Delay => "Delay",
            Kind::Reverb => "Reverb",
            Kind::Limiter => "Limiter",
            Kind::Tune => "Vocal Tune",
        }
    }

    /// How a project file refers to it, in place of a VST3 class id.
    pub fn id(self) -> String {
        format!("builtin:{}", self.name().to_lowercase())
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        ALL.into_iter().find(|k| k.id() == id)
    }

    pub fn params(self) -> &'static [Param] {
        match self {
            Kind::Eq => EQ,
            Kind::Compressor => COMPRESSOR,
            Kind::Gate => GATE,
            Kind::Delay => DELAY,
            Kind::Reverb => REVERB,
            Kind::Limiter => LIMITER,
            Kind::Tune => TUNE,
        }
    }

    pub fn defaults(self) -> Vec<f32> {
        self.params().iter().map(|p| p.default).collect()
    }
}

const MAX_PARAMS: usize = 12;
const MAX_RATE: usize = 192_000;
/// Lookahead of the limiter, in samples.
const AHEAD: usize = 64;

pub struct Builtin {
    pub kind: Kind,
    pub bypass: AtomicBool,
    params: [AtomicU32; MAX_PARAMS],
    /// Current gain reduction in dB, for display.
    reduction: AtomicU32,
    /// Note sung (0 for none) and its correction in semitones, for display.
    pitch: [AtomicU32; 2],
    rt: Mutex<State>,
}

enum State {
    Eq([[Memory; 2]; 5]),
    Dynamics { level: f32, hold: f32 },
    Delay { buf: [Vec<f32>; 2], at: usize, low: [f32; 2], time: f32 },
    Reverb(Box<Reverb>),
    Limiter { buf: [[f32; AHEAD]; 2], want: [f32; AHEAD], held: [f32; AHEAD], at: usize, gain: f32 },
    Tune(Box<Tuner>),
}

impl Builtin {
    pub fn new(kind: Kind) -> Self {
        let rt = match kind {
            Kind::Eq => State::Eq(Default::default()),
            Kind::Compressor => State::Dynamics { level: 0.0, hold: 0.0 },
            Kind::Gate => State::Dynamics { level: -80.0, hold: 0.0 },
            Kind::Delay => {
                let buf = || vec![0.0; MAX_RATE * 4];
                State::Delay { buf: [buf(), buf()], at: 0, low: [0.0; 2], time: 0.0 }
            }
            Kind::Reverb => State::Reverb(Box::new(Reverb::new())),
            Kind::Limiter => State::Limiter { buf: [[0.0; AHEAD]; 2], want: [1.0; AHEAD], held: [1.0; AHEAD], at: 0, gain: 1.0 },
            Kind::Tune => State::Tune(Box::new(Tuner::new())),
        };
        let b = Builtin { kind, bypass: AtomicBool::new(false), params: Default::default(), reduction: AtomicU32::new(0), pitch: Default::default(), rt: Mutex::new(rt) };
        b.set(&kind.defaults());
        b
    }

    /// Copies settings from the project. Missing ones keep their defaults, so
    /// projects survive when an effect gains a setting.
    pub fn set(&self, values: &[f32]) {
        for (i, p) in self.kind.params().iter().enumerate() {
            let v = values.get(i).copied().filter(|v| v.is_finite()).unwrap_or(p.default);
            self.params[i].store(v.clamp(p.min, p.max).to_bits(), Relaxed);
        }
    }

    pub fn reduction(&self) -> f32 {
        f32::from_bits(self.reduction.load(Relaxed))
    }

    /// Note sung and its correction, while a pitch is heard.
    pub fn pitch(&self) -> Option<(f32, f32)> {
        let [note, shift] = [0, 1].map(|i| f32::from_bits(self.pitch[i].load(Relaxed)));
        (note > 0.0 && !self.bypass.load(Relaxed)).then_some((note, shift))
    }

    fn get(&self, i: usize) -> f32 {
        f32::from_bits(self.params[i].load(Relaxed))
    }
}

impl Fx for Builtin {
    fn latency(&self) -> usize {
        match self.kind {
            _ if self.bypass.load(Relaxed) => 0,
            Kind::Limiter => AHEAD - 1,
            Kind::Tune => tuner::DELAY,
            _ => 0,
        }
    }

    fn process(&self, l: &mut [f32], r: &mut [f32], ctx: &FxContext) {
        if self.bypass.load(Relaxed) {
            self.reduction.store(0, Relaxed);
            return;
        }
        let Ok(mut state) = self.rt.try_lock() else { return };
        let rate = ctx.rate as f32;
        // Share of the distance covered per sample for a time constant in ms.
        let speed = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * rate)).exp();
        match &mut *state {
            State::Eq(memory) => {
                let values: [f32; MAX_PARAMS] = std::array::from_fn(|i| self.get(i));
                for (band, memory) in eq_bands(&values, rate).iter().zip(memory) {
                    if let Some(band) = band {
                        band.run(l, &mut memory[0]);
                        band.run(r, &mut memory[1]);
                    }
                }
                let gain = db(values[11]);
                l.iter_mut().chain(r).for_each(|s| *s *= gain);
            }
            State::Dynamics { level, hold } => {
                let mut most = 0f32;
                if self.kind == Kind::Compressor {
                    let [threshold, ratio, attack, release, knee, makeup, mix] = std::array::from_fn(|i| self.get(i));
                    let (attack, release, makeup, mix) = (speed(attack), speed(release), db(makeup), mix / 100.0);
                    for (l, r) in l.iter_mut().zip(r) {
                        let want = compress(to_db(l.abs().max(r.abs())), threshold, ratio, knee);
                        *level += (want - *level) * if want < *level { attack } else { release };
                        most = most.min(*level);
                        let g = db(*level) * makeup * mix + 1.0 - mix;
                        *l *= g;
                        *r *= g;
                    }
                } else {
                    let [threshold, range, attack, hold_ms, release] = std::array::from_fn(|i| self.get(i));
                    let (attack, release) = (speed(attack), speed(release));
                    for (l, r) in l.iter_mut().zip(r) {
                        if to_db(l.abs().max(r.abs())) > threshold {
                            *hold = hold_ms * 0.001 * rate;
                        } else {
                            *hold = (*hold - 1.0).max(0.0);
                        }
                        let want = if *hold > 0.0 { 0.0 } else { range };
                        *level += (want - *level) * if want > *level { attack } else { release };
                        most = most.min(*level);
                        let g = db(*level);
                        *l *= g;
                        *r *= g;
                    }
                }
                self.reduction.store(most.to_bits(), Relaxed);
            }
            State::Delay { buf, at, low, time } => {
                let [sync, ms, feedback, cut, ping, mix] = std::array::from_fn(|i| self.get(i));
                let beat = 60.0 / ctx.bpm as f32 * rate;
                let want = match sync.round() as usize {
                    0 => ms * 0.001 * rate,
                    1 => beat * 2.0,
                    2 => beat,
                    3 => beat * 0.75,
                    4 => beat * 0.5,
                    _ => beat * 0.25,
                };
                let size = buf[0].len();
                let want = want.clamp(1.0, size as f32 - 2.0);
                if *time == 0.0 {
                    *time = want;
                }
                let (feedback, mix) = (feedback / 100.0, mix / 100.0);
                let damp = 1.0 - (-TAU * cut.min(rate * 0.45) / rate).exp();
                for (l, r) in l.iter_mut().zip(r) {
                    // Glides like tape when the time changes.
                    *time += (want - *time) * 0.0005;
                    let whole = *time as usize;
                    let part = *time - whole as f32;
                    let mut wet = [0.0; 2];
                    for c in 0..2 {
                        let a = buf[c][(*at + size - whole) % size];
                        let b = buf[c][(*at + size - whole - 1) % size];
                        low[c] += (a + (b - a) * part - low[c]) * damp;
                        wet[c] = low[c];
                    }
                    if ping >= 0.5 {
                        buf[0][*at] = (*l + *r) * 0.5 + wet[1] * feedback;
                        buf[1][*at] = wet[0] * feedback.max(0.3);
                    } else {
                        buf[0][*at] = *l + wet[0] * feedback;
                        buf[1][*at] = *r + wet[1] * feedback;
                    }
                    *at = (*at + 1) % size;
                    *l += wet[0] * mix;
                    *r += wet[1] * mix;
                }
            }
            State::Tune(t) => {
                let [key, scale, speed, amount, a4] = std::array::from_fn(|i| self.get(i));
                let set = tuner::Settings { key: key.round() as usize, scale: scale.round() as usize, speed, amount: amount / 100.0, a4 };
                t.run(l, r, rate, &set);
                let (note, shift) = t.reading().unwrap_or_default();
                self.pitch[0].store(note.to_bits(), Relaxed);
                self.pitch[1].store(shift.to_bits(), Relaxed);
            }
            State::Reverb(v) => v.run(l, r, rate, std::array::from_fn(|i| self.get(i))),
            State::Limiter { buf, want, held, at, gain } => {
                let [boost, ceiling, release] = std::array::from_fn(|i| self.get(i));
                let (boost, ceiling, release) = (db(boost), db(ceiling), speed(release));
                let mut least = 1f32;
                for (l, r) in l.iter_mut().zip(r) {
                    let (a, b) = (*l * boost, *r * boost);
                    let peak = a.abs().max(b.abs());
                    let target = if peak > ceiling { ceiling / peak } else { 1.0 };
                    *gain = target.min(*gain + (1.0 - *gain) * release);
                    // The lowest gain of the window, averaged over the window,
                    // arrives exactly with the peak that asked for it.
                    want[*at] = *gain;
                    held[*at] = want.iter().copied().fold(1.0, f32::min);
                    let g = held.iter().sum::<f32>() / AHEAD as f32;
                    least = least.min(g);
                    (buf[0][*at], buf[1][*at]) = (a, b);
                    *at = (*at + 1) % AHEAD;
                    *l = (buf[0][*at] * g).clamp(-ceiling, ceiling);
                    *r = (buf[1][*at] * g).clamp(-ceiling, ceiling);
                }
                self.reduction.store(to_db(least).to_bits(), Relaxed);
            }
        }
    }
}

fn db(v: f32) -> f32 {
    10f32.powf(v / 20.0)
}
fn to_db(v: f32) -> f32 {
    20.0 * v.max(1e-6).log10()
}

/// Gain change in dB for an input level in dB, with a soft knee.
pub fn compress(level: f32, threshold: f32, ratio: f32, knee: f32) -> f32 {
    let over = level - threshold;
    let slope = 1.0 / ratio - 1.0;
    if knee > 0.0 && over.abs() < knee / 2.0 {
        slope * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        slope * over.max(0.0)
    }
}

#[derive(Clone, Copy, Default)]
struct Memory(f32, f32);

/// A second-order filter: b0, b1, b2, a1, a2.
#[derive(Clone, Copy)]
pub struct Biquad([f32; 5]);

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Biquad([b[0] / a[0], b[1] / a[0], b[2] / a[0], a[1] / a[0], a[2] / a[0]])
    }

    fn run(&self, buf: &mut [f32], m: &mut Memory) {
        let [b0, b1, b2, a1, a2] = self.0;
        for s in buf {
            let x = *s;
            let y = b0 * x + m.0;
            m.0 = b1 * x - a1 * y + m.1;
            m.1 = b2 * x - a2 * y;
            *s = y;
        }
        // One bad sample must not silence the filter for good.
        if !(m.0.is_finite() && m.1.is_finite()) {
            *m = Memory::default();
        }
    }

    /// Gain in dB at a frequency.
    fn response(&self, f: f32, rate: f32) -> f32 {
        let [b0, b1, b2, a1, a2] = self.0;
        let (s1, c1) = (TAU * f / rate).sin_cos();
        let (s2, c2) = (2.0 * TAU * f / rate).sin_cos();
        let size = |a: f32, b: f32, c: f32| (a + b * c1 + c * c2).powi(2) + (b * s1 + c * s2).powi(2);
        10.0 * (size(b0, b1, b2) / size(1.0, a1, a2)).max(1e-12).log10()
    }
}

/// The filters for a set of EQ values. Bands that change nothing are left out.
fn eq_bands(v: &[f32], rate: f32) -> [Option<Biquad>; 5] {
    let angle = |f: f32| (TAU * f.min(rate * 0.45) / rate).sin_cos();
    let low_cut = (v[0] > 20.5).then(|| {
        let (s, c) = angle(v[0]);
        let a = s * FRAC_1_SQRT_2;
        Biquad::new([(1.0 + c) / 2.0, -1.0 - c, (1.0 + c) / 2.0], [1.0 + a, -2.0 * c, 1.0 - a])
    });
    // `side` is 1 for a low shelf and -1 for a high shelf.
    let shelf = |f: f32, gain: f32, side: f32| {
        (gain.abs() > 0.01).then(|| {
            let (s, c) = angle(f);
            let c = c * side;
            let a = 10f32.powf(gain / 40.0);
            let k = 2.0 * a.sqrt() * s * FRAC_1_SQRT_2;
            Biquad::new(
                [a * (a + 1.0 - (a - 1.0) * c + k), side * 2.0 * a * (a - 1.0 - (a + 1.0) * c), a * (a + 1.0 - (a - 1.0) * c - k)],
                [a + 1.0 + (a - 1.0) * c + k, side * -2.0 * (a - 1.0 + (a + 1.0) * c), a + 1.0 + (a - 1.0) * c - k],
            )
        })
    };
    let bell = |f: f32, gain: f32, q: f32| {
        (gain.abs() > 0.01).then(|| {
            let (s, c) = angle(f);
            let a = 10f32.powf(gain / 40.0);
            let k = s / (2.0 * q);
            Biquad::new([1.0 + k * a, -2.0 * c, 1.0 - k * a], [1.0 + k / a, -2.0 * c, 1.0 - k / a])
        })
    };
    [low_cut, shelf(v[1], v[2], 1.0), bell(v[3], v[4], v[5]), bell(v[6], v[7], v[8]), shelf(v[9], v[10], -1.0)]
}

/// Total gain in dB of an EQ at each frequency, for drawing its curve.
pub fn eq_curve(values: &[f32], rate: f32, freqs: impl Iterator<Item = f32>) -> Vec<f32> {
    if values.len() < EQ.len() {
        return vec![];
    }
    let bands = eq_bands(values, rate);
    freqs.map(|f| bands.iter().flatten().map(|b| b.response(f, rate)).sum::<f32>() + values[11]).collect()
}

const COMBS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const PASSES: [usize; 4] = [556, 441, 341, 225];
/// Right channel lines are this much longer, which makes the tail wide.
const SPREAD: usize = 23;

struct Line {
    buf: Vec<f32>,
    at: usize,
    low: f32,
}

impl Line {
    fn new(len: usize) -> Self {
        Line { buf: vec![0.0; len], at: 0, low: 0.0 }
    }
    fn swap(&mut self, len: usize, next: impl FnOnce(&mut f32, f32) -> f32) -> f32 {
        self.at = if self.at + 1 >= len { 0 } else { self.at + 1 };
        let old = self.buf[self.at];
        self.buf[self.at] = next(&mut self.low, old);
        old
    }
}

/// Schroeder-Moorer reverb: parallel damped combs into series all-passes.
struct Reverb {
    combs: [[Line; 8]; 2],
    passes: [[Line; 4]; 2],
    pre: Line,
    cut: f32,
}

impl Reverb {
    fn new() -> Self {
        let longest = |n: usize| (n + SPREAD) * MAX_RATE / 44100 + 2;
        Reverb {
            combs: std::array::from_fn(|_| COMBS.map(|n| Line::new(longest(n)))),
            passes: std::array::from_fn(|_| PASSES.map(|n| Line::new(longest(n)))),
            pre: Line::new(MAX_RATE / 5 + 2),
            cut: 0.0,
        }
    }

    fn run(&mut self, l: &mut [f32], r: &mut [f32], rate: f32, [size, damp, pre, cut, width, mix]: [f32; 6]) {
        let feedback = 0.7 + size / 100.0 * 0.28;
        let damp = damp / 100.0 * 0.6;
        let scale = (rate / 44100.0).min(MAX_RATE as f32 / 44100.0);
        let len = |n: usize, c: usize| ((n + c * SPREAD) as f32 * scale) as usize;
        let pre = ((pre * 0.001 * rate) as usize).clamp(1, self.pre.buf.len());
        let cut = 1.0 - (-TAU * cut / rate).exp();
        let (width, mix) = (width / 200.0, mix / 100.0);
        for (l, r) in l.iter_mut().zip(r) {
            let dry = (*l + *r) * 0.5;
            let x = self.pre.swap(pre, |_, _| dry);
            self.cut += (x - self.cut) * cut;
            let x = (x - self.cut) * 0.06;
            let mut wet = [0.0; 2];
            for c in 0..2 {
                for (line, n) in self.combs[c].iter_mut().zip(COMBS) {
                    wet[c] += line.swap(len(n, c), |low, old| {
                        *low = old * (1.0 - damp) + *low * damp;
                        x + *low * feedback
                    });
                }
                for (line, n) in self.passes[c].iter_mut().zip(PASSES) {
                    let input = wet[c];
                    wet[c] = line.swap(len(n, c), |_, old| input + old * 0.5) - input;
                }
            }
            let (a, b) = (0.5 + width, 0.5 - width);
            *l = *l * (1.0 - mix) + (wet[0] * a + wet[1] * b) * mix * 2.0;
            *r = *r * (1.0 - mix) + (wet[1] * a + wet[0] * b) * mix * 2.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTX: FxContext = FxContext { playing: true, recording: false, pos: 0, rate: 48000.0, bpm: 120.0, beats_per_bar: 4 };

    fn sine(freq: f32, gain: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (TAU * freq * i as f32 / 48000.0).sin() * gain).collect()
    }

    fn run(kind: Kind, values: &[f32], input: &[f32]) -> (Vec<f32>, Builtin) {
        let fx = Builtin::new(kind);
        fx.set(values);
        let (mut l, mut r) = (input.to_vec(), input.to_vec());
        for (l, r) in l.chunks_mut(480).zip(r.chunks_mut(480)) {
            fx.process(l, r, &CTX);
        }
        (l, fx)
    }

    fn peak(s: &[f32]) -> f32 {
        s.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    #[test]
    fn eq_does_what_its_curve_shows() {
        let values = [150.0, 120.0, 6.0, 400.0, -9.0, 2.0, 3000.0, 8.0, 1.5, 9000.0, -5.0, 1.0];
        for f in [60.0, 120.0, 400.0, 1000.0, 3000.0, 12000.0] {
            let (out, _) = run(Kind::Eq, &values, &sine(f, 0.1, 48000));
            // Peaks fall between samples at high frequencies, so compare power.
            let power = out[24000..].iter().map(|s| s * s).sum::<f32>() / 24000.0;
            let measured = to_db((power * 2.0).sqrt() / 0.1);
            let shown = eq_curve(&values, 48000.0, std::iter::once(f))[0];
            assert!((measured - shown).abs() < 0.2, "{f} Hz: heard {measured}, shown {shown}");
        }
        // Shelves reach their full gain at the ends of the spectrum.
        let mut v = Kind::Eq.defaults();
        (v[2], v[10]) = (6.0, -6.0);
        let c = eq_curve(&v, 48000.0, [10.0, 23000.0].into_iter());
        assert!((c[0] - 6.0).abs() < 0.3 && (c[1] + 6.0).abs() < 0.3, "{c:?}");
    }

    #[test]
    fn compressor_follows_its_ratio() {
        // 12 dB over the threshold at 4:1 leaves 3 dB.
        let (out, fx) = run(Kind::Compressor, &[-18.0, 4.0, 0.1, 1000.0, 0.0, 0.0, 100.0], &vec![db(-6.0); 48000]);
        assert!((to_db(out[47999]) + 15.0).abs() < 0.1);
        assert!((fx.reduction() + 9.0).abs() < 0.1);
    }

    #[test]
    fn gate_closes_only_on_quiet_sound() {
        let v = Kind::Gate.defaults();
        assert!(peak(&run(Kind::Gate, &v, &sine(200.0, 0.001, 48000)).0[40000..]) < 0.0001);
        assert!(peak(&run(Kind::Gate, &v, &sine(200.0, 0.5, 48000)).0[40000..]) > 0.49);
    }

    #[test]
    fn limiter_never_exceeds_the_ceiling() {
        let mut s = sine(330.0, 0.9, 48000);
        s[20000] = 5.0;
        let (out, fx) = run(Kind::Limiter, &[12.0, -1.0, 50.0], &s);
        assert!(peak(&out) <= db(-1.0) + 1e-6);
        // Quiet material only moves by the latency.
        let quiet = sine(330.0, 0.1, 4800);
        let (out, _) = run(Kind::Limiter, &[0.0, -1.0, 50.0], &quiet);
        assert!((out[2000 + fx.latency()] - quiet[2000]).abs() < 1e-6);
    }

    #[test]
    fn delay_repeats_on_time_and_reverb_dies_away() {
        let mut s = vec![0.0; 96000];
        s[0] = 1.0;
        // An eighth at 120 bpm is a quarter of a second.
        let (out, _) = run(Kind::Delay, &[4.0, 350.0, 50.0, 20000.0, 0.0, 100.0], &s);
        let loudest = |from: usize, to: usize| (from..to).max_by(|a, b| out[*a].abs().total_cmp(&out[*b].abs())).unwrap();
        assert!(loudest(100, 20000).abs_diff(12000) < 2);
        assert!(loudest(20000, 30000).abs_diff(24000) < 3);
        let (out, _) = run(Kind::Reverb, &Kind::Reverb.defaults(), &s);
        let (early, late) = (peak(&out[3000..12000]), peak(&out[86000..]));
        assert!(early > 0.001 && late < early * 0.2, "{early} {late}");
    }
}
