//! Everything the app does apart from drawing: owns the open project and keeps
//! the engine, plugins, media and disk in step with it.

use crate::applink::AppLink;
use crate::audio::{AudioConfig, AudioIo};
use crate::engine::*;
use crate::fx::{self, Builtin};
use crate::i18n::{tr, trf};
use crate::media::{self, AudioSource, VideoInfo, VideoPlayer};
use crate::model::*;
use crate::plugin_window::PluginWindow;
use crate::vst3_host::{self, PluginInfo, Vst3};
use anyhow::{Context, Result};
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const AUDIO_TYPES: [&str; 8] = ["wav", "mp3", "flac", "m4a", "aac", "wma", "ogg", "opus"];
pub const VIDEO_TYPES: [&str; 8] = ["mp4", "mov", "mkv", "avi", "wmv", "webm", "m4v", "3gp"];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub audio: AudioConfig,
    pub theme: String,
    /// The theme to return to when changing between light and dark.
    pub other_theme: String,
    pub font: String,
    /// Smaller rows and margins, for small screens and large projects.
    pub compact: bool,
    pub wallpaper: crate::ui::Wallpaper,
    /// The panel on the left shows the effects of the track.
    pub effects_tab: bool,
    pub language: String,
    /// Program whose sound feeds the "App audio" input, such as "chrome.exe".
    pub linked_app: String,
    /// Project files, the latest first.
    pub recent: Vec<PathBuf>,
    /// Parts of the inspector that are folded away.
    pub folded: Vec<String>,
    /// Class ids of plugins whose windows stay at 100%.
    pub original_size: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { audio: AudioConfig::default(), theme: "Tape".into(), other_theme: String::new(), font: "Segoe UI".into(), compact: false, wallpaper: Default::default(), effects_tab: false, language: "en".into(), linked_app: String::new(), recent: vec![], folded: vec![], original_size: vec![] }
    }
}

pub fn config_dir() -> PathBuf {
    // Tests must not touch the settings of the person running them.
    if cfg!(test) {
        return std::env::temp_dir().join(format!("taperoom-test-{}", std::process::id()));
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("TapeRoom")
}

fn read_json<T: Default + for<'a> Deserialize<'a>>(name: &str) -> T {
    std::fs::read(config_dir().join(name)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

fn write_json(name: &str, value: &impl Serialize) {
    let _ = std::fs::create_dir_all(config_dir());
    if let Err(e) = std::fs::write(config_dir().join(name), serde_json::to_vec_pretty(value).unwrap_or_default()) {
        eprintln!("cannot save {name}: {e}");
    }
}

pub enum Source {
    Loading,
    Ready(Arc<AudioSource>),
    Failed,
}

pub struct Plugin {
    pub live: Result<Arc<Vst3>, String>,
    window: Option<PluginWindow>,
}

enum Job {
    Audio(PathBuf, u32),
    Video(PathBuf),
}

enum Done {
    Audio(PathBuf, u32, Result<AudioSource>),
    Video(PathBuf, Result<VideoInfo>),
    Scan(Vec<PluginInfo>, Vec<(PathBuf, String)>),
    Take { track: u64, path: PathBuf, result: Result<u64>, take: TakeInfo },
}

/// Takes with a lower peak than this get a hint.
const QUIET_DB: f32 = -18.0;

#[derive(Clone)]
struct TakeInfo {
    start: Arc<AtomicI64>,
    overflow: Arc<AtomicBool>,
    rate: u32,
    latency: usize,
    /// The loudest sample, known at the end.
    peak: f32,
}

type LivePeaks = Arc<Mutex<Vec<[f32; 2]>>>;

pub struct Recording {
    info: TakeInfo,
    /// (track id, waveform so far)
    pub tracks: Vec<(u64, LivePeaks)>,
}

impl Recording {
    /// Timeline position in seconds, once recording has really begun.
    pub fn start(&self) -> Option<f64> {
        let s = self.info.start.load(Relaxed);
        (s != i64::MIN).then(|| s as f64 / self.info.rate as f64)
    }
    pub fn seconds_per_peak(&self) -> f64 {
        media::PEAK_SIZES[0] as f64 / self.info.rate as f64
    }
    /// How much of the beginning is latency and will be cut.
    pub fn latency(&self) -> f64 {
        self.info.latency as f64 / self.info.rate as f64
    }
}

pub struct Export {
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<f32>>,
    path: PathBuf,
}

impl Export {
    pub fn progress(&self) -> f32 {
        f64::from_bits(self.progress.load(Relaxed)) as f32
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Depth {
    Int16,
    Int24,
    Float32,
}

/// What a plugin chain belongs to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Chain {
    Track(u64),
    Master,
}

pub struct Session {
    pub project: Project,
    /// The project as last recorded in the undo history.
    committed: Project,
    saved: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    pub path: Option<PathBuf>,

    pub config: Config,
    saved_config: Config,
    pub audio: Option<AudioIo>,
    pub audio_error: Option<String>,
    pub shared: Arc<Shared>,
    window: *mut c_void,
    retry_audio: Option<Instant>,

    pub sources: HashMap<PathBuf, Source>,
    jobs: Sender<Job>,
    done_tx: Sender<Done>,
    done: Receiver<Done>,
    /// Files waiting to become clips once their length is known.
    imports: Vec<(PathBuf, f64)>,

    pub plugins: HashMap<u64, Plugin>,
    pub builtins: HashMap<u64, Arc<Builtin>>,
    pub catalog: Vec<PluginInfo>,
    pub scan_failures: Vec<(PathBuf, String)>,
    pub scanning: bool,

    strips: HashMap<u64, Arc<StripState>>,
    pub master: Arc<StripState>,
    dry: Arc<StripState>,
    sent: Option<Project>,
    graph_latency: usize,
    pub recording: Option<Recording>,
    pub video: Option<VideoPlayer>,
    pub link: Option<AppLink>,
    pub export: Option<Export>,
    pub messages: Vec<String>,
    pub repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Session {
    pub fn new(window: *mut c_void, repaint: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (jobs, job_rx) = unbounded::<Job>();
        let (done_tx, done) = unbounded();
        // Decode on every core but one, which stays free for audio.
        let workers = std::thread::available_parallelism().map_or(1, |n| (n.get() - 1).max(1));
        for _ in 0..workers {
            let (rx, tx, wake) = (job_rx.clone(), done_tx.clone(), repaint.clone());
            std::thread::spawn(move || {
                for job in rx {
                    let done = match job {
                        Job::Audio(path, rate) => {
                            let r = media::load_audio(&path, rate);
                            Done::Audio(path, rate, r)
                        }
                        Job::Video(path) => {
                            let r = media::probe_video(&path);
                            Done::Video(path, r)
                        }
                    };
                    let _ = tx.send(done);
                    wake();
                }
            });
        }
        let config: Config = read_json("config.json");
        let project = Project::default();
        Session {
            committed: project.clone(),
            saved: project.clone(),
            project,
            undo: vec![],
            redo: vec![],
            path: None,
            saved_config: config.clone(),
            config,
            audio: None,
            audio_error: None,
            shared: Arc::default(),
            window,
            retry_audio: None,
            sources: HashMap::new(),
            jobs,
            done_tx,
            done,
            imports: vec![],
            plugins: HashMap::new(),
            builtins: HashMap::new(),
            dry: StripState::new(),
            catalog: read_json("plugins.json"),
            scan_failures: vec![],
            scanning: false,
            strips: HashMap::new(),
            master: StripState::new(),
            sent: None,
            graph_latency: 0,
            recording: None,
            video: None,
            link: None,
            export: None,
            messages: vec![],
            repaint,
        }
    }

    pub fn rate(&self) -> u32 {
        self.audio.as_ref().map_or(48000, |a| a.rate)
    }

    fn send(&self, cmd: Cmd) {
        if let Some(a) = &self.audio {
            let _ = a.engine.cmd.try_send(cmd);
        }
    }

    // ---- Audio device ----

    pub fn open_audio(&mut self) {
        let old_rate = self.rate();
        // The old device must be closed first: ASIO allows only one.
        self.audio = None;
        self.shared.playing.store(false, Relaxed);
        self.sent = None;
        self.link = None;
        self.retry_audio = None;
        match AudioIo::open(&self.config.audio, self.window, self.shared.clone()) {
            Ok(io) => {
                self.audio_error = None;
                self.messages.extend(io.warning.clone());
                self.audio = Some(io);
            }
            Err(e) => self.audio_error = Some(format!("{e:#}")),
        }
        if self.rate() != old_rate {
            let position = self.shared.pos.load(Relaxed) as f64 / old_rate as f64;
            self.sources.clear();
            let rate = self.rate() as f64;
            for p in self.plugins.values() {
                if let Ok(v) = &p.live
                    && let Err(e) = v.activate(rate, false)
                {
                    self.messages.push(format!("{e:#}"));
                }
            }
            self.seek(position);
        }
    }

    // ---- App audio ----

    /// Starts, stops or restarts the capture so it matches the settings.
    fn update_link(&mut self) {
        let Some(audio) = &self.audio else { return };
        let wanted = &self.config.linked_app;
        let current = self.link.as_ref().map_or("", |l| &l.exe);
        if wanted != current && self.recording.is_none() {
            let (link, input) = match wanted.as_str() {
                "" => (None, None),
                exe => {
                    let (link, input) = AppLink::new(exe, audio.rate);
                    (Some(link), Some(input))
                }
            };
            if audio.engine.cmd.try_send(Cmd::Link(input)).is_ok() {
                self.link = link;
            }
        }
    }

    /// Links a program and makes sure a track is there to hear it.
    pub fn link_app(&mut self, exe: &str) {
        self.config.linked_app = exe.into();
        if exe.is_empty() {
            return;
        }
        let name = crate::applink::App::label(exe);
        if let Some(t) = self.project.tracks.iter_mut().find(|t| t.input == Input::App) {
            t.monitor = true;
            t.name = name;
        } else {
            let t = self.project.add_track();
            (t.name, t.input, t.monitor) = (name, Input::App, true);
        }
    }

    // ---- Transport ----

    pub fn playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    /// What is being heard now. The engine runs ahead of the speakers.
    pub fn position(&self) -> f64 {
        let mut p = self.shared.pos.load(Relaxed);
        if self.playing() && !self.shared.counting_in.load(Relaxed) {
            let device = self.audio.as_ref().map_or(0, |a| a.latency()[1]);
            p = (p - (device + self.graph_latency) as i64).max(0);
        }
        p as f64 / self.rate() as f64
    }

    pub fn seek(&mut self, t: f64) {
        if self.recording.is_none() {
            let p = (t.max(0.0) * self.rate() as f64).round() as i64;
            self.shared.pos.store(p, Relaxed);
            self.send(Cmd::Seek(p));
        }
    }

    pub fn play(&mut self) {
        if self.audio.is_none() {
            self.messages.push(tr("No audio device is open. Choose one in Settings.").into());
        } else {
            self.send(Cmd::Play { count_in: 0 });
        }
    }

    pub fn stop(&mut self) {
        let at = self.position();
        let was_recording = self.recording.take().is_some();
        self.send(Cmd::StopRecord);
        self.send(Cmd::Stop);
        if !was_recording {
            // Stay where the listener heard it stop.
            self.seek(at);
        }
    }

    pub fn toggle_play(&mut self) {
        if self.playing() { self.stop() } else { self.play() }
    }

    // ---- Recording ----

    fn recordings_dir(&self) -> PathBuf {
        if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
            return dir.join("Audio");
        }
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        home.join("Music").join("TapeRoom").join("Recordings")
    }

    pub fn toggle_record(&mut self) {
        if self.recording.is_some() {
            self.recording = None;
            self.send(Cmd::StopRecord);
            return;
        }
        if let Err(e) = self.start_recording() {
            self.messages.push(format!("{e:#}"));
        }
    }

    fn start_recording(&mut self) -> Result<()> {
        let audio = self.audio.as_ref().context(tr("No audio device is open. Choose one in Settings."))?;
        let inputs = audio.input_names.len();
        let armed: Vec<&Track> = self.project.tracks.iter().filter(|t| t.armed && t.kind == Kind::Audio).collect();
        anyhow::ensure!(!armed.is_empty(), "{}", tr("Arm a track first: press the R button on it."));
        for t in &armed {
            let last = match t.input {
                Input::None => usize::MAX,
                Input::Mono(c) => c,
                Input::Stereo(c) => c + 1,
                Input::App if self.link.is_some() => continue,
                Input::App => usize::MAX,
            };
            anyhow::ensure!(last < inputs, "{}", trf("Choose an input for track \"{}\" first.", &[&t.name]));
        }
        let dir = self.recordings_dir();
        std::fs::create_dir_all(&dir).with_context(|| trf("Cannot write {}", &[&dir.display()]))?;
        let rate = audio.rate;
        let info = TakeInfo {
            start: Arc::new(AtomicI64::new(i64::MIN)),
            overflow: Arc::default(),
            rate,
            latency: audio.latency().iter().sum::<usize>() + self.graph_latency,
            peak: 0.0,
        };
        let stamp = timestamp();
        let (mut sinks, mut writers, mut shown) = (vec![], vec![], vec![]);
        for t in armed {
            let path = free_path(&dir, &format!("{} {stamp}", file_safe(&t.name)));
            let channels = if t.input.is_stereo() { 2 } else { 1 };
            let spec = hound::WavSpec {
                channels,
                sample_rate: rate,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let file = hound::WavWriter::create(&path, spec).with_context(|| trf("Cannot write {}", &[&path.display()]))?;
            // Ten seconds of slack covers a very slow disk.
            let (out, input) = rtrb::RingBuffer::new(rate as usize * channels as usize * 10);
            let peaks = LivePeaks::default();
            sinks.push(RecTrack { input: t.input, out });
            shown.push((t.id, peaks.clone()));
            let mut take = info.clone();
            if t.input == Input::App {
                // The performer hears this sound and answers it, so it is the
                // reference that the microphones are moved back to.
                take.latency = 0;
            }
            writers.push(TrackWriter { track: t.id, take, path, file: Some(file), input, channels: channels as usize, peaks, pending: vec![], frames: 0, error: None });
        }
        let (tx, wake) = (self.done_tx.clone(), self.repaint.clone());
        std::thread::spawn(move || write_take(writers, tx, wake));
        self.send(Cmd::Record(Box::new(RecTake {
            tracks: sinks,
            start: info.start.clone(),
            overflow: info.overflow.clone(),
        })));
        if !self.playing() {
            let bar = 60.0 / self.project.bpm * self.project.beats_per_bar as f64;
            let count_in = if self.project.count_in { (bar * rate as f64) as i64 } else { 0 };
            self.send(Cmd::Play { count_in });
        }
        self.recording = Some(Recording { info, tracks: shown });
        Ok(())
    }

    fn finish_take(&mut self, track: u64, path: PathBuf, result: Result<u64>, take: TakeInfo) {
        let frames = match result {
            Ok(f) => f as i64 - take.latency as i64,
            Err(e) => {
                self.messages.push(format!("{}: {e:#}", tr("Recording failed")));
                return;
            }
        };
        if take.overflow.load(Relaxed) {
            self.messages.push(tr("The disk was too slow and part of the recording was lost.").into());
        }
        // Stopped during the count-in, or before any sound could arrive.
        if frames <= 0 {
            let _ = std::fs::remove_file(&path);
            return;
        }
        // Too quiet to be heard next to other tracks, and too quiet for many effects.
        let trim = self.project.track_mut(track).map_or(0.0, |t| t.gain_db);
        let peak = gain_to_db(take.peak) + trim;
        if peak < QUIET_DB {
            self.messages.push(if take.peak < 0.001 {
                tr("The recording is silent. Check the microphone and the input of the track.").into()
            } else {
                trf("The recording is quiet (peak {} dB). Turn up the microphone, or select the track and press Auto next to Gain.", &[&format!("{peak:.0}")])
            });
        }
        let rate = take.rate as f64;
        let start = take.start.load(Relaxed) as f64 / rate;
        let len = frames as f64 / rate;
        self.project.erase_range(track, start, start + len);
        let id = self.project.new_id();
        if let Some(t) = self.project.track_mut(track) {
            t.clips.push(Clip {
                id,
                name: t.name.clone(),
                source: path,
                start,
                offset: take.latency as f64 / rate,
                len,
                fade_in: 0.0,
                fade_out: 0.0,
                gain_db: 0.0,
                muted: false,
            });
        }
    }

    // ---- Import ----

    pub fn import(&mut self, path: PathBuf, at: f64) {
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if VIDEO_TYPES.contains(&ext.as_str()) {
            let _ = self.jobs.send(Job::Video(path));
        } else if AUDIO_TYPES.contains(&ext.as_str()) {
            self.imports.push((path, at));
        } else {
            self.messages.push(trf("TapeRoom cannot open .{} files.", &[&ext]));
        }
    }

    pub fn importing(&self) -> bool {
        !self.imports.is_empty() || self.sources.values().any(|s| matches!(s, Source::Loading))
    }

    fn place_imports(&mut self) {
        for (path, at) in std::mem::take(&mut self.imports) {
            let len = match self.source(&path) {
                Source::Loading => {
                    self.imports.push((path, at));
                    continue;
                }
                Source::Failed => continue,
                Source::Ready(s) => s.duration(),
            };
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let id = self.project.new_id();
            let track = self.project.add_track();
            track.name = name.clone();
            track.clips.push(Clip { id, name, source: path, start: at, offset: 0.0, len, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, muted: false });
        }
    }

    fn source(&mut self, path: &Path) -> &Source {
        let rate = self.rate();
        if !self.sources.contains_key(path) {
            let _ = self.jobs.send(Job::Audio(path.into(), rate));
            self.sources.insert(path.into(), Source::Loading);
        }
        &self.sources[path]
    }

    // ---- Plugins ----

    pub fn scan_plugins(&mut self) {
        if std::mem::replace(&mut self.scanning, true) {
            return;
        }
        let (tx, wake) = (self.done_tx.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let (mut found, mut failed) = (vec![], vec![]);
            for path in vst3_host::find_plugins() {
                match vst3_host::scan(&path) {
                    Ok(list) => found.extend(list),
                    Err(e) => failed.push((path, format!("{e:#}"))),
                }
            }
            found.sort_by_key(|p: &PluginInfo| (p.vendor.to_lowercase(), p.name.to_lowercase()));
            let _ = tx.send(Done::Scan(found, failed));
            wake();
        });
    }

    pub fn chain_mut(&mut self, chain: Chain) -> Option<&mut Vec<PluginSlot>> {
        match chain {
            Chain::Master => Some(&mut self.project.master_plugins),
            Chain::Track(id) => self.project.track_mut(id).map(|t| &mut t.plugins),
        }
    }

    pub fn add_plugin(&mut self, chain: Chain, info: &PluginInfo) -> u64 {
        let uid = self.project.new_id();
        let slot = PluginSlot {
            uid,
            path: info.path.clone(),
            cid: info.cid.clone(),
            name: info.name.clone(),
            bypass: false,
            component_state: String::new(),
            controller_state: String::new(),
            params: vec![],
        };
        if let Some(c) = self.chain_mut(chain) {
            c.push(slot);
        }
        self.load_plugins();
        self.open_editor(uid);
        uid
    }

    /// Moves an effect in front of the one at `at`, in its own chain or another.
    pub fn move_effect(&mut self, uid: u64, to: Chain, at: usize) {
        let Some(len) = self.chain_mut(to).map(|c| c.len()) else { return };
        let mut at = at.min(len);
        let chains: Vec<Chain> = std::iter::once(Chain::Master).chain(self.project.tracks.iter().map(|t| Chain::Track(t.id))).collect();
        for from in chains {
            let Some(chain) = self.chain_mut(from) else { continue };
            if let Some(i) = chain.iter().position(|s| s.uid == uid) {
                let slot = chain.remove(i);
                at -= (from == to && i < at) as usize;
                self.chain_mut(to).unwrap().insert(at, slot);
                return;
            }
        }
    }

    /// Copies a track with the present settings of its plugins.
    pub fn duplicate_track(&mut self, id: u64) -> Option<u64> {
        let new = self.project.duplicate_track(id)?;
        let from: Vec<u64> = self.project.track_mut(id)?.plugins.iter().map(|p| p.uid).collect();
        for (slot, uid) in self.project.track_mut(new)?.plugins.iter_mut().zip(from) {
            if let Some(Plugin { live: Ok(v), .. }) = self.plugins.get(&uid) {
                (slot.component_state, slot.controller_state) = v.state();
            }
        }
        Some(new)
    }

    /// Adds one of the effects that come with TapeRoom and returns its id.
    pub fn add_builtin(&mut self, chain: Chain, kind: fx::Kind) -> u64 {
        let uid = self.project.new_id();
        let slot = PluginSlot::builtin(uid, kind);
        if let Some(c) = self.chain_mut(chain) {
            c.push(slot);
        }
        uid
    }

    /// Creates the plugins the project refers to. Ones that were removed stay
    /// alive so that undo restores them with their settings.
    fn load_plugins(&mut self) {
        let rate = self.rate() as f64;
        for slot in self.project.slots() {
            if let Some(kind) = fx::Kind::from_id(&slot.cid) {
                self.builtins.entry(slot.uid).or_insert_with(|| Arc::new(Builtin::new(kind)));
                continue;
            }
            if self.plugins.contains_key(&slot.uid) {
                continue;
            }
            let live = Vst3::load(&slot.path, &slot.cid, rate)
                .map(|v| {
                    v.set_state(&slot.component_state, &slot.controller_state);
                    Arc::new(v)
                })
                .map_err(|e| format!("{e:#}"));
            if let Err(e) = &live {
                self.messages.push(format!("{}: {e}", slot.name));
            }
            self.plugins.insert(slot.uid, Plugin { live, window: None });
        }
    }

    pub fn open_editor(&mut self, uid: u64) {
        let Some((name, cid)) = self.project.slots().find(|s| s.uid == uid).map(|s| (s.name.clone(), s.cid.clone())) else { return };
        let original_size = self.config.original_size.contains(&cid);
        let Some(p) = self.plugins.get_mut(&uid) else { return };
        if let Some(w) = &p.window {
            w.focus();
            return;
        }
        let opened = match &p.live {
            Ok(v) => PluginWindow::open(v.clone(), &name, self.window, original_size).map_err(|e| format!("{e:#}")),
            Err(e) => Err(e.clone()),
        };
        match opened {
            Ok(w) => p.window = Some(w),
            Err(e) => self.messages.push(format!("{name}: {e}")),
        }
    }

    /// Switches a plugin between its original and the scaled size.
    pub fn toggle_original_size(&mut self, uid: u64) {
        let Some(cid) = self.project.slots().find(|s| s.uid == uid).map(|s| s.cid.clone()) else { return };
        let list = &mut self.config.original_size;
        if list.contains(&cid) {
            list.retain(|c| *c != cid);
        } else {
            list.push(cid);
        }
        if let Some(p) = self.plugins.get_mut(&uid) {
            p.window = None;
        }
        self.open_editor(uid);
    }

    // ---- Engine graph ----

    pub fn strip(&mut self, track: u64) -> Arc<StripState> {
        self.strips.entry(track).or_insert_with(StripState::new).clone()
    }

    fn live_fx(&self, slots: &[PluginSlot], export: bool) -> Vec<Arc<dyn Fx>> {
        let live = |s: &PluginSlot| {
            if let (true, Some(kind)) = (export, fx::Kind::from_id(&s.cid)) {
                // A fresh one, so no tail from playback leaks into the file.
                let b = Builtin::new(kind);
                b.bypass.store(s.bypass, Relaxed);
                b.set(&s.params);
                return Some(Arc::new(b) as Arc<dyn Fx>);
            }
            if let Some(b) = self.builtins.get(&s.uid) {
                b.bypass.store(s.bypass, Relaxed);
                b.set(&s.params);
                return Some(b.clone() as Arc<dyn Fx>);
            }
            let v = self.plugins.get(&s.uid)?.live.as_ref().ok()?.clone();
            v.bypass.store(s.bypass, Relaxed);
            Some(v as Arc<dyn Fx>)
        };
        slots.iter().filter_map(live).collect()
    }

    fn build_graph(&mut self, export: bool) -> Graph {
        let rate = self.rate() as f64;
        let at = |t: f64| (t * rate).round() as i64;
        let project = self.project.clone();
        // Soloing a bus silences what goes past it, soloing a track silences
        // the other tracks; either way sends keep feeding their buses.
        let solo = |kind: Kind| project.tracks.iter().any(|t| t.kind == kind && t.solo);
        let (track_solo, bus_solo) = (solo(Kind::Audio), solo(Kind::Bus));
        let bus_ids: Vec<u64> = project.buses().map(|b| b.id).collect();
        let mut buses = vec![];
        for b in project.buses() {
            let silent = b.mute || bus_solo && !b.solo;
            let gain = if silent { 0.0 } else { db_to_gain(b.volume_db) };
            let state = if export { StripState::new() } else { self.strip(b.id) };
            buses.push(GBus::new(gain, b.pan, self.live_fx(&b.plugins, export), state));
        }
        let bus_index = |id: u64| bus_ids.iter().position(|b| *b == id);
        let mut tracks = vec![];
        for t in project.tracks.iter().filter(|t| t.kind == Kind::Audio) {
            let mut clips = vec![];
            for c in t.clips.iter().filter(|c| !c.muted) {
                if let Source::Ready(s) = self.source(&c.source) {
                    // Both ends are rounded on their own so that the halves of
                    // a split clip meet without a gap.
                    let (start, end) = (at(c.start), at(c.end()));
                    clips.push(GClip {
                        source: s.clone(),
                        start,
                        len: end - start,
                        shift: at(c.offset - c.start),
                        fade_in: at(c.fade_in),
                        fade_out: at(c.fade_out),
                        gain: db_to_gain(c.gain_db),
                    });
                }
            }
            let silent = t.mute || track_solo && !t.solo;
            tracks.push(GTrack {
                clips,
                input: t.input,
                monitor: t.monitor && !export,
                trim: db_to_gain(t.gain_db),
                gain: if silent { 0.0 } else { db_to_gain(t.volume_db) },
                pan: t.pan,
                fx: self.live_fx(&t.plugins, export),
                // Exporting must not disturb the state used for playback.
                state: if export { StripState::new() } else { self.strip(t.id) },
                out: match t.output.and_then(bus_index) {
                    Some(b) => Out::Bus(b),
                    None if bus_solo && !t.solo => Out::Nowhere,
                    None => Out::Master,
                },
                sends: t.sends.iter().filter_map(|s| Some((bus_index(s.to)?, db_to_gain(s.db)))).take(MAX_SENDS).collect(),
            });
        }
        let looping = project.looping && project.loop_end - project.loop_start > 0.05 && !export;
        Graph {
            tracks,
            buses,
            dry: if export { StripState::new() } else { self.dry.clone() },
            master_fx: self.live_fx(&project.master_plugins, export),
            master_gain: db_to_gain(project.master_db),
            master: if export { StripState::new() } else { self.master.clone() },
            metronome: project.metronome && !export,
            bpm: project.bpm,
            beats_per_bar: project.beats_per_bar,
            loop_range: looping.then(|| (at(project.loop_start), at(project.loop_end))),
        }
    }

    // ---- Export ----

    pub fn start_export(&mut self, path: PathBuf, depth: Depth) {
        self.stop();
        let has_plugins = self.project.slots().next().is_some();
        // Leave room for reverb and delay tails.
        let seconds = self.project.end() + if has_plugins { 2.0 } else { 0.0 };
        let rate = self.rate();
        let total = (seconds * rate as f64).round() as i64;
        if self.project.end() <= 0.0 || total <= 0 {
            self.messages.push(tr("The project is empty.").into());
            return;
        }
        if self.importing() {
            self.messages.push(tr("Files are still loading. Try again in a moment.").into());
            return;
        }
        // Plugins cannot serve the speakers and the export at once.
        self.audio = None;
        // `rate()` has no device to ask now, so set the plugins up explicitly.
        for p in self.plugins.values() {
            if let Ok(v) = &p.live {
                let _ = v.activate(rate as f64, true);
            }
        }
        let graph = self.build_graph_at(rate);
        let progress = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = unbounded();
        let (p, c, file, wake) = (progress.clone(), cancel.clone(), path.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let r = render(graph, rate, total, &file, depth, &p, &c);
            if r.is_err() || c.load(Relaxed) {
                let _ = std::fs::remove_file(&file);
            }
            let _ = tx.send(r);
            wake();
        });
        self.export = Some(Export { progress, cancel, result, path });
    }

    /// Builds the export graph while no device is open.
    /// Peak of the mix with the same sound on every track.
    #[cfg(test)]
    pub fn mix_peak(&mut self, sound: Vec<f32>) -> f32 {
        let len = sound.len() as f64 / 48000.0;
        self.sources.insert("sound".into(), Source::Ready(crate::engine::tests::source(vec![sound])));
        for i in 0..self.project.tracks.len() {
            if self.project.tracks[i].kind == Kind::Audio {
                let id = self.project.new_id();
                let (name, source) = ("sound".into(), "sound".into());
                let clip = Clip { id, name, source, start: 0.0, offset: 0.0, len, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, muted: false };
                self.project.tracks[i].clips = vec![clip];
            }
        }
        let path = std::env::temp_dir().join(format!("taperoom-mix-{}.wav", std::process::id()));
        let graph = self.build_graph_at(48000);
        let peak = render(graph, 48000, (len * 48000.0) as i64, &path, Depth::Float32, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        std::fs::remove_file(&path).unwrap();
        peak
    }

    fn build_graph_at(&mut self, rate: u32) -> Graph {
        let mut g = self.build_graph(true);
        let factor = rate as f64 / self.rate() as f64;
        if factor != 1.0 {
            let at = |t: f64| (t * rate as f64).round() as i64;
            for (t, model) in g.tracks.iter_mut().zip(self.project.tracks.iter().filter(|t| t.kind == Kind::Audio)) {
                for (c, m) in t.clips.iter_mut().zip(model.clips.iter().filter(|c| !c.muted && matches!(self.sources.get(&c.source), Some(Source::Ready(_))))) {
                    c.start = at(m.start);
                    c.len = at(m.end()) - c.start;
                    c.shift = at(m.offset - m.start);
                    c.fade_in = at(m.fade_in);
                    c.fade_out = at(m.fade_out);
                }
            }
        }
        g
    }

    fn poll_export(&mut self) {
        let Some(export) = &self.export else { return };
        let Ok(result) = export.result.try_recv() else { return };
        let export = self.export.take().unwrap();
        self.messages.push(match result {
            Err(e) => format!("{}: {e:#}", tr("Export failed")),
            Ok(_) if export.cancel.load(Relaxed) => tr("Export cancelled.").into(),
            Ok(peak) if peak > 1.0 => trf(
                "Exported to {}, but the mix is {} dB too loud and may distort. Lower the master and export again.",
                &[&export.path.display(), &format!("{:.1}", gain_to_db(peak))],
            ),
            Ok(_) => trf("Exported to {}", &[&export.path.display()]),
        });
        self.open_audio();
        let rate = self.rate() as f64;
        for p in self.plugins.values() {
            if let Ok(v) = &p.live {
                let _ = v.activate(rate, false);
            }
        }
    }

    // ---- Undo and files ----

    /// Records finished edits as one undo step. Call when no drag is active.
    pub fn commit(&mut self) {
        if self.project != self.committed {
            let old = std::mem::replace(&mut self.committed, self.project.clone());
            self.undo.push(old);
            self.redo.clear();
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        self.commit();
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.committed = self.project.clone();
        }
    }

    pub fn redo(&mut self) {
        self.commit();
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, p));
            self.committed = self.project.clone();
        }
    }

    pub fn unsaved(&self) -> bool {
        self.project != self.saved || self.recording.is_some() || vst3_host::EDITED.load(Relaxed)
    }

    pub fn save(&mut self, path: PathBuf) -> bool {
        let mut copy = self.project.clone();
        for slot in copy.slots_mut() {
            if let Some(Plugin { live: Ok(v), .. }) = self.plugins.get(&slot.uid) {
                (slot.component_state, slot.controller_state) = v.state();
            }
        }
        match copy.save(&path) {
            Ok(()) => {
                self.saved = self.project.clone();
                self.remember(&path);
                self.path = Some(path);
                vst3_host::EDITED.store(false, Relaxed);
                true
            }
            Err(e) => {
                self.messages.push(format!("{e:#}"));
                false
            }
        }
    }

    /// Returns whether the file could be read.
    pub fn open(&mut self, path: PathBuf) -> bool {
        match Project::load(&path) {
            Ok(p) => {
                self.remember(&path);
                self.replace_project(p, Some(path));
                true
            }
            Err(e) => {
                self.messages.push(format!("{e:#}"));
                false
            }
        }
    }

    /// Puts a project file at the top of the recent ones.
    fn remember(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or(path.to_path_buf());
        let list = &mut self.config.recent;
        list.retain(|p| *p != path);
        list.insert(0, path);
        list.truncate(12);
    }

    pub fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.stop();
        self.imports.clear();
        self.sources.clear();
        self.strips.clear();
        self.video = None;
        self.builtins.clear();
        // Ids restart with each project, so old plugins must not be matched.
        for (_, mut p) in self.plugins.drain() {
            p.window = None;
            // Some plugins crash when destroyed; an idle leftover is harmless.
            std::mem::forget(p.live);
        }
        self.undo.clear();
        self.redo.clear();
        self.committed = project.clone();
        self.saved = project.clone();
        self.project = project;
        self.path = path;
        self.load_plugins();
        vst3_host::EDITED.store(false, Relaxed);
        self.seek(0.0);
    }

    /// Releases the device and ends the process. Plugins get no chance to run
    /// their exit code, which is where several of them crash.
    pub fn shut_down(&mut self) -> ! {
        self.save_config();
        self.audio = None;
        for p in self.plugins.values_mut() {
            p.window = None;
        }
        crate::quit_now()
    }

    pub fn save_config(&mut self) {
        if self.config != self.saved_config {
            write_json("config.json", &self.config);
            self.saved_config = self.config.clone();
        }
    }

    // ---- Per-frame upkeep ----

    pub fn update(&mut self) {
        self.poll_export();
        while let Ok(done) = self.done.try_recv() {
            match done {
                Done::Audio(path, rate, result) if rate == self.rate() || self.export.is_some() => {
                    let state = match result {
                        Ok(a) => Source::Ready(Arc::new(a)),
                        Err(e) => {
                            self.messages.push(format!("{e:#}"));
                            Source::Failed
                        }
                    };
                    self.sources.insert(path, state);
                    self.sent = None;
                }
                // Decoded for a sample rate that is no longer in use.
                Done::Audio(..) => {}
                Done::Video(path, Ok(info)) => {
                    self.project.video = Some(VideoClip { path: path.clone(), start: 0.0, len: info.duration });
                    if info.has_audio {
                        self.imports.push((path, 0.0));
                    }
                }
                Done::Video(_, Err(e)) => self.messages.push(format!("{e:#}")),
                Done::Scan(found, failed) => {
                    write_json("plugins.json", &found);
                    self.catalog = found;
                    self.scan_failures = failed;
                    self.scanning = false;
                }
                Done::Take { track, path, result, take } => self.finish_take(track, path, result, take),
            }
        }
        if self.export.is_some() {
            return;
        }
        if let Some(a) = &self.audio {
            a.engine.garbage.try_iter().for_each(drop);
            if a.needs_reopen() {
                self.recording = None;
                self.audio = None;
                // Give the driver a moment to settle.
                self.retry_audio = Some(Instant::now() + Duration::from_millis(500));
            }
        }
        if self.retry_audio.is_some_and(|t| Instant::now() >= t) {
            self.open_audio();
        }
        self.update_link();
        self.place_imports();
        self.load_plugins();
        let used: HashSet<u64> = self.project.slots().map(|s| s.uid).collect();
        for (uid, p) in &mut self.plugins {
            if p.window.as_ref().is_some_and(|w| w.closed() || !used.contains(uid)) {
                p.window = None;
            }
            if let Ok(v) = &p.live
                && v.idle()
            {
                self.sent = None;
            }
        }
        match &self.project.video {
            Some(v) if self.video.as_ref().is_none_or(|p| p.path != v.path) => {
                let wake = self.repaint.clone();
                self.video = Some(VideoPlayer::new(v.path.clone(), move || wake()));
            }
            None => self.video = None,
            _ => {}
        }
        if self.audio.is_some() && self.sent.as_ref() != Some(&self.project) {
            let graph = self.build_graph(false);
            self.graph_latency = graph.latency();
            let queue = &self.audio.as_ref().unwrap().engine.cmd;
            if queue.try_send(Cmd::Graph(Box::new(graph))).is_ok() {
                self.sent = Some(self.project.clone());
            }
        }
    }
}

struct TrackWriter {
    track: u64,
    take: TakeInfo,
    path: PathBuf,
    file: Option<hound::WavWriter<std::io::BufWriter<std::fs::File>>>,
    input: rtrb::Consumer<f32>,
    channels: usize,
    peaks: LivePeaks,
    pending: Vec<f32>,
    frames: u64,
    error: Option<hound::Error>,
}

impl TrackWriter {
    fn drain(&mut self) {
        let n = self.input.slots() / self.channels * self.channels;
        let Ok(chunk) = self.input.read_chunk(n) else { return };
        let (a, b) = chunk.as_slices();
        for s in a.iter().chain(b) {
            if let (Some(f), None) = (&mut self.file, &self.error) {
                self.error = f.write_sample(*s).err();
            }
            self.pending.push(*s);
        }
        chunk.commit_all();
        self.frames += (n / self.channels) as u64;
        let size = media::PEAK_SIZES[0] * self.channels;
        let whole = self.pending.len() / size * size;
        let mut peaks = self.peaks.lock().unwrap();
        for c in self.pending[..whole].chunks(size) {
            peaks.push(c.iter().fold([f32::MAX, f32::MIN], |p, s| media::widen(p, [*s, *s])));
        }
        self.pending.drain(..whole);
    }
}

/// Moves a take from the audio thread to disk until the engine lets go of it.
fn write_take(mut writers: Vec<TrackWriter>, tx: Sender<Done>, wake: Arc<dyn Fn() + Send + Sync>) {
    let mut flushed = Instant::now();
    loop {
        // Checked before draining so the last samples cannot be missed.
        let ended = writers.iter().all(|w| w.input.is_abandoned());
        writers.iter_mut().for_each(TrackWriter::drain);
        if ended {
            break;
        }
        if flushed.elapsed() > Duration::from_secs(2) {
            // Keeps the file playable if the computer loses power.
            for w in &mut writers {
                if let Some(e) = w.file.as_mut().and_then(|f| f.flush().err()) {
                    w.error.get_or_insert(e);
                }
            }
            flushed = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    for mut w in writers {
        w.take.peak = w.peaks.lock().unwrap().iter().fold(0.0, |p: f32, [lo, hi]| p.max(*hi).max(-lo));
        let closed = w.file.take().map_or(Ok(()), |f| f.finalize());
        let result = match w.error.or(closed.err()) {
            Some(e) => Err(e.into()),
            None => Ok(w.frames),
        };
        let _ = tx.send(Done::Take { track: w.track, path: w.path, result, take: w.take });
    }
    wake();
}

/// Renders the graph to a file as fast as possible. Returns the highest peak.
fn render(
    graph: Graph,
    rate: u32,
    total: i64,
    path: &Path,
    depth: Depth,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<f32> {
    let (bits, format) = match depth {
        Depth::Int16 => (16, hound::SampleFormat::Int),
        Depth::Int24 => (24, hound::SampleFormat::Int),
        Depth::Float32 => (32, hound::SampleFormat::Float),
    };
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: bits, sample_format: format };
    let mut file = hound::WavWriter::create(path, spec).with_context(|| trf("Cannot write {}", &[&path.display()]))?;
    // Plugin latency would shift the whole mix, so that much is discarded.
    let mut skip = graph.latency();
    let (mut processor, engine) = Processor::new(rate as f64, Arc::default());
    let (mut l, mut r) = (vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]);
    let _ = engine.cmd.send(Cmd::Graph(Box::new(graph)));
    // A stopped block first, so faders are in place when the music starts.
    processor.process(&[], MAX_BLOCK, &mut l, &mut r);
    let _ = engine.cmd.send(Cmd::Play { count_in: 0 });
    let scale = (1i64 << (bits - 1)) as f64 - 1.0;
    let (mut written, mut peak) = (0, 0f32);
    while written < total && !cancel.load(Relaxed) {
        processor.process(&[], MAX_BLOCK, &mut l, &mut r);
        for (l, r) in l.iter().zip(&r).skip(skip).take((total - written) as usize) {
            for s in [*l, *r] {
                peak = peak.max(s.abs());
                match depth {
                    Depth::Float32 => file.write_sample(s)?,
                    _ => file.write_sample((s.clamp(-1.0, 1.0) as f64 * scale).round() as i32)?,
                }
            }
            written += 1;
        }
        skip = skip.saturating_sub(MAX_BLOCK);
        progress.store((written as f64 / total as f64).to_bits(), Relaxed);
    }
    file.finalize()?;
    Ok(peak)
}

fn timestamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn file_safe(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c }).take(80).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "Track".into() } else { s.into() }
}

fn free_path(dir: &Path, stem: &str) -> PathBuf {
    let numbered = (2..).map(|n| dir.join(format!("{stem} ({n}).wav")));
    std::iter::once(dir.join(format!("{stem}.wav"))).chain(numbered).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{graph, source, track};

    #[test]
    fn export_matches_the_source() {
        let data: Vec<f32> = (0..5000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let path = std::env::temp_dir().join(format!("taperoom-export-{}.wav", std::process::id()));
        let g = graph(vec![track(source(vec![data.clone()]), 100)]);
        let peak = render(g, 48000, 6000, &path, Depth::Float32, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        let a = media::load_audio(&path, 48000).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!((peak - 0.5).abs() < 0.01);
        assert_eq!(a.channels[0].len(), 6000);
        assert!(a.channels[0][..100].iter().all(|s| *s == 0.0));
        for (x, y) in a.channels[0][100..5100].iter().zip(&data) {
            assert!((x - y).abs() < 1e-5);
        }
    }

    #[test]
    fn take_is_written_completely() {
        let dir = std::env::temp_dir().join(format!("taperoom-take-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let (mut out, input) = rtrb::RingBuffer::new(48000);
        let take = TakeInfo { start: Arc::default(), overflow: Arc::default(), rate: 48000, latency: 0, peak: 0.0 };
        let w = TrackWriter { track: 7, take, path: path.clone(), file: Some(hound::WavWriter::create(&path, spec).unwrap()), input, channels: 1, peaks: LivePeaks::default(), pending: vec![], frames: 0, error: None };
        let peaks = w.peaks.clone();
        let (tx, rx) = unbounded();
        let t = std::thread::spawn(move || write_take(vec![w], tx, Arc::new(|| {})));
        let data: Vec<f32> = (0..20_000).map(|i| i as f32 / 20_000.0).collect();
        for c in data.chunks(480) {
            out.push_entire_slice(c).unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(out);
        t.join().unwrap();
        let Ok(Done::Take { track: 7, result: Ok(20_000), .. }) = rx.try_recv() else { panic!("wrong result") };
        assert_eq!(media::load_audio(&path, 48000).unwrap().channels[0], data);
        assert_eq!(peaks.lock().unwrap().len(), 20_000 / 256);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_safe("Giọng: chính/phụ?"), "Giọng_ chính_phụ_");
        assert_eq!(file_safe(" .. "), "Track");
    }
}
