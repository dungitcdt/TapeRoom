//! Real-time audio engine. `Processor` runs inside the audio callback: it must
//! never allocate, free, block or touch the disk. The UI describes what to play
//! with an immutable `Graph` and swaps it in through a queue; replaced graphs
//! travel back through a second queue to be freed on the UI thread.

use crate::loudness::Tap;
use crate::media::AudioSource;
use crate::tempo::TempoMap;
use crate::model::Input;
use crossbeam_channel::{Receiver, Sender, bounded};
use std::f32::consts::{FRAC_PI_4, SQRT_2, TAU};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub const MAX_BLOCK: usize = 1024;
/// Longest plugin latency that can be compensated, in samples.
pub const MAX_DELAY: usize = 1 << 16;

#[derive(Clone, Copy)]
pub struct FxContext {
    pub playing: bool,
    pub recording: bool,
    pub pos: i64,
    pub rate: f64,
    /// Position counted in beats.
    pub beat: f64,
    pub bpm: f64,
    pub beats_per_bar: u32,
}

/// An insert effect. `process` is called on the audio thread.
pub trait Fx: Send + Sync {
    fn process(&self, l: &mut [f32], r: &mut [f32], ctx: &FxContext);
    fn latency(&self) -> usize;
    /// Like `process`, steered by another sound for effects that know how.
    fn process_keyed(&self, l: &mut [f32], r: &mut [f32], _key: Option<[&[f32]; 2]>, ctx: &FxContext) {
        self.process(l, r, ctx);
    }
    /// Moves a setting to a place from 0 to 1. Called on the audio thread.
    fn set_param(&self, _id: u32, _place: f32) {}
}


/// The course of a value: places from 0 to 1 at positions in samples.
pub struct Curve(pub Vec<(i64, f32)>);

impl Curve {
    fn at(&self, pos: i64) -> f32 {
        let i = self.0.partition_point(|p| p.0 <= pos);
        match (i.checked_sub(1).map(|i| self.0[i]), self.0.get(i)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((pos - a.0) as f32 / (b.0 - a.0) as f32),
            (Some(a), None) => a.1,
            (None, b) => b.map_or(0.0, |b| b.1),
        }
    }
}

/// An effect in its place in a chain.
pub struct Insert {
    pub fx: Arc<dyn Fx>,
    /// Index into `Graph::keys` of the sound that steers it.
    pub key: Option<usize>,
    pub lanes: Vec<(u32, Curve)>,
}

impl Insert {
    #[cfg(any(test, debug_assertions))]
    pub fn new(fx: Arc<dyn Fx>) -> Self {
        Insert { fx, key: None, lanes: vec![] }
    }

    fn run(&self, l: &mut [f32], r: &mut [f32], keys: &[[Vec<f32>; 2]], ctx: &FxContext) {
        for (id, curve) in &self.lanes {
            self.fx.set_param(*id, curve.at(ctx.pos));
        }
        let key = self.key.and_then(|k| keys.get(k)).map(|k| [&k[0][..l.len()], &k[1][..l.len()]]);
        self.fx.process_keyed(l, r, key, ctx);
    }
}

/// Volume and pan as they change through the song.
pub struct Moves {
    pub volume: Option<Curve>,
    pub pan: Option<Curve>,
    /// Goes on top of the volume, for groups.
    pub scale: f32,
}

impl Default for Moves {
    fn default() -> Self {
        Moves { volume: None, pan: None, scale: 1.0 }
    }
}

impl Moves {
    /// Gains for the end of a block. A silent track stays silent.
    fn gains(&self, gain: f32, pan: f32, pos: i64) -> [f32; 2] {
        let gain = match &self.volume {
            Some(c) => crate::model::db_to_gain(crate::model::volume_at(c.at(pos))) * self.scale,
            None => gain,
        };
        pan_gains(gain, self.pan.as_ref().map_or(pan, |c| c.at(pos) * 2.0 - 1.0))
    }
}

pub struct GClip {

    pub source: Arc<AudioSource>,
    pub start: i64,
    pub len: i64,
    /// Source sample = timeline sample + shift.
    pub shift: i64,
    pub fade_in: i64,
    pub fade_out: i64,
    pub gain: f32,
}

#[derive(Default)]
pub struct Peak([AtomicU32; 2]);

impl Peak {
    fn put(&self, ch: usize, buf: &[f32]) {
        let peak = buf.iter().fold(0f32, |m, s| m.max(s.abs()));
        if peak > f32::from_bits(self.0[ch].load(Relaxed)) {
            self.0[ch].store(peak.to_bits(), Relaxed);
        }
    }

    /// Highest level since the last call.
    pub fn take(&self) -> [f32; 2] {
        [0, 1].map(|c| f32::from_bits(self.0[c].swap(0, Relaxed)))
    }
}

/// Audio state that must survive a graph swap. The mutex is only ever tried
/// from the audio thread, and nothing else holds it while audio runs.
pub struct StripState {
    pub peak: Peak,
    /// Input gain at the end of the last block, as the bits of an f32.
    trim: AtomicU32,
    rt: Mutex<StripRt>,
}

struct StripRt {
    gain: [f32; 2],
    sends: [f32; MAX_SENDS],
    delay: Vec<[f32; 2]>,
    write: usize,
}

impl StripState {
    pub fn new() -> Arc<Self> {
        Arc::new(StripState {
            peak: Peak::default(),
            trim: AtomicU32::new(1f32.to_bits()),
            rt: Mutex::new(StripRt { gain: [0.0; 2], sends: [0.0; MAX_SENDS], delay: vec![[0.0; 2]; MAX_DELAY], write: 0 }),
        })
    }
}

/// Where a track goes after its fader.
#[derive(Clone, Copy, PartialEq)]
pub enum Out {
    Master,
    /// Index into `Graph::buses`.
    Bus(usize),
    Nowhere,
}

pub const MAX_SENDS: usize = 8;

/// Collects tracks and sends. Buses always play into the master.
pub struct GBus {
    pub gain: f32,
    pub pan: f32,
    pub moves: Moves,
    pub fx: Vec<Insert>,
    pub state: Arc<StripState>,
    buf: [Vec<f32>; 2],
}

impl GBus {
    pub fn new(gain: f32, pan: f32, fx: Vec<Insert>, state: Arc<StripState>) -> Self {
        GBus { gain, pan, moves: Moves::default(), fx, state, buf: [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]] }
    }
}

pub struct GTrack {
    pub id: u64,
    pub clips: Vec<GClip>,
    /// Its clips are silent where a recording replaces them.
    pub armed: bool,
    pub input: Input,
    pub monitor: bool,
    /// Gain in front of the effects, for clips and live input alike.
    pub trim: f32,
    pub gain: f32,
    pub pan: f32,
    pub moves: Moves,
    pub fx: Vec<Insert>,
    /// Index into `Graph::keys` where other effects listen to it.
    pub key: Option<usize>,
    pub state: Arc<StripState>,
    pub out: Out,
    /// (bus index, gain), after the fader. At most `MAX_SENDS`.
    pub sends: Vec<(usize, f32)>,
}

impl GTrack {
    /// An empty track.
    #[cfg(any(test, debug_assertions))]
    pub fn new(input: Input, state: Arc<StripState>) -> Self {
        GTrack { id: 0, clips: vec![], armed: false, input, monitor: false, trim: 1.0, gain: 1.0, pan: 0.0, moves: Moves::default(), fx: vec![], key: None, state, out: Out::Master, sends: vec![] }
    }
}

pub struct Graph {
    pub tracks: Vec<GTrack>,
    pub buses: Vec<GBus>,
    /// Delays what goes straight to the master while the buses work.
    pub dry: Arc<StripState>,
    pub master_fx: Vec<Insert>,
    /// Sounds that steer effects elsewhere. Tracks that provide one come first.
    pub keys: Vec<[Vec<f32>; 2]>,
    pub loudness: Option<Arc<Tap>>,
    pub master_gain: f32,
    pub master: Arc<StripState>,
    pub metronome: bool,
    pub tempo: TempoMap,
    pub beats_per_bar: u32,
    pub loop_range: Option<(i64, i64)>,
}

impl Graph {
    /// Just these tracks, with nothing on the master.
    #[cfg(any(test, debug_assertions))]
    pub fn of(tracks: Vec<GTrack>) -> Self {
        Graph {
            tracks,
            buses: vec![],
            dry: StripState::new(),
            master_fx: vec![],
            keys: vec![],
            loudness: None,
            master_gain: 1.0,
            master: StripState::new(),
            metronome: false,
            tempo: TempoMap::new(120.0, &[]),
            beats_per_bar: 4,
            loop_range: None,
        }
    }

    fn track_latency(&self) -> usize {
        self.tracks.iter().map(|t| fx_latency(&t.fx)).max().unwrap_or(0).min(MAX_DELAY - 1)
    }

    fn bus_latency(&self) -> usize {
        self.buses.iter().map(|b| fx_latency(&b.fx)).max().unwrap_or(0).min(MAX_DELAY - 1)
    }

    /// Delay between the transport position and what comes out of the master.
    pub fn latency(&self) -> usize {
        self.track_latency() + self.bus_latency() + fx_latency(&self.master_fx)
    }
}

/// Room for the sound of one track that steers others.
pub fn key_buffer() -> [Vec<f32>; 2] {
    [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]]
}

fn fx_latency(fx: &[Insert]) -> usize {
    fx.iter().map(|f| f.fx.latency()).sum()
}

/// Sound arriving from another program, on a clock of its own.
pub struct Link {
    input: rtrb::Consumer<f32>,
    rate: usize,
    primed: bool,
    buf: [Vec<f32>; 2],
}

impl Link {
    pub fn new(input: rtrb::Consumer<f32>, rate: u32) -> Self {
        Link { input, rate: rate as usize, primed: false, buf: [vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]] }
    }

    /// Fetches the next `n` frames. A 25 ms reserve hides scheduling jitter; it
    /// is rebuilt after a gap, and trimmed if the clocks drift apart.
    fn pull(&mut self, n: usize) {
        let reserve = n + self.rate / 40;
        let mut have = self.input.slots() / 2;
        if have > reserve * 3 || !self.primed && have > reserve {
            if let Ok(c) = self.input.read_chunk((have - reserve) * 2) {
                c.commit_all();
            }
            have = reserve;
        }
        self.primed = if self.primed { have >= n } else { have >= reserve };
        let [l, r] = &mut self.buf;
        match self.input.read_chunk(n * 2) {
            Ok(chunk) if self.primed => {
                let (a, b) = chunk.as_slices();
                for (i, s) in a.iter().chain(b).enumerate() {
                    if i % 2 == 0 { l[i / 2] = *s } else { r[i / 2] = *s }
                }
                chunk.commit_all();
            }
            _ => {
                l[..n].fill(0.0);
                r[..n].fill(0.0);
            }
        }
    }
}

pub struct RecTrack {
    pub input: Input,
    pub out: rtrb::Producer<f32>,
}

/// Dropping a `RecTake` closes its queues, which tells the disk writer the take
/// is complete. That holds for a normal stop and for a lost device alike.
pub struct RecTake {
    pub tracks: Vec<RecTrack>,
    pub start: Arc<AtomicI64>,
    pub overflow: Arc<AtomicBool>,
    /// The part of the timeline that is being replaced.
    pub region: (i64, i64),
    /// Goes round here, making a new take each time.
    pub looped: Option<(i64, i64)>,
}

pub enum Cmd {
    Graph(Box<Graph>),
    /// Starts playing after this many samples of count-in.
    Play { count_in: i64 },
    Stop,
    Seek(i64),
    /// Connects or disconnects the linked program.
    Link(Option<Box<Link>>),
    Record(Box<RecTake>),
    StopRecord,
}

pub enum Garbage {
    Graph(#[allow(dead_code)] Box<Graph>),
    Take(#[allow(dead_code)] Box<RecTake>),
    Link(#[allow(dead_code)] Box<Link>),
}

#[derive(Default)]
pub struct Shared {
    pub pos: AtomicI64,
    pub playing: AtomicBool,
    pub counting_in: AtomicBool,
    /// Share of the available time spent processing, in 1/1000.
    pub load: AtomicU32,
}

pub struct EngineHandle {
    pub cmd: Sender<Cmd>,
    pub garbage: Receiver<Garbage>,
}

pub struct Processor {
    rate: f64,
    shared: Arc<Shared>,
    cmd: Receiver<Cmd>,
    garbage: Sender<Garbage>,
    graph: Option<Box<Graph>>,
    link: Option<Box<Link>>,
    take: Option<Box<RecTake>>,
    playing: bool,
    pos: i64,
    count_in: i64,
    l: Vec<f32>,
    r: Vec<f32>,
    mix_l: Vec<f32>,
    mix_r: Vec<f32>,
}

impl Processor {
    pub fn new(rate: f64, shared: Arc<Shared>) -> (Processor, EngineHandle) {
        let (cmd_tx, cmd) = bounded(256);
        // Larger than the command queue, so returning garbage never fails.
        let (garbage, garbage_rx) = bounded(1024);
        shared.playing.store(false, Relaxed);
        shared.counting_in.store(false, Relaxed);
        let buf = || vec![0.0; MAX_BLOCK];
        let p = Processor {
            rate,
            pos: shared.pos.load(Relaxed),
            shared,
            cmd,
            garbage,
            graph: None,
            link: None,
            take: None,
            playing: false,
            count_in: 0,
            l: buf(),
            r: buf(),
            mix_l: buf(),
            mix_r: buf(),
        };
        (p, EngineHandle { cmd: cmd_tx, garbage: garbage_rx })
    }

    fn drain_commands(&mut self) {
        while let Ok(cmd) = self.cmd.try_recv() {
            match cmd {
                Cmd::Graph(g) => {
                    if let Some(old) = self.graph.replace(g) {
                        let _ = self.garbage.try_send(Garbage::Graph(old));
                    }
                }
                Cmd::Play { count_in } => {
                    self.count_in = count_in;
                    self.playing = true;
                }
                Cmd::Stop => {
                    self.playing = false;
                    self.count_in = 0;
                }
                Cmd::Seek(p) => self.pos = p.max(0),
                Cmd::Link(l) => {
                    if let Some(old) = std::mem::replace(&mut self.link, l) {
                        let _ = self.garbage.try_send(Garbage::Link(old));
                    }
                }
                Cmd::Record(t) => {
                    if let Some(old) = self.take.replace(t) {
                        let _ = self.garbage.try_send(Garbage::Take(old));
                    }
                }
                Cmd::StopRecord => {
                    if let Some(old) = self.take.take() {
                        let _ = self.garbage.try_send(Garbage::Take(old));
                    }
                }
            }
        }
    }

    /// `ins` holds one buffer per device channel, each at least `frames` long.
    pub fn process(&mut self, ins: &[Vec<f32>], frames: usize, out_l: &mut [f32], out_r: &mut [f32]) {
        let began = std::time::Instant::now();
        flush_denormals();
        self.drain_commands();
        let mut done = 0;
        while done < frames {
            let mut n = MAX_BLOCK.min(frames - done);
            let loop_range = match &self.take {
                Some(t) => t.looped,
                None => self.graph.as_ref().and_then(|g| g.loop_range),
            };
            if self.count_in > 0 {
                n = n.min(self.count_in as usize);
            } else if let (true, Some((_, end))) = (self.playing, loop_range)
                && self.pos < end
            {
                n = n.min((end - self.pos) as usize);
            }
            self.block(ins, done, n);
            out_l[done..done + n].copy_from_slice(&self.mix_l[..n]);
            out_r[done..done + n].copy_from_slice(&self.mix_r[..n]);
            if self.count_in > 0 {
                self.count_in -= n as i64;
            } else if self.playing {
                self.pos += n as i64;
                if let Some((start, end)) = loop_range
                    && self.pos == end
                {
                    self.pos = start;
                }
            }
            done += n;
        }
        self.shared.pos.store(self.pos, Relaxed);
        self.shared.playing.store(self.playing, Relaxed);
        self.shared.counting_in.store(self.count_in > 0, Relaxed);
        if frames > 0 {
            let load = began.elapsed().as_secs_f64() * self.rate / frames as f64;
            let old = self.shared.load.load(Relaxed) as f64;
            self.shared.load.store((old * 0.95 + load * 50.0) as u32, Relaxed);
        }
    }

    fn block(&mut self, ins: &[Vec<f32>], at: usize, n: usize) {
        let rolling = self.playing && self.count_in == 0;
        if let Some(link) = &mut self.link {
            link.pull(n);
        }
        let ins = Inputs { device: ins, link: self.link.as_deref(), at, n };
        if rolling && let Some(take) = &mut self.take {
            capture(take, &ins, self.pos);
        }
        let (mix_l, mix_r) = (&mut self.mix_l[..n], &mut self.mix_r[..n]);
        mix_l.fill(0.0);
        mix_r.fill(0.0);
        let Some(graph) = &mut self.graph else { return };
        let ctx = FxContext {
            playing: rolling,
            recording: rolling && self.take.is_some(),
            pos: self.pos,
            rate: self.rate,
            beat: graph.tempo.beat(self.pos as f64 / self.rate),
            bpm: graph.tempo.bpm(self.pos as f64 / self.rate),
            beats_per_bar: graph.beats_per_bar,
        };
        let latency = graph.track_latency();
        let bus_latency = graph.bus_latency();
        let total_latency = graph.latency();
        let end = self.pos + if rolling { n as i64 } else { 0 };
        for bus in &mut graph.buses {
            bus.buf.iter_mut().for_each(|b| b[..n].fill(0.0));
        }
        for track in &graph.tracks {
            let (l, r) = (&mut self.l[..n], &mut self.r[..n]);
            l.fill(0.0);
            r.fill(0.0);
            if rolling {
                for clip in &track.clips {
                    mix_clip(clip, self.pos, l, r);
                }
                if let Some(take) = self.take.as_ref().filter(|_| track.armed) {
                    let at = |t: i64| t.saturating_sub(self.pos).clamp(0, n as i64) as usize;
                    let replaced = at(take.region.0)..at(take.region.1);
                    l[replaced.clone()].fill(0.0);
                    r[replaced].fill(0.0);
                }
            }
            if track.monitor {
                let (a, b) = ins.get(track.input);
                for (bus, ch) in [(&mut *l, a), (&mut *r, b)] {
                    if let Some(ch) = ch {
                        bus.iter_mut().zip(ch).for_each(|(o, i)| *o += i);
                    }
                }
            }
            let from = f32::from_bits(track.state.trim.swap(track.trim.to_bits(), Relaxed));
            if from != 1.0 || track.trim != 1.0 {
                let step = (track.trim - from) / n as f32;
                for (i, (l, r)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
                    let g = from + step * (i + 1) as f32;
                    *l *= g;
                    *r *= g;
                }
            }
            for insert in &track.fx {
                insert.run(l, r, &graph.keys, &ctx);
            }
            if let Some(key) = track.key.and_then(|k| graph.keys.get_mut(k)) {
                // A muted track does not steer anything either.
                let on = if track.gain > 0.0 || track.moves.volume.is_some() { 1.0 } else { 0.0 };
                for (to, from) in key.iter_mut().zip([&*l, &*r]) {
                    to.iter_mut().zip(from).for_each(|(to, from)| *to = from * on);
                }
            }
            let Ok(mut rt) = track.state.rt.try_lock() else { continue };
            rt.delay(l, r, latency.saturating_sub(fx_latency(&track.fx)));
            rt.ramp(l, r, track.moves.gains(track.gain, track.pan, end - latency as i64));
            track.state.peak.put(0, l);
            track.state.peak.put(1, r);
            for ((to, gain), now) in track.sends.iter().zip(&mut rt.sends) {
                let Some(bus) = graph.buses.get_mut(*to) else { continue };
                let step = (gain - *now) / n as f32;
                for (o, i) in bus.buf.iter_mut().zip([&*l, &*r]) {
                    let mut g = *now;
                    for (o, i) in o.iter_mut().zip(i) {
                        g += step;
                        *o += i * g;
                    }
                }
                *now = *gain;
            }
            match track.out {
                Out::Master => add(mix_l, mix_r, l, r),
                Out::Bus(b) => {
                    if let Some(bus) = graph.buses.get_mut(b) {
                        let [bl, br] = &mut bus.buf;
                        add(&mut bl[..n], &mut br[..n], l, r);
                    }
                }
                Out::Nowhere => {}
            }
        }
        if let Ok(mut rt) = graph.dry.rt.try_lock() {
            rt.delay(mix_l, mix_r, bus_latency);
        }
        for bus in &mut graph.buses {
            let [l, r] = &mut bus.buf;
            let (l, r) = (&mut l[..n], &mut r[..n]);
            for insert in &bus.fx {
                insert.run(l, r, &graph.keys, &ctx);
            }
            let Ok(mut rt) = bus.state.rt.try_lock() else { continue };
            rt.delay(l, r, bus_latency.saturating_sub(fx_latency(&bus.fx)));
            rt.ramp(l, r, bus.moves.gains(bus.gain, bus.pan, end - (latency + bus_latency) as i64));
            bus.state.peak.put(0, l);
            bus.state.peak.put(1, r);
            add(mix_l, mix_r, l, r);
        }
        for insert in &graph.master_fx {
            insert.run(mix_l, mix_r, &graph.keys, &ctx);
        }
        if let Ok(mut rt) = graph.master.rt.try_lock() {
            rt.ramp(mix_l, mix_r, [graph.master_gain; 2]);
        }
        graph.master.peak.put(0, mix_l);
        graph.master.peak.put(1, mix_r);
        if let Some(tap) = &graph.loudness {
            tap.feed(mix_l, mix_r, self.rate);
        }

        // The click joins after the master so it is never part of the mix. It
        // is held back by the plugin latency to stay on the beat of the tracks.
        let click = if self.count_in > 0 {
            Some(-self.count_in)
        } else {
            (self.playing && graph.metronome).then(|| self.pos - total_latency as i64)
        };
        if let Some(from) = click {
            // The count-in runs at the tempo of the place where it leads to.
            let steady = (self.count_in > 0).then(|| TempoMap::new(ctx.bpm, &[]));
            for i in 0..n {
                let s = click_sample((from + i as i64) as f64 / self.rate, steady.as_ref().unwrap_or(&graph.tempo), graph.beats_per_bar);
                mix_l[i] += s;
                mix_r[i] += s;
            }
        }
        // A broken plugin must not send NaN or a dangerous level to the speakers.
        for s in mix_l.iter_mut().chain(mix_r) {
            *s = if s.is_finite() { s.clamp(-4.0, 4.0) } else { 0.0 };
        }
    }
}

fn add(ol: &mut [f32], or: &mut [f32], l: &[f32], r: &[f32]) {
    ol.iter_mut().zip(l).for_each(|(o, i)| *o += i);
    or.iter_mut().zip(r).for_each(|(o, i)| *o += i);
}

/// Constant-power panning that leaves the centre at full level.
fn pan_gains(gain: f32, pan: f32) -> [f32; 2] {
    let angle = (pan.clamp(-1.0, 1.0) + 1.0) * FRAC_PI_4;
    [gain * SQRT_2 * angle.cos(), gain * SQRT_2 * angle.sin()]
}

impl StripRt {
    fn delay(&mut self, l: &mut [f32], r: &mut [f32], by: usize) {
        for (l, r) in l.iter_mut().zip(r) {
            self.delay[self.write] = [*l, *r];
            [*l, *r] = self.delay[(self.write + MAX_DELAY - by) % MAX_DELAY];
            self.write = (self.write + 1) % MAX_DELAY;
        }
    }

    /// Applies gain, gliding from the previous value to avoid clicks.
    fn ramp(&mut self, l: &mut [f32], r: &mut [f32], to: [f32; 2]) {
        for (buf, (gain, to)) in [l, r].into_iter().zip(self.gain.iter_mut().zip(to)) {
            let step = (to - *gain) / buf.len() as f32;
            for s in buf {
                *gain += step;
                *s *= *gain;
            }
            *gain = to;
        }
    }
}

#[derive(Clone, Copy)]
struct Inputs<'a> {
    device: &'a [Vec<f32>],
    link: Option<&'a Link>,
    at: usize,
    n: usize,
}

impl<'a> Inputs<'a> {
    /// Left and right samples of this block.
    fn get(&self, input: Input) -> (Option<&'a [f32]>, Option<&'a [f32]>) {
        let device = |c: usize| self.device.get(c).map(|b| &b[self.at..self.at + self.n]);
        match input {
            Input::None => (None, None),
            Input::Mono(c) => (device(c), device(c)),
            Input::Stereo(c) => (device(c), device(c + 1)),
            Input::App => (self.link.map(|l| &l.buf[0][..self.n]), self.link.map(|l| &l.buf[1][..self.n])),
        }
    }
}

fn capture(take: &mut RecTake, ins: &Inputs, pos: i64) {
    let _ = take.start.compare_exchange(i64::MIN, pos, Relaxed, Relaxed);
    for track in &mut take.tracks {
        let (l, r) = ins.get(track.input);
        let stereo = track.input.is_stereo();
        if track.out.slots() < ins.n * (1 + stereo as usize) {
            take.overflow.store(true, Relaxed);
            continue;
        }
        for i in 0..ins.n {
            let _ = track.out.push(l.map_or(0.0, |c| c[i]));
            if stereo {
                let _ = track.out.push(r.map_or(0.0, |c| c[i]));
            }
        }
    }
}

/// What clips sound like together from `start` on, in mono if all of them are.
pub fn merged(clips: &[GClip], start: i64, len: usize) -> Vec<Vec<f32>> {
    let (mut l, mut r) = (vec![0.0; len], vec![0.0; len]);
    clips.iter().for_each(|c| mix_clip(c, start, &mut l, &mut r));
    if clips.iter().all(|c| c.source.channels.len() == 1) { vec![l] } else { vec![l, r] }
}

fn mix_clip(clip: &GClip, pos: i64, l: &mut [f32], r: &mut [f32]) {
    let ch = &clip.source.channels;
    let src_len = ch[0].len() as i64;
    // Clamp to the block, the clip, and the audio that really exists.
    let from = pos.max(clip.start).max(-clip.shift);
    let to = (pos + l.len() as i64).min(clip.start + clip.len).min(src_len - clip.shift);
    if from >= to {
        return;
    }
    let out = (from - pos) as usize..(to - pos) as usize;
    let src = (from + clip.shift) as usize..(to + clip.shift) as usize;
    let gain = |i: usize| {
        let t = from + i as i64 - clip.start;
        let mut g = clip.gain;
        if t < clip.fade_in {
            g *= t as f32 / clip.fade_in as f32;
        }
        let left = clip.len - t;
        if left < clip.fade_out {
            g *= left as f32 / clip.fade_out as f32;
        }
        g
    };
    for (bus, src_ch) in [(l, &ch[0]), (r, ch.get(1).unwrap_or(&ch[0]))] {
        for (i, (o, s)) in bus[out.clone()].iter_mut().zip(&src_ch[src.clone()]).enumerate() {
            *o += s * gain(i);
        }
    }
}

fn click_sample(t: f64, tempo: &TempoMap, beats_per_bar: u32) -> f32 {
    let beat = (tempo.beat(t) + 1e-7).floor();
    let phase = (t - tempo.time(beat)).max(0.0) as f32;
    if phase > 0.04 {
        return 0.0;
    }
    let down = (beat as i64).rem_euclid(beats_per_bar.max(1) as i64) == 0;
    let freq = if down { 1600.0 } else { 1000.0 };
    (TAU * freq * phase).sin() * (-phase * 120.0).exp() * 0.4
}

/// Denormal numbers make decaying effect tails extremely slow to compute.
fn flush_denormals() {
    #[cfg(target_arch = "x86_64")]
    #[allow(deprecated)]
    unsafe {
        use std::arch::x86_64::{_mm_getcsr, _mm_setcsr};
        _mm_setcsr(_mm_getcsr() | 0x8040);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn source(ch: Vec<Vec<f32>>) -> Arc<AudioSource> {
        Arc::new(AudioSource::new(ch, 48000))
    }

    pub fn track(source: Arc<AudioSource>, start: i64) -> GTrack {
        let len = source.channels[0].len() as i64;
        GTrack { clips: vec![GClip { source, start, len, shift: -start, fade_in: 0, fade_out: 0, gain: 1.0 }], ..GTrack::new(Input::None, StripState::new()) }
    }

    pub fn graph(tracks: Vec<GTrack>) -> Graph {
        Graph::of(tracks)
    }

    fn engine(g: Graph) -> (Processor, EngineHandle) {
        let (mut p, h) = Processor::new(48000.0, Arc::default());
        h.cmd.send(Cmd::Graph(Box::new(g))).unwrap();
        // One stopped block lets the fader ramps settle.
        run(&mut p, &[], 256);
        (p, h)
    }

    fn run(p: &mut Processor, ins: &[Vec<f32>], n: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        p.process(ins, n, &mut l, &mut r);
        (l, r)
    }

    fn ramp(n: usize) -> Vec<f32> {
        (0..n).map(|i| (i + 1) as f32 / 10000.0).collect()
    }

    fn close(a: &[f32], b: &[f32]) {
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(b).enumerate() {
            assert!((x - y).abs() < 1e-5, "sample {i}: {x} != {y}");
        }
    }

    #[test]
    fn plays_clip_at_exact_position_across_blocks() {
        let (mut p, h) = engine(graph(vec![track(source(vec![ramp(3000)]), 1500)]));
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, r) = run(&mut p, &[], 5000);
        close(&l[..1500], &[0.0; 1500]);
        close(&l[1500..4500], &ramp(3000));
        close(&l[4500..], &[0.0; 500]);
        close(&l, &r);
    }

    #[test]
    fn loops_sample_accurately() {
        let mut g = graph(vec![track(source(vec![ramp(3000)]), 0)]);
        g.loop_range = Some((100, 300));
        let (mut p, h) = engine(g);
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, _) = run(&mut p, &[], 700);
        let s = ramp(3000);
        close(&l, &[&s[..300], &s[100..300], &s[100..300]].concat());
    }

    #[test]
    fn track_gain_acts_before_the_effects_and_glides() {
        struct Clamp;
        impl Fx for Clamp {
            fn latency(&self) -> usize {
                0
            }
            fn process(&self, l: &mut [f32], r: &mut [f32], _: &FxContext) {
                l.iter_mut().chain(r).for_each(|s| *s = s.min(0.2));
            }
        }
        let mut t = track(source(vec![vec![0.1; 20000]]), 0);
        t.trim = 4.0;
        t.fx.push(Insert::new(Arc::new(Clamp)));
        let (mut p, h) = engine(graph(vec![t]));
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, _) = run(&mut p, &[], 20000);
        assert!((l[19000] - 0.2).abs() < 1e-3, "{}", l[19000]);
        assert!(l.windows(2).all(|w| (w[1] - w[0]).abs() < 0.02));
    }

    #[test]
    fn hard_pan_silences_the_other_side() {
        let mut t = track(source(vec![vec![0.5; 100]]), 0);
        t.pan = -1.0;
        let (mut p, h) = engine(graph(vec![t]));
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, r) = run(&mut p, &[], 100);
        assert!(l[50] > 0.5 && r[50].abs() < 1e-6);
    }

    struct Latent(usize, Mutex<Vec<f32>>);
    impl Fx for Latent {
        fn process(&self, l: &mut [f32], r: &mut [f32], _: &FxContext) {
            let mut q = self.1.lock().unwrap();
            for (l, r) in l.iter_mut().zip(r) {
                q.push(*l);
                *l = q.remove(0);
                *r = *l;
            }
        }
        fn latency(&self) -> usize {
            self.0
        }
    }

    #[test]
    fn plugin_latency_is_compensated_between_tracks() {
        let mut spike = vec![0.0; 2000];
        spike[10] = 1.0;
        let mut a = track(source(vec![spike.clone()]), 0);
        a.fx.push(Insert::new(Arc::new(Latent(333, Mutex::new(vec![0.0; 333])))));
        let b = track(source(vec![spike]), 0);
        let g = graph(vec![a, b]);
        assert_eq!(g.latency(), 333);
        let (mut p, h) = engine(g);
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, _) = run(&mut p, &[], 2000);
        assert!((l[343] - 2.0).abs() < 1e-5);
        assert!(l.iter().enumerate().all(|(i, s)| i == 343 || s.abs() < 1e-6));
    }

    #[test]
    fn buses_mix_sends_and_stay_in_time() {
        let mut spike = vec![0.0; 3000];
        spike[10] = 1.0;
        let mut a = track(source(vec![spike.clone()]), 0);
        a.sends = vec![(0, 0.5)];
        let mut b = track(source(vec![spike.clone()]), 0);
        b.out = Out::Bus(1);
        let mut c = track(source(vec![spike]), 0);
        c.out = Out::Nowhere;
        let mut g = graph(vec![a, b, c]);
        let slow: Arc<dyn Fx> = Arc::new(Latent(200, Mutex::new(vec![0.0; 200])));
        g.buses = vec![GBus::new(1.0, 0.0, vec![Insert::new(slow)], StripState::new()), GBus::new(1.0, 0.0, vec![], StripState::new())];
        assert_eq!(g.latency(), 200);
        let (mut p, h) = engine(g);
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, _) = run(&mut p, &[], 2000);
        // Direct, through the plain bus, and half through the slow one.
        assert!((l[210] - 2.5).abs() < 1e-5, "{}", l[210]);
        assert!(l.iter().enumerate().all(|(i, s)| i == 210 || s.abs() < 1e-6));
    }

    #[test]
    fn records_exact_input_after_count_in_and_ends_take() {
        let (mut p, h) = engine(graph(vec![]));
        let (out, mut rx) = rtrb::RingBuffer::new(10_000);
        let start = Arc::new(AtomicI64::new(i64::MIN));
        h.cmd.send(Cmd::Seek(777)).unwrap();
        h.cmd
            .send(Cmd::Record(Box::new(RecTake {
                tracks: vec![RecTrack { input: Input::Stereo(1), out }],
                start: start.clone(),
                overflow: Arc::default(),
                region: (0, i64::MAX),
                looped: None,
            })))
            .unwrap();
        h.cmd.send(Cmd::Play { count_in: 500 }).unwrap();
        let ins = vec![vec![9.0; 1200], ramp(1200), vec![0.25; 1200]];
        run(&mut p, &ins, 1200);
        h.cmd.send(Cmd::StopRecord).unwrap();
        run(&mut p, &ins, 64);
        assert_eq!(start.load(Relaxed), 777);
        let mut got = vec![0.0; 1400];
        rx.pop_entire_slice(&mut got).unwrap();
        let left: Vec<f32> = got.iter().step_by(2).copied().collect();
        close(&left, &ramp(1200)[500..]);
        assert!(got.iter().skip(1).step_by(2).all(|s| *s == 0.25));
        assert!(!rx.is_abandoned());
        drop(h.garbage.try_iter().collect::<Vec<_>>());
        assert!(rx.is_abandoned() && rx.is_empty());
    }

    #[test]
    fn linked_app_is_heard_and_recovers_from_gaps() {
        let (mut tx, rx) = rtrb::RingBuffer::new(100_000);
        let mut t = track(source(vec![vec![0.0]]), 0);
        t.input = Input::App;
        t.monitor = true;
        let (mut p, h) = engine(graph(vec![t]));
        h.cmd.send(Cmd::Link(Some(Box::new(Link::new(rx, 48000))))).unwrap();
        assert!(run(&mut p, &[], 256).0.iter().all(|s| *s == 0.0));
        for _ in 0..4000 {
            tx.push(0.25).unwrap();
            tx.push(-0.5).unwrap();
        }
        let (l, r) = run(&mut p, &[], 1024);
        assert!((l[0] - 0.25).abs() < 1e-4 && (r[1023] + 0.5).abs() < 1e-4);
        run(&mut p, &[], 4096);
        assert!(run(&mut p, &[], 256).0.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn nan_from_plugin_is_silenced() {
        struct Bad;
        impl Fx for Bad {
            fn process(&self, l: &mut [f32], _: &mut [f32], _: &FxContext) {
                l.fill(f32::NAN);
            }
            fn latency(&self) -> usize {
                0
            }
        }
        let mut g = graph(vec![]);
        g.master_fx.push(Insert::new(Arc::new(Bad)));
        let (mut p, _h) = engine(g);
        let (l, _) = run(&mut p, &[], 100);
        assert!(l.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn recording_replaces_only_its_part_and_goes_round() {
        let mut t = track(source(vec![vec![0.5; 5000]]), 0);
        t.armed = true;
        let (mut p, h) = engine(graph(vec![t]));
        let (out, mut input) = rtrb::RingBuffer::new(20000);
        let take = RecTake {
            tracks: vec![RecTrack { input: Input::Mono(0), out }],
            start: Arc::new(AtomicI64::new(i64::MIN)),
            overflow: Arc::default(),
            region: (1000, 2000),
            looped: Some((1000, 2500)),
        };
        h.cmd.send(Cmd::Record(Box::new(take))).unwrap();
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let (l, _) = run(&mut p, &[ramp(6000)], 6000);
        for (i, s) in l.iter().enumerate() {
            let at = if i < 2500 { i } else { 1000 + (i - 2500) % 1500 };
            assert_eq!(*s == 0.0, (1000..2000).contains(&at), "sample {i}");
        }
        // The file has everything, one round after the other.
        assert_eq!(input.slots(), 6000);
        assert_eq!(input.pop(), Ok(1.0 / 10000.0));
    }

    #[test]
    fn automation_moves_faders_and_settings() {
        struct Scale(AtomicU32);
        impl Fx for Scale {
            fn latency(&self) -> usize {
                0
            }
            fn set_param(&self, id: u32, place: f32) {
                assert_eq!(id, 3);
                self.0.store(place.to_bits(), Relaxed);
            }
            fn process(&self, l: &mut [f32], r: &mut [f32], _: &FxContext) {
                let g = f32::from_bits(self.0.load(Relaxed));
                l.iter_mut().chain(r).for_each(|s| *s *= g);
            }
        }
        let mut t = track(source(vec![vec![0.5; 40_000]]), 0);
        // From -60 dB, which is silent, to +6 dB.
        t.moves.volume = Some(Curve(vec![(10_000, 0.0), (20_000, 1.0)]));
        let mut fx = Insert::new(Arc::new(Scale(AtomicU32::new(0))));
        fx.lanes.push((3, Curve(vec![(30_000, 1.0), (30_001, 0.5)])));
        t.fx.push(fx);
        let (mut p, h) = engine(graph(vec![t]));
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let mut out = vec![];
        for _ in 0..400 {
            out.extend(run(&mut p, &[], 100).0);
        }
        assert_eq!(out[9_000], 0.0);
        assert!((out[15_000] - 0.5 * 10f32.powf(-27.0 / 20.0)).abs() < 1e-3, "{}", out[15_000]);
        assert!((out[25_000] - 0.5 * 10f32.powf(0.3)).abs() < 1e-3);
        assert!((out[31_000] - out[25_000] / 2.0).abs() < 1e-3);
    }

    #[test]
    fn one_track_steers_another() {
        struct Copy;
        impl Fx for Copy {
            fn latency(&self) -> usize {
                0
            }
            fn process(&self, _: &mut [f32], _: &mut [f32], _: &FxContext) {}
            fn process_keyed(&self, l: &mut [f32], _: &mut [f32], key: Option<[&[f32]; 2]>, _: &FxContext) {
                l.copy_from_slice(key.unwrap()[0]);
            }
        }
        let mut voice = track(source(vec![ramp(2000)]), 0);
        (voice.key, voice.out) = (Some(0), Out::Nowhere);
        let mut music = track(source(vec![vec![0.1; 2000]]), 0);
        music.fx.push(Insert { key: Some(0), ..Insert::new(Arc::new(Copy)) });
        let mut g = graph(vec![voice, music]);
        g.keys.push(key_buffer());
        let (mut p, h) = engine(g);
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        close(&run(&mut p, &[], 2000).0, &ramp(2000));
    }

    #[test]
    fn the_click_follows_the_tempo() {
        let change = crate::tempo::TempoChange { id: 0, beat: 4.0, bpm: 240.0 };
        let mut g = graph(vec![]);
        (g.metronome, g.tempo) = (true, TempoMap::new(120.0, &[change]));
        let (mut p, h) = engine(g);
        h.cmd.send(Cmd::Play { count_in: 0 }).unwrap();
        let mut out = vec![];
        for _ in 0..300 {
            out.extend(run(&mut p, &[], 480).0);
        }
        // The first sample of each click is a zero crossing.
        let starts: Vec<usize> = (1..out.len()).filter(|i| out[*i] != 0.0 && out[i.saturating_sub(100)..*i].iter().all(|s| *s == 0.0)).map(|i| i - 1).collect();
        let want = [0, 24_000, 48_000, 72_000, 96_000, 108_000, 120_000, 132_000];
        assert_eq!(starts.len(), want.len(), "{starts:?}");
        assert!(starts.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "{starts:?}");
    }
}
