//! Effects that come with TapeRoom. Settings live in the project (so undo and
//! saving just work) and are copied here as atomics for the audio thread.

use crate::engine::{Fx, FxContext};
use crate::spectrum::{self, Denoiser, Scope};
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
    DeEsser,
    Denoise,
    Saturation,
    Chorus,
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

impl Param {
    /// The setting at a place between 0 and 1 of its range.
    pub fn at(&self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        if !self.steps.is_empty() {
            (self.max * x).round()
        } else if self.log {
            self.min * (self.max / self.min).powf(x)
        } else {
            self.min + (self.max - self.min) * x
        }
    }

    /// The place of a setting in its range, from 0 to 1.
    pub fn place(&self, v: f32) -> f32 {
        let x = if self.log { (v / self.min).ln() / (self.max / self.min).ln() } else { (v - self.min) / (self.max - self.min) };
        x.clamp(0.0, 1.0)
    }
}

const fn lin(
name: &'static str, unit: &'static str, min: f32, max: f32, default: f32) -> Param {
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

const DE_ESSER: &[Param] = &[
    log("Frequency", "Hz", 2500.0, 12000.0, 5500.0),
    // Compared with the whole voice, so it works the same for loud and quiet singers.
    lin("Threshold", "dB", -36.0, 0.0, -14.0),
    lin("Range", "dB", 0.0, 24.0, 9.0),
    switch("Listen", &["Off", "On"]),
];
const DENOISE: &[Param] = &[
    lin("Reduction", "dB", 0.0, 40.0, 14.0),
    lin("Sensitivity", "dB", -6.0, 12.0, 2.0),
];
const SATURATION: &[Param] = &[
    switch("Type", &["Tape", "Tube", "Clip"]),
    lin("Drive", "dB", 0.0, 30.0, 8.0),
    log("Tone", "Hz", 1500.0, 20000.0, 20000.0),
    lin("Output", "dB", -18.0, 18.0, 0.0),
    lin("Mix", "%", 0.0, 100.0, 100.0),
];
const CHORUS: &[Param] = &[
    log("Rate", "Hz", 0.05, 8.0, 0.6),
    lin("Depth", "%", 0.0, 100.0, 35.0),
    lin("Delay", "ms", 3.0, 30.0, 12.0),
    lin("Width", "%", 0.0, 100.0, 100.0),
    lin("Mix", "%", 0.0, 100.0, 40.0),
];

pub const ALL: [Kind; 11] = [
    Kind::Eq,
    Kind::Compressor,
    Kind::Gate,
    Kind::Delay,
    Kind::Reverb,
    Kind::Limiter,
    Kind::Tune,
    Kind::DeEsser,
    Kind::Denoise,
    Kind::Saturation,
    Kind::Chorus,
];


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
            Kind::DeEsser => "De-esser",
            Kind::Denoise => "Noise Reduction",
            Kind::Saturation => "Saturation",
            Kind::Chorus => "Chorus",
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
            Kind::DeEsser => DE_ESSER,
            Kind::Denoise => DENOISE,
            Kind::Saturation => SATURATION,
            Kind::Chorus => CHORUS,
        }
    }

    /// Can be steered by the sound of another track.
    pub fn has_key(self) -> bool {
        matches!(self, Kind::Compressor | Kind::Gate)
    }

    pub fn defaults(self) -> Vec<f32> {
        self.params().iter().map(|p| p.default).collect()
    }
}

const MAX_PARAMS: usize = 12;
const MAX_RATE: usize = 192_000;
const CHORUS_SIZE: usize = MAX_RATE / 20;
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
    /// What comes out, for the picture behind the curve of the equalizer.
    pub scope: Option<Scope>,
    rt: Mutex<State>,
}

enum State {
    Eq([[Memory; 2]; 5]),
    Dynamics { level: f32, hold: f32 },
    Delay { buf: [Vec<f32>; 2], at: usize, low: [f32; 2], time: f32 },
    Reverb(Box<Reverb>),
    Limiter { buf: [[f32; AHEAD]; 2], want: [f32; AHEAD], held: [f32; AHEAD], at: usize, gain: f32 },
    Tune(Box<Tuner>),
    DeEsser { memory: [[Memory; 4]; 2], level: [f32; 2], cut: f32 },
    Denoise(Box<Denoiser>),
    Saturation { last: [f64; 2], low: [f32; 2], slow: [f32; 2] },
    Chorus { buf: [Vec<f32>; 2], at: usize, turn: f32 },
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
            Kind::DeEsser => State::DeEsser { memory: Default::default(), level: [0.0; 2], cut: 0.0 },
            Kind::Denoise => State::Denoise(Box::new(Denoiser::new())),
            Kind::Saturation => State::Saturation { last: [0.0; 2], low: [0.0; 2], slow: [0.0; 2] },
            Kind::Chorus => State::Chorus { buf: [vec![0.0; CHORUS_SIZE], vec![0.0; CHORUS_SIZE]], at: 0, turn: 0.0 },

        };
        let b = Builtin { kind, bypass: AtomicBool::new(false), params: Default::default(), reduction: AtomicU32::new(0), pitch: Default::default(), scope: (kind == Kind::Eq).then(Scope::new), rt: Mutex::new(rt) };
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
            Kind::Denoise => spectrum::SIZE,
            _ => 0,
        }
    }

    fn set_param(&self, id: u32, place: f32) {
        if let Some(p) = self.kind.params().get(id as usize) {
            self.params[id as usize].store(p.at(place).to_bits(), Relaxed);
        }
    }

    fn process(&self, l: &mut [f32], r: &mut [f32], ctx: &FxContext) {
        self.process_keyed(l, r, None, ctx);
    }

    fn process_keyed(&self, l: &mut [f32], r: &mut [f32], key: Option<[&[f32]; 2]>, ctx: &FxContext) {
        if self.bypass
.load(Relaxed) {
            self.reduction.store(0, Relaxed);
            if let Some(s) = &self.scope {
                s.write(l, r);
            }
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
                l.iter_mut().chain(r.iter_mut()).for_each(|s| *s *= gain);
                if let Some(s) = &self.scope {
                    s.write(l, r);
                }
            }
            State::Dynamics { level, hold } => {
                let mut most = 0f32;
                let loud = |i: usize, l: f32, r: f32| match key {
                    Some([kl, kr]) => kl[i].abs().max(kr[i].abs()),
                    None => l.abs().max(r.abs()),
                };
                if self.kind == Kind::Compressor {
                    let [threshold, ratio, attack, release, knee, makeup, mix] = std::array::from_fn(|i| self.get(i));
                    let (attack, release, makeup, mix) = (speed(attack), speed(release), db(makeup), mix / 100.0);
                    for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
                        let want = compress(to_db(loud(i, *l, *r)), threshold, ratio, knee);
                        *level += (want - *level) * if want < *level { attack } else { release };
                        most = most.min(*level);
                        let g = db(*level) * makeup * mix + 1.0 - mix;
                        *l *= g;
                        *r *= g;
                    }
                } else {
                    let [threshold, range, attack, hold_ms, release] = std::array::from_fn(|i| self.get(i));
                    let (attack, release) = (speed(attack), speed(release));
                    for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
                        if to_db(loud(i, *l, *r)) > threshold {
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
            State::DeEsser { memory, level, cut } => {
                let [freq, threshold, range, listen] = std::array::from_fn(|i| self.get(i));
                let (above, below) = (high_pass(freq, rate), low_pass(freq, rate));
                let (fall, attack, release) = (speed(30.0), speed(0.8), speed(45.0));
                let mut most = 0f32;
                for (l, r) in l.iter_mut().zip(r) {
                    // Each filter twice: such a pair of halves adds up to an even whole.
                    let (mut high, mut low) = ([*l, *r], [*l, *r]);
                    for (c, m) in memory.iter_mut().enumerate() {
                        high[c] = above.step(above.step(high[c], &mut m[0]), &mut m[1]);
                        low[c] = below.step(below.step(low[c], &mut m[2]), &mut m[3]);
                    }
                    let now = [high[0].abs().max(high[1].abs()), l.abs().max(r.abs())];
                    for (level, now) in level.iter_mut().zip(now) {
                        *level = now.max(*level - *level * fall);
                    }
                    let over = to_db(level[0]) - to_db(level[1]) - threshold;
                    // Hiss in the pauses is not an S.
                    let want = if level[1] > 0.0005 { -(over * 1.5).clamp(0.0, range) } else { 0.0 };
                    *cut += (want - *cut) * if want < *cut { attack } else { release };
                    most = most.min(*cut);
                    if listen >= 0.5 {
                        [*l, *r] = high;
                    } else {
                        let g = db(*cut);
                        *l = low[0] + high[0] * g;
                        *r = low[1] + high[1] * g;
                    }
                }
                self.reduction.store(most.to_bits(), Relaxed);
            }
            State::Denoise(d) => {
                let [reduction, sensitivity] = std::array::from_fn(|i| self.get(i));
                d.run(l, r, rate, db(-reduction), db(sensitivity).powi(2));
                self.reduction.store(to_db(d.change).to_bits(), Relaxed);
            }
            State::Saturation { last, low, slow } => {
                let [shape, drive, tone, output, mix] = std::array::from_fn(|i| self.get(i));
                let shape = shape.round() as usize;
                let push = db(drive);
                // Louder input is made up for in part, as the peaks get rounder.
                let output = db(output) * push.powf(-0.65);
                let damp = 1.0 - (-TAU * tone.min(rate * 0.45) / rate).exp();
                let damp = if tone > 19_500.0 { 1.0 } else { damp };
                let dc = 1.0 - (-TAU * 8.0 / rate).exp();
                let mix = mix / 100.0;
                for (c, buf) in [l, r].into_iter().enumerate() {
                    for s in buf {
                        let x = (*s * push) as f64;
                        let step = x - last[c];
                        // The mean of the curve between two samples: hardly any
                        // of the false tones that a curve alone would add.
                        let y = if step.abs() < 1e-4 { bend(shape, (x + last[c]) / 2.0) } else { (area(shape, x) - area(shape, last[c])) / step } as f32;
                        last[c] = if x.is_finite() { x } else { 0.0 };
                        low[c] += (y - low[c]) * damp;
                        slow[c] += (low[c] - slow[c]) * dc;
                        if !low[c].is_finite() {
                            (low[c], slow[c]) = (0.0, 0.0);
                        }
                        let wet = if shape == 1 { low[c] - slow[c] } else { low[c] };
                        *s = *s * (1.0 - mix) + wet * output * mix;
                    }
                }
            }
            State::Chorus { buf, at, turn } => {
                let [speed, depth, delay, width, mix] = std::array::from_fn(|i| self.get(i));
                let ms = 0.001 * rate;
                let sway = (depth / 100.0 * 6.0).min(delay - 1.5).max(0.0) * ms * 0.5;
                let middle = delay * ms;
                let (width, mix) = (width / 100.0, mix / 100.0);
                for (l, r) in l.iter_mut().zip(r) {
                    (buf[0][*at], buf[1][*at]) = (*l, *r);
                    *turn = (*turn + speed / rate).fract();
                    let mut wet = [0.0; 2];
                    for (c, wet) in wet.iter_mut().enumerate() {
                        for voice in 0..2 {
                            // The sides sway against each other as they get wider.
                            let turn = *turn + voice as f32 * 0.37 + c as f32 * 0.25 * width;
                            let back = middle * (1.0 + voice as f32 * 0.27) + (TAU * turn).sin() * sway;
                            let whole = back as usize;
                            let part = back - whole as f32;
                            let read = |n: usize| buf[c][(*at + CHORUS_SIZE - n) % CHORUS_SIZE];
                            *wet += (read(whole) * (1.0 - part) + read(whole + 1) * part) * 0.7;
                        }
                    }
                    *at = (*at + 1) % CHORUS_SIZE;
                    *l += (wet[0] - *l * 0.5) * mix;
                    *r += (wet[1] - *r * 0.5) * mix;
                }
            }
            State::Reverb(v) => v.run(
l, r, rate, std::array::from_fn(|i| self.get(i))),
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

/// The curves of the saturation: tape, tube (which treats up and down
/// differently) and hard clipping.
fn bend(shape: usize, x: f64) -> f64 {
    match shape {
        0 => x.tanh(),
        1 => (x + LEAN).tanh() - LEAN.tanh(),
        _ => x.clamp(-1.0, 1.0),
    }
}

const LEAN: f64 = 0.35;

/// The area under `bend`.
fn area(shape: usize, x: f64) -> f64 {
    let under_tanh = |x: f64| x.abs() + (-2.0 * x.abs()).exp().ln_1p() - std::f64::consts::LN_2;
    match shape {
        0 => under_tanh(x),
        1 => under_tanh(x + LEAN) - x * LEAN.tanh(),
        _ if x.abs() < 1.0 => x * x / 2.0,
        _ => x.abs() - 0.5,
    }
}

fn low_pass(f: f32, rate: f32) -> Biquad {
    let (s, c) = (TAU * f.min(rate * 0.45) / rate).sin_cos();
    let a = s * FRAC_1_SQRT_2;
    Biquad::new([(1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0], [1.0 + a, -2.0 * c, 1.0 - a])
}

fn high_pass(f: f32, rate: f32) -> Biquad {
    let (s, c) = (TAU * f.min(rate * 0.45) / rate).sin_cos();
    let a = s * FRAC_1_SQRT_2;
    Biquad::new([(1.0 + c) / 2.0, -1.0 - c, (1.0 + c) / 2.0], [1.0 + a, -2.0 * c, 1.0 - a])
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

    fn step(&self, x: f32, m: &mut Memory) -> f32 {
        let [b0, b1, b2, a1, a2] = self.0;
        let y = b0 * x + m.0;
        *m = Memory(b1 * x - a1 * y + m.1, b2 * x - a2 * y);
        if !y.is_finite() {
            *m = Memory::default();
            return 0.0;
        }
        y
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
    let low_cut = (v[0] > 20.5).then(|| high_pass(v[0], rate));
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

    const CTX: FxContext = FxContext { playing: true, recording: false, pos: 0, rate: 48000.0, beat: 0.0, bpm: 120.0, beats_per_bar: 4 };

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
    fn the_picture_behind_the_equalizer_shows_what_comes_out() {
        let rate = 48000.0;
        let mut values = Kind::Eq.defaults();
        let near = |levels: &[f32], f: f32| {
            let i = (f / rate * Scope::SIZE as f32).round() as usize;
            levels[i - 2..=i + 2].iter().copied().fold(f32::MIN, f32::max)
        };
        // Two tones, one of them raised.
        let sound: Vec<f32> = sine(300.0, 0.1, 9600).iter().zip(sine(3000.0, 0.1, 9600)).map(|(a, b)| a + b).collect();
        let (_, fx) = run(Kind::Eq, &values, &sound);
        let flat = fx.scope.as_ref().unwrap().levels();
        assert!((near(&flat, 300.0) + 20.0).abs() < 1.6 && near(&flat, 9000.0) < -80.0, "{} {}", near(&flat, 300.0), near(&flat, 9000.0));
        (values[6], values[7]) = (3000.0, 12.0);
        let (_, fx) = run(Kind::Eq, &values, &sound);
        let raised = fx.scope.as_ref().unwrap().levels();
        assert!((near(&raised, 3000.0) - near(&flat, 3000.0) - 12.0).abs() < 0.5);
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

    fn noise(n: usize) -> Vec<f32> {
        let mut x = 0x2545_F491u32;
        (0..n).map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32 * 2.0 - 1.0
        }).collect()
    }

    fn level(s: &[f32]) -> f32 {
        to_db((s.iter().map(|s| s * s).sum::<f32>() / s.len() as f32).sqrt())
    }

    #[test]
    fn noise_is_reduced_and_the_voice_stays() {
        // Three seconds of hiss, then a voice with some harmonics over it.
        let voice = |i: usize| if i < 144_000 { 0.0 } else { [220.0, 440.0, 660.0, 1100.0].iter().map(|f| (TAU * f * i as f32 / 48000.0).sin() * 0.08).sum::<f32>() };
        let hiss: Vec<f32> = noise(240_000).iter().map(|s| s * 0.005).collect();
        let input: Vec<f32> = hiss.iter().enumerate().map(|(i, s)| s + voice(i)).collect();
        let (out, fx) = run(Kind::Denoise, &Kind::Denoise.defaults(), &input);
        let quieter = level(&hiss[48000..140_000]) - level(&out[48000..140_000]);
        assert!(quieter > 11.0, "only {quieter} dB");
        let clean: Vec<f32> = (0..240_000).map(voice).collect();
        let late = fx.latency();
        let rest: Vec<f32> = (170_000..230_000).map(|i| out[i + late] - clean[i]).collect();
        // What differs from the clean voice is far below it, and below the hiss.
        assert!(level(&rest) < level(&hiss) - 6.0, "{} {}", level(&rest), level(&hiss));
        assert!((level(&out[170_000..230_000]) - level(&clean[170_000..230_000])).abs() < 0.3);
    }

    #[test]
    fn noise_reduction_at_zero_changes_nothing() {
        let input = sine(500.0, 0.3, 24_000);
        let (out, fx) = run(Kind::Denoise, &[0.0, 0.0], &input);
        for i in 4000..20_000 {
            assert!((out[i + fx.latency()] - input[i]).abs() < 1e-4, "{i}");
        }
    }

    #[test]
    fn de_esser_only_touches_sibilants() {
        let v = Kind::DeEsser.defaults();
        let vowel: Vec<f32> = sine(250.0, 0.3, 48000).iter().zip(sine(1200.0, 0.1, 48000)).map(|(a, b)| a + b).collect();
        let (out, _) = run(Kind::DeEsser, &v, &vowel);
        assert!((level(&out[24000..]) - level(&vowel[24000..])).abs() < 0.1);
        let (out, fx) = run(Kind::DeEsser, &v, &sine(8000.0, 0.2, 48000));
        let less = level(&sine(8000.0, 0.2, 48000)) - level(&out[24000..]);
        assert!((6.0..10.0).contains(&less) && fx.reduction() < -8.0, "{less} {}", fx.reduction());
    }

    #[test]
    fn saturation_adds_harmonics_without_false_tones() {
        // 9 kHz: its harmonics lie above 24 kHz and would fold back as new tones.
        let tone = |s: &[f32], f: f32| {
            let (re, im) = s.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, s)| {
                let (y, x) = (TAU * (f * i as f32 / 48000.0).fract()).sin_cos();
                (a + s * x, b + s * y)
            });
            to_db(re.hypot(im) * 2.0 / s.len() as f32)
        };
        let set = |shape: f32| [shape, 12.0, 20000.0, 0.0, 100.0];
        for shape in 0..3 {
            let (out, _) = run(Kind::Saturation, &set(shape as f32), &sine(500.0, 0.5, 48000));
            let first = tone(&out[24000..], 500.0);
            assert!((first - to_db(0.5)).abs() < 4.0, "{shape}: {first}");
            let extra = if shape == 1 { 1000.0 } else { 1500.0 };
            assert!(tone(&out[24000..], extra) > first - 30.0, "{shape}");
        }
        let (out, _) = run(Kind::Saturation, &set(0.0), &sine(9000.0, 0.5, 48000));
        assert!(tone(&out[24000..], 21000.0) < tone(&out[24000..], 9000.0) - 22.0);
    }

    #[test]
    fn chorus_widens_and_keeps_its_level() {
        let fx = Builtin::new(Kind::Chorus);
        let (mut l, mut r) = (sine(300.0, 0.3, 96000), sine(300.0, 0.3, 96000));
        for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
            fx.process(l, r, &CTX);
        }
        let side: Vec<f32> = l.iter().zip(&r).map(|(a, b)| a - b).collect();
        assert!(level(&side[9600..]) > -40.0);
        assert!((level(&l) - level(&sine(300.0, 0.3, 96000))).abs() < 4.0);
    }

    #[test]
    fn another_sound_can_steer_the_compressor() {
        let fx = Builtin::new(Kind::Compressor);
        fx.set(&[-30.0, 8.0, 1.0, 50.0, 0.0, 0.0, 100.0]);
        let (loud, quiet) = (vec![0.5; 4800], vec![0.0; 4800]);
        for (key, ducked) in [(&loud, true), (&quiet, false)] {
            let (mut l, mut r) = (vec![0.2; 4800], vec![0.2; 4800]);
            for _ in 0..4 {
                (l, r) = (vec![0.2; 4800], vec![0.2; 4800]);
                fx.process_keyed(&mut l, &mut r, Some([key, key]), &CTX);
            }
            assert_eq!(l[4799] < 0.05, ducked, "{}", l[4799]);
            assert_eq!(l[4799], r[4799]);
        }
    }

    #[test]
    fn places_in_a_range_go_both_ways() {
        for kind in ALL {
            for p in kind.params() {
                assert!((p.at(p.place(p.default)) - p.default).abs() < (p.max - p.min) * 1e-4, "{} {}", kind.name(), p.name);
                assert_eq!((p.at(0.0), p.place(p.max)), (p.min, 1.0));
            }
        }
    }
}
