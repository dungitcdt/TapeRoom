//! Everything the app does apart from drawing: owns the open project and keeps
//! the engine, plugins, media and disk in step with it.

use crate::stems;
use crate::applink::AppLink;
use crate::audio::{AudioConfig, AudioIo};
pub use crate::encode::{Depth, Format};
use crate::encode;
use crate::engine::*;
use crate::fx::{self, Builtin};
use crate::i18n::{tr, trf};
use crate::harmony::Part;
use crate::master;
use crate::loudness::{self, History, Tap};
use crate::stretch;
use crate::subtitles::Words;
use crate::media::{self, AudioSource, VideoInfo, VideoPlayer};
use crate::model::*;
use crate::notes::{self, Note, Voice};
use crate::plugin_window::PluginWindow;
use crate::recovery::{self, Leftover, Recovery, Unfinished};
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
pub const LYRICS_TYPES: [&str; 2] = ["lrc", "txt"];
pub const VIDEO_TYPES: [&str; 8] = ["mp4", "mov", "mkv", "avi", "wmv", "webm", "m4v", "3gp"];

/// Which part of the timeline is on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Pixels per second.
    pub zoom: f64,
    /// Seconds at the left edge.
    pub left: f64,
    /// Pixels scrolled down through the tracks.
    pub top: f32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub audio: AudioConfig,
    pub theme: String,
    /// The theme to return to when changing between light and dark.
    pub other_theme: String,
    pub font: String,
    /// False in files from before version 1.3, whose "Segoe UI" was the default and nobody's choice.
    #[serde(default)]
    pub font_is_chosen: bool,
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
    /// The part of the timeline seen in each project, the last used first.
    pub places: Vec<(PathBuf, Look)>,
    /// Stopping returns the playhead to where it started from.
    pub return_on_stop: bool,
    /// The playhead goes to the lines of the grid only, not to wherever the pointer is.
    pub snap_playhead: bool,
    /// Left, top, width and height of the video window, as it was last dragged.
    pub video_place: Option<[f32; 4]>,
    pub look_for_updates: bool,
    /// When that was done last, in seconds since 1970.
    pub last_look: u64,
    /// The version whose news were shown.
    pub version_seen: String,
    /// Parts of the inspector that are folded away.
    pub folded: Vec<String>,
    /// Class ids of plugins whose windows stay at 100%.
    pub original_size: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { audio: AudioConfig::default(), theme: "Tape".into(), other_theme: String::new(), font: crate::fonts::INTER.into(), font_is_chosen: true, compact: false, wallpaper: Default::default(), effects_tab: false, language: "en".into(), linked_app: String::new(), recent: vec![], places: vec![], return_on_stop: false, snap_playhead: false, video_place: None, look_for_updates: true, last_look: 0, version_seen: String::new(), folded: vec![], original_size: vec![] }
    }
}

impl Config {
    /// Moves settings of older versions to the present defaults.
    pub fn renew(mut self) -> Self {
        if !self.font_is_chosen && self.font == crate::ui::theme::SEGOE {
            self.font = crate::fonts::INTER.into();
        }
        self.font_is_chosen = true;
        self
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

pub fn read_json<T: Default + for<'a> Deserialize<'a>>(name: &str) -> T {
    std::fs::read(config_dir().join(name)).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

pub fn write_json(name: &str, value: &impl Serialize) {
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
    Tone((PathBuf, Tone), Arc<AudioSource>, AudioSource),
    Heard(PathBuf, Arc<AudioSource>, Arc<Heard>),
    /// For a Vocal Tune, or just to be told.
    Key(Option<u64>, Option<stretch::Key>),
    Split { clip: Clip, voice: PathBuf, music: PathBuf, result: Option<Result<()>> },
    Merged { track: u64, was: Vec<Clip>, path: PathBuf, result: Result<AudioSource> },
}

/// The pitch of a recording and the notes in it.
pub type Heard = (Voice, Vec<Note>);

/// How often unsaved work is copied to the recovery file.
const BACKUP: Duration = Duration::from_secs(5);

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
    region: (i64, i64),
    looped: Option<(i64, i64)>,
}

/// One time through the music within a recording, in samples.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pass {
    pub start: i64,
    /// Where it is in the file.
    pub offset: i64,
    pub len: i64,
}

/// Cuts a recording of `frames` samples into its rounds through the loop, and
/// keeps what falls into the region that was to be recorded.
fn passes(start: i64, frames: i64, latency: i64, looped: Option<(i64, i64)>, region: (i64, i64)) -> Vec<Pass> {
    let (mut at, mut done, total) = (start, 0, frames - latency);
    let mut found = vec![];
    while done < total {
        let end = looped.filter(|l| at < l.1).map_or(i64::MAX, |l| l.1);
        let len = (total - done).min(end - at);
        let (from, to) = (at.max(region.0), (at + len).min(region.1));
        if to > from {
            found.push(Pass { start: from, offset: latency + done + from - at, len: to - from });
        }
        done += len;
        at = looped.map_or(0, |l| l.0);
    }
    found
}


type LivePeaks = Arc<Mutex<Vec<[f32; 2]>>>;

pub struct Recording {
    info: TakeInfo,
    /// (track id, waveform so far)
    pub tracks: Vec<(u64, LivePeaks)>,
    files: Vec<PathBuf>,
}

impl Recording {
    /// What is being recorded now, given the number of peaks so far.
    pub fn now(&self, peaks: usize) -> Option<Pass> {
        let i = &self.info;
        let start = i.start.load(Relaxed);
        if start == i64::MIN {
            return None;
        }
        passes(start, (peaks * media::PEAK_SIZES[0]) as i64, i.latency as i64, i.looped, i.region).pop()
    }
    pub fn rate(&self) -> f64 {
        self.info.rate as f64
    }
    pub fn seconds_per_peak(&self) -> f64 {
        media::PEAK_SIZES[0] as f64 / self.info.rate as f64
    }
}

pub struct Export {
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Receiver<Result<f32>>,
    path: PathBuf,
    /// The track that this file replaces, and its imprint.
    freeze: Option<(u64, u64)>,
    /// How to finish the mix, once that is known.
    mastering: Option<Receiver<master::Plan>>,
}

impl Export {
    pub fn is_mastering(&self) -> bool {
        self.mastering.is_some()
    }

    pub fn progress(&self) -> f32 {
        f64::from_bits(self.progress.load(Relaxed)) as f32
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Relaxed);
    }
}

/// What a plugin chain belongs to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Chain {
    Track(u64),
    Master,
}

pub struct Session {
    /// The driver was told to stop. One that hangs never does.
    told_to_stop: bool,
    /// A voice that is being taken out of a song.
    pub split: Option<stems::Job>,
    /// The key that was found last, for whoever asked.
    pub key: Option<stretch::Key>,
    /// Loudness of the mix before and after it was mastered.
    pub mastered: Option<(f32, f32)>,
    /// Where the playhead was when it began to move, in seconds.
    started: f64,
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
    /// Sounds in another key or at another speed.
    toned: HashMap<(PathBuf, Tone), Source>,
    /// The notes of recordings, None while listening.
    voices: HashMap<PathBuf, Option<Arc<Heard>>>,
    /// A control is being moved: long work waits until it is let go.
    pub hold: bool,
    held_back: bool,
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
    loudness: Arc<Tap>,
    pub heard: History,
    was_playing: bool,
    /// Where writing automation has got to, and the values seen last.
    writing: Option<(f64, HashMap<u64, f32>)>,
    sent: Option<Project>,
    graph_latency: usize,
    pub recording: Option<Recording>,
    pub video: Option<VideoPlayer>,
    pub link: Option<AppLink>,
    pub export: Option<Export>,
    recovery: Recovery,
    /// What the recovery file holds, and when it was last looked at.
    backed_up: Option<Project>,
    backup_due: Instant,
    /// Brought back after a crash and not saved since.
    restored: bool,
    pub messages: Vec<String>,
    /// Lyrics were just read from a file.
    pub new_lyrics: bool,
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
        let config = read_json::<Config>("config.json").renew();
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
            told_to_stop: false,
            split: None,
            key: None,
            mastered: None,            started: 0.0,
            toned: HashMap::new(),
            voices: HashMap::new(),
            hold: false,
            held_back: false,
            jobs,
            done_tx,
            done,
            imports: vec![],
            plugins: HashMap::new(),
            builtins: HashMap::new(),
            dry: StripState::new(),
            loudness: Arc::new(Tap::new()),
            heard: History::default(),
            was_playing: false,
            writing: None,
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
            recovery: Recovery::new(),
            backed_up: None,
            backup_due: Instant::now() + BACKUP,
            restored: false,
            messages: vec![],
            new_lyrics: false,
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
            self.toned.clear();
            self.voices.clear();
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
            if self.playing() {
                // Listening goes on from here.
                self.started = p as f64 / self.rate() as f64;
            }
        }
    }

    pub fn play(&mut self) {
        if self.audio.is_none() {
            self.messages.push(tr("No audio device is open. Choose one in Settings.").into());
        } else {
            self.started = self.position();
            self.send(Cmd::Play { count_in: 0 });
        }
    }

    #[cfg(test)]
    pub fn started_at(&mut self, t: f64) {
        self.started = t;
    }

    pub fn stop(&mut self) {
        self.told_to_stop = true;
        let at = self.position();
        let was_recording = self.recording.take().is_some();
        self.send(Cmd::StopRecord);
        self.send(Cmd::Stop);
        if !was_recording {
            // Stay where the listener heard it stop.
            self.seek(at);
        }
    }

    /// Why the program should not be closed now.
    pub fn busy(&self) -> Option<&'static str> {
        if self.recording.is_some() {
            Some(tr("Stop recording before closing TapeRoom."))
        } else if self.export.is_some() {
            Some(tr("Wait for the export to finish before closing TapeRoom."))
        } else if self.split.is_some() {
            Some(tr("The voice is still being separated. Cancel that before closing TapeRoom."))
        } else if self.playing() && !self.told_to_stop {
            Some(tr("Stop playing before closing TapeRoom."))
        } else {
            None
        }
    }

    /// Stops for the listener, who may want to hear the same part again.
    pub fn halt(&mut self) {
        let from = self.started;
        self.stop();
        if self.config.return_on_stop {
            self.seek(from);
        }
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
        let rate = audio.rate;
        let at = |t: f64| (t * rate as f64).round() as i64;
        let p = &self.project;
        let tempo = p.tempo_map();
        let cursor = self.shared.pos.load(Relaxed);
        let rolling = self.playing();
        let valid = p.loop_end - p.loop_start > 0.05;
        let mut region = (cursor, i64::MAX);
        let mut from = cursor;
        if p.punch && valid {
            region = (at(p.loop_start), at(p.loop_end));
            anyhow::ensure!(!rolling || p.looping || cursor < region.1, "{}", tr("The playhead is already past the part to record."));
            if p.pre_roll > 0 || cursor >= region.0 {
                from = region.0;
            }
        } else if rolling {
            region.0 = 0;
        }
        let lead = (p.pre_roll * p.beats_per_bar) as f64;
        from = at(tempo.time(tempo.beat(from as f64 / rate as f64) - lead)).min(from).max(0);
        let bar = 60.0 / tempo.bpm(from as f64 / rate as f64) * p.beats_per_bar as f64;
        let looped = (p.looping && valid).then(|| (at(p.loop_start), at(p.loop_end)));
        let dir = self.recordings_dir();
        std::fs::create_dir_all
(&dir).with_context(|| trf("Cannot write {}", &[&dir.display()]))?;
        let info = TakeInfo {
            start: Arc::new(AtomicI64::new(i64::MIN)),
            overflow: Arc::default(),
            rate,
            latency: audio.latency().iter().sum::<usize>() + self.graph_latency,
            peak: 0.0,
            region,
            looped,
        };
        let stamp = timestamp();
        let (mut sinks, mut writers, mut shown, mut files) = (vec![], vec![], vec![], vec![]);
        for t in armed {
            let path = free_path(&dir, &format!("{} {stamp}", safe_name(&t.name)));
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
            files.push(path.clone());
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
        if !rolling && from != cursor {
            self.seek(from as f64 / rate as f64);
        }
        self.send(Cmd::Record(Box::new(RecTake {
            tracks: sinks,
            start: info.start.clone(),
            overflow: info.overflow.clone(),
            region,
            looped,
        })));
        if !rolling {
            self.started = cursor as f64 / rate as f64;
            let count_in = if self.project.count_in { (bar * rate as f64) as i64 } else { 0 };
            self.send(Cmd::Play { count_in });
        }
        self.recording = Some(Recording { info, tracks: shown, files });
        Ok(())
    }

    // ---- Automation ----

    /// Where a control stands now, from 0 to 1.
    pub fn place(&self, track: &Track, target: Target) -> f32 {
        match target {
            Target::Volume => volume_place(track.volume_db),
            Target::Pan => (track.pan + 1.0) / 2.0,
            Target::Param { uid, id } => {
                let Some(slot) = track.plugins.iter().find(|s| s.uid == uid) else { return 0.0 };
                match (fx::Kind::from_id(&slot.cid), self.plugins.get(&uid)) {
                    (Some(kind), _) => {
                        let p = kind.params().get(id as usize);
                        p.map_or(0.0, |p| p.place(slot.params.get(id as usize).copied().unwrap_or(p.default)))
                    }
                    (None, Some(Plugin { live: Ok(v), .. })) => v.param(id),
                    _ => 0.0,
                }
            }
        }
    }

    /// Whether moved controls are being written down right now.
    pub fn writing(&self) -> bool {
        self.writing.is_some()
    }

    /// Follows the controls of lanes in write mode while the music plays. A
    /// lane is left alone until its control is touched.
    fn write_automation(&mut self) {
        let any = self.project.tracks.iter().flat_map(|t| &t.lanes).any(|l| l.write);
        if !any || !self.playing() || self.shared.counting_in.load(Relaxed) {
            self.writing = None;
            return;
        }
        let now = self.position();
        let mut values = HashMap::new();
        for t in &self.project.tracks {
            for l in t.lanes.iter().filter(|l| l.write) {
                values.insert(l.id, self.place(t, l.target));
            }
        }
        let Some((last, touched)) = &mut self.writing else {
            // Not a number marks a control that was not touched yet.
            self.writing = Some((now, values.into_iter().flat_map(|(id, v)| [(id, v), (u64::MAX - id, f32::NAN)]).collect()));
            return;
        };
        // Went round the loop or was moved elsewhere.
        let from = if now >= *last && now - *last < 1.0 { *last } else { now };
        for l in self.project.tracks.iter_mut().flat_map(|t| &mut t.lanes) {
            let Some(value) = values.get(&l.id) else { continue };
            let old = touched.entry(l.id).or_insert(*value);
            let moved = (*old - value).abs() > 1e-5;
            let start = *old;
            *old = *value;
            let held = touched.entry(u64::MAX - l.id).or_insert(f32::NAN);
            if moved && held.is_nan() {
                // What was there before ends here instead of sloping towards the new.
                let before = l.at(from).unwrap_or(start);
                l.draw(from, from, before);
                *held = 0.0;
            }
            if !held.is_nan() {
                l.draw(from, now, *value);
            }
        }
        *last = now;
    }

    /// Ends a recording once its part is complete. The music plays on.
    fn punch_out(&mut self) {
        let Some(rec) = &self.recording else { return };
        let i = &rec.info;
        if i.looped.is_none() && i.region.1 != i64::MAX {
            // The last notes are still on their way through the device.
            let end = i.region.1 + i.latency as i64 + i.rate as i64 / 20;
            if self.shared.pos.load(Relaxed) > end {
                self.toggle_record();
            }
        }
    }

    fn finish_take(&mut self,
 track: u64, path: PathBuf, result: Result<u64>, take: TakeInfo) {
        let frames = match result {
            Ok(f) => f as i64,
            Err(e) => {
                self.messages.push(format!("{}: {e:#}", tr("Recording failed")));
                return;
            }
        };
        if take.overflow.load(Relaxed) {
            self.messages.push(tr("The disk was too slow and part of the recording was lost.").into());
        }
        let found = passes(take.start.load(Relaxed), frames, take.latency as i64, take.looped, take.region);
        // Stopped during the count-in, before the part to record, or before any sound could arrive.
        let Some(longest) = found.iter().map(|p| p.len).max() else {
            let _ = std::fs::remove_file(&path);
            return;
        };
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
        let rounds: Vec<Pass> = found.into_iter().filter(|p| p.len == longest || p.len as f64 > rate * 0.3).collect();
        // The last one that was sung to the end is played. The others can be chosen from.
        let best = rounds.iter().rposition(|p| p.len * 2 >= longest).unwrap_or(0);
        let mut next = self.project.next_id;
        let Some(t) = self.project.track_mut(track) else { return };
        let mut id = || {
            next += 1;
            next
        };
        let (from, to) = (rounds[best].start as f64 / rate, (rounds[best].start + rounds[best].len) as f64 / rate);
        // What is about to be replaced stays available, wherever it came from.
        for c in t.clips.iter().filter(|c| c.start < to && c.end() > from) {
            if !t.takes.iter().any(|k| k.source == c.source) {
                t.takes.push(Clip { id: id(), fade_in: 0.0, fade_out: 0.0, muted: false, ..c.clone() });
            }
        }
        let first = t.takes.len();
        for p in &rounds {
            let name = trf("Take {}", &[&(t.takes.len() + 1)]);
            t.takes.push(Clip {
                id: id(),
                name,
                source: path.clone(),
                start: p.start as f64 / rate,
                offset: p.offset as f64 / rate,
                len: p.len as f64 / rate,
                fade_in: 0.0,
                fade_out: 0.0,
                gain_db: 0.0,
                muted: false,
                pitch: 0.0,
                speed: 1.0,
                notes: vec![],
            });
        }
        t.show_takes |= rounds.len() > 1;
        let chosen = t.takes[first + best].clone();
        self.project.next_id = next;
        self.project.use_take(track, &chosen, from, to);
    }

    // ---- Import ----

    pub fn import(&mut self, path: PathBuf, at: f64) {
        let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if VIDEO_TYPES.contains(&ext.as_str()) {
            let _ = self.jobs.send(Job::Video(path));
        } else if AUDIO_TYPES.contains(&ext.as_str()) {
            self.imports.push((path, at));
        } else if LYRICS_TYPES.contains(&ext.as_str()) {
            match std::fs::read(&path) {
                Ok(data) => {
                    self.project.lyrics = crate::lyrics::read(&data);
                    self.new_lyrics = true;
                }
                Err(e) => self.messages.push(format!("{}: {e}", path.display())),
            }
        } else {
            self.messages.push(trf("TapeRoom cannot open .{} files.", &[&ext]));
        }
    }

    pub fn importing(&self) -> bool {
        !self.imports.is_empty() || self.sources.values().chain(self.toned.values()).any(|s| matches!(s, Source::Loading))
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
            track.clips.push(Clip { id, name, source: path, start: at, offset: 0.0, len, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, muted: false, pitch: 0.0, speed: 1.0, notes: vec![] });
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

    /// What a clip plays, once it is there.
    fn sound(&mut self, clip: &Clip) -> Option<Arc<AudioSource>> {
        let Source::Ready(plain) = self.source(&clip.source) else { return None };
        let plain = plain.clone();
        let Some(tone) = clip.tone() else { return Some(plain) };
        let key = (clip.source.clone(), tone);
        match self.toned.get(&key) {
            Some(Source::Ready(s)) => return Some(s.clone()),
            Some(_) => return self.as_before(clip, plain),
            None if self.hold => {
                self.held_back = true;
                return self.as_before(clip, plain);
            }
            None => {}
        }
        self.toned.insert(key.clone(), Source::Loading);
        let before = self.as_before(clip, plain.clone());
        let notes = clip.notes.clone();
        let heard = self.voices.get(&clip.source).cloned().flatten();
        let (tx, wake) = (self.done_tx.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let sung = (tone.2 != 0).then(|| match &heard {
                Some(h) => notes::apply(&plain, &h.0, &notes),
                None => notes::apply(&plain, &Voice::of(&plain), &notes),
            });
            let made = if (tone.0, tone.1) == (0, 10_000) {
                sung.unwrap_or_else(|| stretch::change(&plain, 0.0, 1.0))
            } else {
                stretch::change(sung.as_ref().unwrap_or(&plain), tone.0 as f64 / 100.0, tone.1 as f64 / 10_000.0)
            };
            let _ = tx.send(Done::Tone(key, plain, made));
            wake();
        });
        before
    }

    /// What a clip with changed notes played before the last change. It goes on
    /// until the new sound is made.
    fn as_before(&self, clip: &Clip, plain: Arc<AudioSource>) -> Option<Arc<AudioSource>> {
        let tone = clip.tone().filter(|t| t.2 != 0)?;
        let old = self.toned.iter().find_map(|((path, t), s)| match s {
            Source::Ready(s) if *path == clip.source && (t.0, t.1) == (tone.0, tone.1) => Some(s.clone()),
            _ => None,
        });
        old.or_else(|| ((tone.0, tone.1) == (0, 10_000)).then_some(plain))
    }

    /// The notes of a recording. None while it is still being listened to.
    pub fn voice(&mut self, path: &Path) -> Option<Arc<Heard>> {
        if let Some(h) = self.voices.get(path) {
            return h.clone();
        }
        let Source::Ready(sound) = self.source(path) else { return None };
        let sound = sound.clone();
        self.voices.insert(path.into(), None);
        let (tx, wake, path) = (self.done_tx.clone(), self.repaint.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            let curve = Voice::of(&sound);
            let notes = curve.notes();
            let _ = tx.send(Done::Heard(path, sound, Arc::new((curve, notes))));
            wake();
        });
        None
    }

    /// Whether the sound of a clip is still being made.
    pub fn being_made(&self, clip: &Clip) -> bool {
        clip.tone().is_some_and(|t| !matches!(self.toned.get(&(clip.source.clone(), t)), Some(Source::Ready(_))))
    }

    /// Listens for the key: of one clip, or of what plays along with the voice
    /// that the effect `tune` is on, and sets that effect to it.
    pub fn find_key(&mut self, clip: Option<u64>, tune: Option<u64>) {
        let own = |t: &Track| t.plugins.iter().any(|s| Some(s.uid) == tune);
        let of = |wanted: &dyn Fn(&Track) -> bool| -> Vec<Clip> {
            self.project.tracks.iter().filter(|t| !t.mute && wanted(t)).flat_map(|t| &t.clips).filter(|c| !c.muted).cloned().collect()
        };
        let mut clips = match clip {
            Some(id) => self.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.id == id).cloned().collect(),
            None => of(&|t| !own(t)),
        };
        if clips.is_empty() {
            clips = of(&own);
        }
        let parts: Vec<_> = clips.iter().filter_map(|c| Some((self.sound(c)?, c.offset, c.offset + c.len))).collect();
        if parts.is_empty() {
            self.messages.push(tr("There is no sound here to find the key of.").into());
            return;
        }
        let (tx, wake) = (self.done_tx.clone(), self.repaint.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Key(tune, stretch::find_key(&parts)));
            wake();
        });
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
            key: None,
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

    /// An effect with its present settings.
    pub fn slot_now(&self, uid: u64) -> Option<PluginSlot> {
        let mut slot = self.project.slots().find(|s| s.uid == uid)?.clone();
        if let Some(Plugin { live: Ok(v), .. }) = self.plugins.get(&uid) {
            (slot.component_state, slot.controller_state) = v.state();
        }
        Some(slot)
    }

    /// Gives an effect the settings of another one of its kind.
    pub fn apply_settings(&mut self, uid: u64, from: &PluginSlot) {
        if let Some(Plugin { live: Ok(v), .. }) = self.plugins.get(&uid) {
            v.set_state(&from.component_state, &from.controller_state);
            vst3_host::EDITED.store(true, Relaxed);
        }
        if let Some(slot) = self.project.slots_mut().find(|s| s.uid == uid) {
            slot.params = from.params.clone();
        }
    }

    /// Puts saved effects at the end of a chain.
    pub fn add_chain(&mut self, chain: Chain, slots: &[PluginSlot]) {
        for slot in slots {
            let slot = PluginSlot { uid: self.project.new_id(), key: None, ..slot.clone() };
            if let Some(c) = self.chain_mut(chain) {
                c.push(slot);
            }
        }
        self.load_plugins();
    }

    /// The project with the present settings of its plugins.
    pub fn snapshot(&self) -> Project {
        let mut copy = self.project.clone();
        self.collect_states(&mut copy);
        copy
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
        // Its settings change without the project knowing, so they must be heard.
        for t in self.project.tracks.iter_mut().filter(|t| t.frozen.is_some() && t.plugins.iter().any(|s| s.uid == uid)) {
            t.frozen = None;
            self.messages.push(trf("{} is no longer frozen, so that its plugins can be heard.", &[&t.name]));
        }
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

    fn live_fx(&self, slots: &[PluginSlot], lanes: &[Lane], keys: &[u64], export: bool) -> Vec<Insert> {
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
        let rate = self.rate() as f64;
        let insert = |s: &PluginSlot| {
            let own = lanes.iter().filter(|l| l.on && !l.write && !l.points.is_empty());
            let lanes = own.filter_map(|l| match l.target {
                Target::Param { uid, id } if uid == s.uid => Some((id, curve(l, rate))),
                _ => None,
            });
            let key = s.key.and_then(|k| keys.iter().position(|i| *i == k));
            Some(Insert { fx: live(s)?, key, lanes: lanes.collect() })
        };
        slots.iter().filter_map(insert).collect()
    }

    /// Volume and pan of a track that are written down.
    fn moves(&self, t: &Track, silent: bool) -> Moves {
        let find = |target| t.lanes.iter().find(|l| l.on && !l.write && !l.points.is_empty() && l.target == target);
        let rate = self.rate() as f64;
        Moves { volume: find(Target::Volume).filter(|_| !silent).map(|l| curve(l, rate)), pan: find(Target::Pan).map(|l| curve(l, rate)), scale: 1.0 }
    }


    fn build_graph(&mut self, export: bool) -> Graph {
        let rate = self.rate() as f64;
        let at = |t: f64| (t * rate).round() as i64;
        let project = self.project.clone();
        // Soloing a bus silences what goes past it, soloing a track silences
        // the other tracks; either way sends keep feeding their buses.
        let solo = |kind: Kind| project.tracks.iter().any(|t| t.kind == kind && t.solo);
        let in_group = |t: &Track, f: fn(&Group) -> bool| project.group_of(t).is_some_and(f);
        let (track_solo, bus_solo) = (solo(Kind::Audio) || project.groups.iter().any(|g| g.solo), solo(Kind::Bus));
        let bus_ids: Vec<u64> = project.buses().map(|b| b.id).collect();
        // Tracks that steer effects elsewhere.
        let mut keys: Vec<u64> = project.slots().filter_map(|s| s.key).filter(|k| project.tracks.iter().any(|t| t.id == *k && t.kind == Kind::Audio)).collect();
        keys.sort();
        keys.dedup();
        let mut buses = vec![];
        for b
 in project.buses() {
            let silent = b.mute || bus_solo && !b.solo;
            let gain = if silent { 0.0 } else { db_to_gain(b.volume_db) };
            let state = if export { StripState::new() } else { self.strip(b.id) };
            let fx = self.live_fx(&b.plugins, &b.lanes, &keys, export);
            let mut bus = GBus::new(gain, b.pan, fx, state);
            bus.moves = self.moves(b, silent);
            buses.push(bus);
        }
        let bus_index = |id: u64| bus_ids.iter().position(|b| *b == id);
        let mut tracks = vec![];
        for t in project.tracks.iter().filter(|t| t.kind == Kind::Audio) {
            // Muted clips, those of frozen tracks and takes are drawn, though they are not played.
            for c in t.clips.iter().chain(t.takes.iter().filter(|_| t.show_takes)).filter(|_| !export) {
                self.source(&c.source);
            }
            let mut clips = vec![];
            // A live input still needs the effects.
            let frozen = t.frozen.as_ref().filter(|_| !t.monitor).map(|f| self.source(&f.path)).filter(|s| !matches!(s, Source::Failed));
            let frozen = frozen.map(|s| if let Source::Ready(s) = s { Some(s.clone()) } else { None });
            if let Some(Some(source)) = &frozen {
                let len = source.channels.first().map_or(0, |c| c.len()) as i64;
                clips.push(GClip { source: source.clone(), start: 0, len, shift: 0, fade_in: 0, fade_out: 0, gain: 1.0 });
            }
            for c in t.clips.iter().filter(|c| !c.muted && frozen.is_none()) {
                if let Some(source) = self.sound(c) {
                    clips.push(placed(c, source, rate));
                }
            }
            let soloed = t.solo || in_group(t, |g| g.solo);
            let silent = t.mute || in_group(t, |g| g.mute) || track_solo && !soloed;
            let level = project.group_of(t).map_or(1.0, |g| db_to_gain(g.volume_db));
            let mut moves = self.moves(t, silent);
            moves.scale = level;
            tracks.push(GTrack {
                id: t.id,
                moves,
                key: keys.iter().position(|k| *k == t.id),
                clips,
                armed: t.armed,
                input: t.input,
                monitor: t.monitor && !export,
                trim: if frozen.is_some() { 1.0 } else { db_to_gain(t.gain_db) },
                gain: if silent { 0.0 } else { db_to_gain(t.volume_db) * level },
                pan: t.pan,
                fx: if frozen.is_some() { vec![] } else { self.live_fx(&t.plugins, &t.lanes, &keys, export) },
                // Exporting must not disturb the state used for playback.
                state: if export { StripState::new() } else { self.strip(t.id) },
                out: match t.output.and_then(bus_index) {
                    Some(b) => Out::Bus(b),
                    None if bus_solo && !soloed => Out::Nowhere,
                    None => Out::Master,
                },
                sends: t.sends.iter().filter_map(|s| Some((bus_index(s.to)?, db_to_gain(s.db)))).take(MAX_SENDS).collect(),
            });
        }
        // Whoever steers has to be heard before who is steered.
        let steers = |t: &GTrack| project.tracks.iter().any(|o| o.id != t.id && o.plugins.iter().any(|s| s.key == Some(t.id)));
        let steered = |t: &GTrack| t.fx.iter().any(|f| f.key.is_some());
        tracks.sort_by_key(|t| match (steers(t), steered(t)) {
            (true, false) => 0,
            (true, true) => 1,
            _ => 2,
        });
        let looping = project.looping
 && project.loop_end - project.loop_start > 0.05 && !export;
        Graph {
            tracks,
            buses,
            dry: if export { StripState::new() } else { self.dry.clone() },
            master_fx: self.live_fx(&project.master_plugins, &[], &keys, export),
            keys: keys.iter().map(|_| key_buffer()).collect(),
            loudness: (!export).then(|| self.loudness.clone()),
            master_gain: db_to_gain(project.master_db),
            master: if export { StripState::new() } else { self.master.clone() },
            metronome: project.metronome && !export,
            tempo: project.tempo_map(),
            beats_per_bar: project.beats_per_bar,
            loop_range: looping.then(|| (at(project.loop_start), at(project.loop_end))),
        }
    }

    // ---- Export ----

    /// Writes the mix, or each track to a file of its own next to `path`.
    pub fn start_export(&mut self, path: PathBuf, options: ExportOptions) {
        let Some((rate, total)) = self.prepare_render(2.0) else { return };
        let mut jobs = vec![];
        if options.stems {
            for (i, (graph, name)) in self.stem_graphs().into_iter().enumerate() {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let name = format!("{stem} - {:02} {}.{}", i + 1, safe_name(&name), options.format.extension());
                jobs.push((graph, path.with_file_name(name)));
            }
        } else {
            // Everything is written beside the target, which must not be the source.
            let video = self.project.video.as_ref().filter(|_| options.format == Format::Mp4);
            if video.is_some_and(|v| std::path::absolute(&v.path).ok() == std::path::absolute(&path).ok()) {
                self.messages.push(tr("Choose another name: this is the video of the project.").into());
                self.open_audio();
                return;
            }
            jobs.push((self.build_graph(true), path.clone()));
        }
        let shown = if options.stems { path.parent().unwrap_or(&path).to_path_buf() } else { path };
        self.run_render(jobs, rate, total, options, shown, None);
    }

    /// Frees the plugins from the speakers. Returns the sample rate and length.
    fn prepare_render(&mut self, tail: f64) -> Option<(u32, i64)> {
        self.stop();
        let has_plugins = self.project.slots().next().is_some();
        // Leave room for reverb and delay tails.
        let seconds = self.project.end() + if has_plugins { tail } else { 0.0 };
        let rate = self.rate();
        let total = (seconds * rate as f64).round() as i64;
        if self.project.end() <= 0.0 || total <= 0 {
            self.messages.push(tr("The project is empty.").into());
            return None;
        }
        if self.importing() {
            self.messages.push(tr("Files are still loading. Try again in a moment.").into());
            return None;
        }
        // Plugins cannot serve the speakers and the export at once.
        self.audio = None;
        // `rate()` has no device to ask now, so set the plugins up explicitly.
        for p in self.plugins.values() {
            if let Ok(v) = &p.live {
                let _ = v.activate(rate as f64, true);
            }
        }
        Some((rate, total))
    }

    fn run_render(&mut self, jobs: Vec<(Graph, PathBuf)>, rate: u32, total: i64, options: ExportOptions, path: PathBuf, freeze: Option<(u64, u64)>) {
        let progress = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = unbounded();
        let (p, c, wake) = (progress.clone(), cancel.clone(), self.repaint.clone());
        let video = self.project.video.clone();
        let timed = self.project.lyrics.iter().any(|l| l.time.is_some());
        let words = (options.lyrics && timed).then(|| Words { lines: self.project.lyrics.clone(), font: self.config.font.clone() });
        std::thread::spawn(move || {
            let count = jobs.len();
            let mut loudest = Ok(0f32);
            for (i, (graph, file)) in jobs.into_iter().enumerate() {
                let share = |part: f64| p.store(((i as f64 + part) / count as f64).to_bits(), Relaxed);
                let r = export_file(graph, rate, total, &file, &options, video.as_ref(), words.as_ref(), &share, &c);
                if r.is_err() || c.load(Relaxed) {
                    let _ = std::fs::remove_file(&file);
                }
                loudest = r.and_then(|r| loudest.map(|l| r.max(l)));
                if loudest.is_err() || c.load(Relaxed) {
                    break;
                }
            }
            let _ = tx.send(loudest);
            wake();
        });
        self.export = Some(Export { progress, cancel, result, path, freeze, mastering: None });
    }

    /// Finds the settings that make the mix sound finished, close to another
    /// song if one is given. `loudness` in LUFS, or none to take that of the song.
    pub fn master(&mut self, reference: Option<PathBuf>, loudness: Option<f32>) {
        let Some((rate, total)) = self.prepare_render(0.0) else { return };
        // What an earlier run has put there must not be mastered once more.
        let present = self.project.master_plugins.clone();
        let ours = self.project.mastering.clone();
        self.project.master_plugins.retain(|s| !ours.contains(&s.uid));
        let mut graph = self.build_graph(true);
        self.project.master_plugins = present;
        graph.master_gain = 1.0;
        let fader = self.project.master_db;
        let progress = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, result) = unbounded();
        let (found, plan) = unbounded();
        let (p, c, wake) = (progress.clone(), cancel.clone(), self.repaint.clone());
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("taperoom-master-{}-{}.wav", std::process::id(), NUMBER.fetch_add(1, Relaxed)));
        let file = path.clone();
        std::thread::spawn(move || {
            let share = |part: f64| p.store(part.to_bits(), Relaxed);
            let work = || -> Result<f32> {
                let peak = render(graph, rate, total, &file, &|x| share(x * 0.5), &c)?;
                if c.load(Relaxed) {
                    return Ok(0.0);
                }
                let mix = media::load_audio(&file, rate)?;
                let wanted = match &reference {
                    Some(r) => {
                        let song = media::load_audio(r, rate)?;
                        let (l, r) = (&song.channels[0], song.channels.last().unwrap());
                        master::Picture::of(l, r, rate).context(tr("There is nothing to hear in that song."))?
                    }
                    None => master::Picture::usual(),
                };
                share(0.6);
                let (l, r) = (mix.channels[0].clone(), mix.channels.last().unwrap().clone());
                drop(mix);
                let go_on = |x: f64| {
                    share(0.6 + 0.4 * x);
                    !c.load(Relaxed)
                };
                // Louder than this only squashes a mix.
                let aim = loudness.unwrap_or(wanted.loudness.clamp(-24.0, -7.0));
                if let Some(plan) = master::plan(l, r, rate, &wanted, reference.is_some(), aim, fader, &go_on) {
                    let _ = found.send(plan);
                }
                Ok(peak)
            };
            let done = work();
            let _ = std::fs::remove_file(&file);
            let _ = tx.send(done);
            wake();
        });
        self.export = Some(Export { progress, cancel, result, path, freeze: None, mastering: Some(plan) });
    }

    fn finish_mix(&mut self, plan: master::Plan) {
        self.unmaster();
        let effects = [(fx::Kind::Eq, Some(plan.eq)), (fx::Kind::Compressor, plan.compressor), (fx::Kind::Limiter, Some(plan.limiter))];
        for (kind, params) in effects {
            let Some(params) = params else { continue };
            let uid = self.add_builtin(Chain::Master, kind);
            self.project.master_plugins.last_mut().unwrap().params = params;
            self.project.mastering.push(uid);
        }
        self.mastered = Some((plan.before, plan.after));
        self.messages.push(tr("The mix is mastered. The effects are on the master.").into());
    }

    /// Takes the effects off that were set to finish the mix.
    pub fn unmaster(&mut self) {
        let ours = std::mem::take(&mut self.project.mastering);
        self.project.master_plugins.retain(|s| !ours.contains(&s.uid));
        self.mastered = None;
    }

    /// Lets new tracks sing along with the chosen clips.
    pub fn add_harmony(&mut self, chosen: &[u64], parts: &[Part], key: stretch::Key) {
        let leads: Vec<(u64, Vec<Clip>)> = self.project.tracks.iter().map(|t| (t.id, t.clips.iter().filter(|c| !c.muted && chosen.contains(&c.id)).cloned().collect())).collect();
        for (lead, clips) in leads.into_iter().filter(|(_, c): &(u64, Vec<Clip>)| !c.is_empty()) {
            let mut sung = vec![];
            for c in clips {
                let Some(heard) = self.voice(&c.source) else { return };
                // A little more than is heard, for when its ends are dragged.
                let (from, to) = (c.offset * c.speed - 1.0, (c.offset + c.len) * c.speed + 1.0);
                let mut notes = notes::with_changes(&heard.1, &c.notes);
                notes.retain(|n| n.to > from && n.from < to);
                sung.push((c, notes));
            }
            // Each is put right below the lead, so the lowest comes first.
            for (i, part) in parts.iter().enumerate().rev() {
                let Some(id) = self.duplicate_track(lead) else { return };
                let clips = sung.iter().map(|(c, notes)| Clip {
                    id: self.project.new_id(),
                    // No two singers begin at the very same moment.
                    start: c.start + 0.012 * (i + 1) as f64,
                    notes: part.sing(notes, c.pitch, key),
                    ..c.clone()
                }).collect();
                let Some(t) = self.project.track_mut(id) else { return };
                let name = self::name_of_part(&t.name, *part);
                (t.name, t.clips, t.takes, t.lanes) = (name, clips, vec![], vec![]);
                (t.show_takes, t.show_lanes, t.monitor, t.solo, t.mute) = (false, false, false, false, false);
                t.volume_db = (t.volume_db - 8.0).max(-60.0);
                t.pan = if i % 2 == 0 { -0.35 } else { 0.35 };
            }
        }
        self.load_plugins();
    }

    /// Writes what a track sounds like after its effects to a file and plays
    /// that instead, which costs hardly any computing power.
    pub fn freeze(&mut self, id: u64) {
        let Some(t) = self.project.tracks.iter().find(|t| t.id == id) else { return };
        if t.clips.is_empty() {
            self.messages.push(tr("There is nothing on this track to freeze.").into());
            return;
        }
        let imprint = self.project.imprint(t);
        let name = safe_name(&t.name);
        let dir = self.recordings_dir().join("Frozen");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.messages.push(format!("{}: {e}", dir.display()));
            return;
        }
        let Some((rate, total)) = self.prepare_render(5.0) else { return };
        let mut g = self.build_graph(true);
        only(&mut g, id);
        for t in g.tracks.iter_mut().filter(|t| t.id == id) {
            // Volume, pan and sends stay in the hands of the mixer.
            (t.gain, t.pan, t.moves, t.out, t.sends) = (1.0, 0.0, Moves::default(), Out::Master, vec![]);
        }
        let path = free_path(&dir, &name);
        let options = ExportOptions { format: Format::Wav(Depth::Float32), stems: false, loudness: None, lyrics: false };
        self.run_render(vec![(g, path.clone())], rate, total, options, path, Some((id, imprint)));
    }

    /// Turns the chosen clips of each track into one, with their fades, volume,
    /// key and notes in it. Muted ones are left as they are.
    pub fn merge_clips(&mut self, chosen: &[u64]) {
        let mut jobs = vec![];
        for t in &self.project.tracks {
            let mut was: Vec<Clip> = t.clips.iter().filter(|c| !c.muted && chosen.contains(&c.id)).cloned().collect();
            was.sort_by(|a, b| a.start.total_cmp(&b.start));
            if was.len() > 1 {
                jobs.push((t.id, was));
            }
        }
        let dir = self.recordings_dir().join("Merged");
        for (track, was) in jobs {
            let rate = self.rate();
            let mut parts = vec![];
            for c in &was {
                match self.sound(c) {
                    Some(s) if !self.being_made(c) => parts.push(placed(c, s, rate as f64)),
                    _ => {
                        self.messages.push(tr("Files are still loading. Try again in a moment.").into());
                        return;
                    }
                }
            }
            let (start, end) = (parts[0].start, parts.iter().map(|p| p.start + p.len).max().unwrap());
            let (dir, name) = (dir.clone(), safe_name(&was[0].name));
            let (tx, wake) = (self.done_tx.clone(), self.repaint.clone());
            std::thread::spawn(move || {
                let channels = merged(&parts, start, (end - start) as usize);
                let made = write_new(&dir, &name, &channels, rate);
                let (path, result) = match made {
                    Ok(path) => (path, Ok(AudioSource::new(channels, rate))),
                    Err(e) => (dir, Err(e)),
                };
                let _ = tx.send(Done::Merged { track, was, path, result });
                wake();
            });
        }
    }

    /// Lets an add-on take the voice out of a clip. This goes on in the background.
    pub fn split_voice(&mut self, id: u64, addon: PathBuf, best: bool) {
        let Some(clip) = self.project.clip_mut(id).cloned().filter(|_| self.split.is_none()) else { return };
        let dir = self.recordings_dir().join("Separated");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.messages.push(format!("{}: {e}", dir.display()));
            return;
        }
        let name = safe_name(&clip.name);
        let [voice, music] = ["Voice", "Music"].map(|part| free_path(&dir, &format!("{name} - {part}")));
        let order = stems::Order {
            addon,
            song: clip.source.clone(),
            from: clip.offset * clip.speed,
            to: (clip.offset + clip.len) * clip.speed,
            best,
            voice: voice.clone(),
            music: music.clone(),
        };
        let tx = self.done_tx.clone();
        self.split = Some(stems::Job::start(order, self.repaint.clone(), move |result| {
            let _ = tx.send(Done::Split { clip, voice, music, result });
        }));
    }

    fn finish_split(&mut self, was: Clip, voice: PathBuf, music: PathBuf, result: Option<Result<()>>) {
        self.split = None;
        match result {
            None => return,
            Some(Err(e)) => {
                self.messages.push(format!("{}: {e:#}", tr("The voice could not be separated")));
                return;
            }
            Some(Ok(())) => {}
        }
        // It may have been moved, trimmed or put on another track in the meantime.
        let track = self.project.tracks.iter().find(|t| t.clips.iter().any(|c| c.id == was.id)).map(|t| t.id);
        let now = self.project.clip_mut(was.id).filter(|c| c.source == was.source && c.speed == was.speed).cloned();
        let (Some(track), Some(now)) = (track, now) else {
            let _ = std::fs::remove_file(&voice);
            let _ = std::fs::remove_file(&music);
            self.messages.push(tr("The clip was changed, so its voice was not separated.").into());
            return;
        };
        // Each is put right below the song, so the last comes first.
        for (path, name) in [(music, tr("Music - {}")), (voice, tr("Voice - {}"))] {
            let Some(id) = self.duplicate_track(track) else { return };
            let clip = Clip { id: self.project.new_id(), source: path, offset: now.offset - was.offset, notes: vec![], ..now.clone() };
            let Some(t) = self.project.track_mut(id) else { return };
            t.name = name.replacen("{}", &t.name, 1);
            // Its effects and volume stay, so both together sound like the song.
            (t.clips, t.takes, t.show_takes, t.monitor) = (vec![clip], vec![], false, false);
        }
        if let Some(c) = self.project.clip_mut(was.id) {
            c.muted = true;
        }
        self.load_plugins();
        self.messages.push(tr("The voice and the music are on tracks of their own.").into());
    }

    fn finish_merge(&mut self, track: u64, was: Vec<Clip>, path: PathBuf, result: Result<AudioSource>) {
        let sound = match result {
            Ok(s) => s,
            Err(e) => {
                self.messages.push(format!("{}: {e:#}", path.display()));
                return;
            }
        };
        let end = was.iter().map(Clip::end).fold(0.0, f64::max);
        let Some(t) = self.project.track_mut(track).filter(|t| was.iter().all(|c| t.clips.contains(c))) else {
            // They were edited in the meantime.
            let _ = std::fs::remove_file(&path);
            self.messages.push(tr("The clips were changed, so they were not merged.").into());
            return;
        };
        t.clips.retain(|c| !was.contains(c));
        let first = &was[0];
        // The first one keeps its number, and so stays selected.
        t.clips.push(Clip {
            id: first.id,
            name: first.name.clone(),
            source: path.clone(),
            start: first.start,
            offset: 0.0,
            len: end - first.start,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            muted: false,
            pitch: 0.0,
            speed: 1.0,
            notes: vec![],
        });
        if sound.rate == self.rate() {
            self.sources.insert(path, Source::Ready(Arc::new(sound)));
        }
        self.sent = None;
    }

    /// A frozen track that was edited plays its clips and effects again.
    fn thaw_changed(&mut self) {
        if self.sent.as_ref() == Some(&self.project) || self.export.is_some() {
            return;
        }
        let stale = |t: &&Track| t.frozen.as_ref().is_some_and(|f| f.imprint != self.project.imprint(t));
        for id in self.project.tracks.iter().filter(stale).map(|t| t.id).collect::<Vec<_>>() {
            let t = self.project.track_mut(id).unwrap();
            t.frozen = None;
            let text = trf("{} was changed, so it is no longer frozen.", &[&t.name]);
            self.messages.push(text);
        }
    }

    /// For every audio track, a graph with only its sound in it: with its own
    /// effects and sends, but without those of the master.
    fn stem_graphs(&mut self) -> Vec<(Graph, String)> {
        let tracks: Vec<(u64, String)> = self.project.tracks.iter().filter(|t| t.kind == Kind::Audio && !t.mute && !t.clips.is_empty()).map(|t| (t.id, t.name.clone())).collect();
        let mut graphs = vec![];
        for (id, name) in tracks {
            let mut g = self.build_graph(true);
            only(&mut g, id);
            graphs.push((g, name));
        }
        graphs
    }

    /// Peak of the mix with the same sound on every track.
    #[cfg(test)]
    pub fn mix_peak(&mut self, sound: Vec<f32>) -> f32 {
        let len = sound.len() as f64 / 48000.0;
        self.sources.insert("sound".into(), Source::Ready(crate::engine::tests::source(vec![sound])));
        for i in 0..self.project.tracks.len() {
            if self.project.tracks[i].kind == Kind::Audio {
                let id = self.project.new_id();
                let (name, source) = ("sound".into(), "sound".into());
                let clip = Clip { id, name, source, start: 0.0, offset: 0.0, len, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, muted: false, pitch: 0.0, speed: 1.0, notes: vec![] };
                self.project.tracks[i].clips = vec![clip];
            }
        }
        // Tests run side by side, each with a file of its own.
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("taperoom-mix-{}-{}.wav", std::process::id(), NUMBER.fetch_add(1, Relaxed)));
        let graph = self.build_graph(true);
        let peak = render(graph, 48000, (len * 48000.0) as i64, &path, &|_| (), &AtomicBool::new(false)).unwrap();
        std::fs::remove_file(&path).unwrap();
        peak
    }

    fn poll_export(&mut self) {
        let Some(export) = &self.export else { return };
        let Ok(result) = export.result.try_recv() else { return };
        let mut export = self.export.take().unwrap();
        if let Some(plan) = export.mastering.take() {
            match result {
                _ if export.cancel.load(Relaxed) => {}
                Err(e) => self.messages.push(format!("{e:#}")),
                Ok(_) => match plan.try_recv() {
                    Ok(p) => self.finish_mix(p),
                    Err(_) => self.messages.push(tr("There is nothing to hear in this project.").into()),
                },
            }
            self.after_render();
            return;
        }
        let frozen = export.freeze.filter(|_| result.is_ok() && !export.cancel.load(Relaxed));
        if let Some((id, imprint)) = frozen
            && let Some(t) = self.project.track_mut(id)
        {
            t.frozen = Some(Frozen { path: export.path.clone(), imprint });
        }
        self.messages.push(match result {
            Ok(_) if frozen.is_some() => tr("The track is frozen. Editing it takes that back.").into(),

            Err(e) => format!("{}: {e:#}", tr("Export failed")),
            Ok(_) if export.cancel.load(Relaxed) => tr("Export cancelled.").into(),
            Ok(peak) if peak > 1.0 => trf(
                "Exported to {}, but the mix is {} dB too loud and may distort. Lower the master and export again.",
                &[&export.path.display(), &format!("{:.1}", gain_to_db(peak))],
            ),
            Ok(_) => trf("Exported to {}", &[&export.path.display()]),
        });
        self.after_render();
    }

    /// Gives the plugins back to the speakers.
    fn after_render(&mut self) {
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
        self.project != self.saved || self.restored || self.recording.is_some() || vst3_host::EDITED.load(Relaxed)
    }

    /// Puts the present settings of the plugins into a copy of the project.
    fn collect_states(&self, project: &mut Project) {
        for slot in project.slots_mut() {
            if let Some(Plugin { live: Ok(v), .. }) = self.plugins.get(&slot.uid) {
                (slot.component_state, slot.controller_state) = v.state();
            }
        }
    }

    pub fn save(&mut self, path: PathBuf) -> bool {
        let mut copy = self.project.clone();
        self.collect_states(&mut copy);
        match copy.save(&path) {
            Ok(()) => {
                self.saved = self.project.clone();
                self.restored = false;
                self.recovery.clear();
                self.backed_up = None;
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

    /// Remembers what part of the timeline is seen. This is kept apart from the
    /// project, so that looking closer is neither an undo step nor a change to save.
    pub fn keep_look(&mut self, look: Look) {
        let Some(path) = self.path.as_deref().and_then(|p| std::path::absolute(p).ok()) else { return };
        let list = &mut self.config.places;
        if list.first().is_none_or(|(p, l)| *p != path || *l != look) {
            list.retain(|(p, _)| *p != path);
            list.insert(0, (path, look));
            list.truncate(200);
        }
    }

    pub fn kept_look(&self) -> Option<Look> {
        let path = std::path::absolute(self.path.as_deref()?).ok()?;
        self.config.places.iter().find(|(p, _)| *p == path).map(|(_, l)| *l)
    }

    pub fn replace_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.stop();
        self.imports.clear();
        self.sources.clear();
        self.toned.clear();
        self.voices.clear();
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
        self.recovery.clear();
        self.backed_up = None;
        self.restored = false;
        self.committed = project.clone();
        self.saved = project.clone();
        self.project = project;
        self.path = path;
        self.load_plugins();
        vst3_host::EDITED.store(false, Relaxed);
        self.seek(0.0);
    }

    // ---- Recovery ----

    /// Copies unsaved work to the recovery file from time to time.
    fn back_up(&mut self) {
        if Instant::now() < self.backup_due {
            return;
        }
        self.backup_due = Instant::now() + BACKUP;
        if !self.unsaved() {
            if self.backed_up.take().is_some() {
                self.recovery.clear();
            }
        } else if self.backed_up.as_ref() != Some(&self.project) || self.recording.is_some() || vst3_host::EDITED.load(Relaxed) {
            self.write_backup();
        }
    }

    fn write_backup(&mut self) -> std::thread::JoinHandle<()> {
        let mut project = self.project.clone();
        // Asking a plugin for its state can take a moment, which a singer would hear.
        if !self.playing() {
            self.collect_states(&mut project);
        }
        let mut takes = vec![];
        if let Some(rec) = &self.recording {
            let i = &rec.info;
            let start = i.start.load(Relaxed);
            for ((track, _), path) in rec.tracks.iter().zip(&rec.files).filter(|_| start != i64::MIN) {
                takes.push(Unfinished { track: *track, path: path.clone(), rate: i.rate, start, latency: i.latency, region: i.region, looped: i.looped });
            }
        }
        self.backed_up = Some(self.project.clone());
        self.recovery.write(recovery::Copy { path: self.path.clone(), project, takes })
    }

    /// Opens work that was left behind, with what had been recorded until then.
    pub fn restore(&mut self, left: &Leftover) {
        let recovery::Copy { path, project, takes } = left.copy.clone();
        self.replace_project(project, path);
        for t in takes {
            let Ok(frames) = hound::WavReader::open(&t.path).map(|r| r.duration() as u64) else { continue };
            let info = TakeInfo { start: Arc::new(AtomicI64::new(t.start)), overflow: Arc::default(), rate: t.rate, latency: t.latency, peak: 1.0, region: t.region, looped: t.looped };
            self.finish_take(t.track, t.path, Ok(frames), info);
        }
        self.restored = true;
        // The new copy has to be there before the old one goes.
        let _ = self.write_backup().join();
        left.remove();
    }

    /// Releases the device and ends the process. Plugins get no chance to run
    /// their exit code, which is where several of them crash.
    pub fn shut_down(&mut self) -> ! {
        self.save_config();
        self.recovery.clear();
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
        self.back_up();
        self.punch_out();
        let playing = self.playing();
        // Every time through the song is measured on its own.
        if playing && !self.was_playing {
            self.heard.clear();
        }
        self.was_playing = playing;
        self.told_to_stop &= playing;
        self.loudness.parts.try_iter().for_each(|p| self.heard.add(p));
        self.write_automation();
        self.project.settle_lanes();
        self.project.settle_groups();
        self.thaw_changed();
        if !self.hold && std::mem::take(&mut self.held_back) {
            self.sent = None;
        }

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
                Done::Tone(key, from, made) => {
                    // The original may have been read again at another rate.
                    if matches!(self.sources.get(&key.0), Some(Source::Ready(s)) if Arc::ptr_eq(s, &from)) {
                        self.toned.insert(key, Source::Ready(Arc::new(made)));
                        let used: HashSet<_> = self.project.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| Some((c.source.clone(), c.tone()?))).collect();
                        self.toned.retain(|k, s| used.contains(k) || matches!(s, Source::Loading));
                        self.sent = None;
                    }
                }
                Done::Heard(path, from, heard) => {
                    if matches!(self.sources.get(&path), Some(Source::Ready(s)) if Arc::ptr_eq(s, &from)) {
                        self.voices.insert(path, Some(heard));
                    } else {
                        self.voices.remove(&path);
                    }
                }
                Done::Key(_, None) => self.messages.push(tr("No clear key was found.").into()),
                Done::Key(tune, Some(key)) => {
                    self.key = Some(key);
                    if let Some(slot) = self.project.slots_mut().find(|s| Some(s.uid) == tune) {
                        let scale = if key.minor { 2.0 } else { 1.0 };
                        slot.params[..2].copy_from_slice(&[key.note as f32, scale]);
                        self.messages.push(trf("The key is {}. Vocal Tune is set to it.", &[&key.name()]));
                    } else {
                        self.messages.push(trf("The key is {}", &[&key.name()]));
                    }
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
                Done::Split { clip, voice, music, result } => self.finish_split(clip, voice, music, result),
                Done::Merged { track, was, path, result } => self.finish_merge(track, was, path, result),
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
        if let Some(l) = self.link.as_mut().filter(|l| !l.told && l.state() == crate::applink::LinkState::Blocked) {
            l.told = true;
            let (what, help) = l.advice();
            self.messages.push(format!("{what} {help}"));
        }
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

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ExportOptions {
    pub format: Format,
    /// Every track in a file of its own.
    pub stems: bool,
    /// Loudness to bring the mix to, in LUFS.
    pub loudness: Option<f32>,
    /// Writes the lyrics on the pictures of a video.
    pub lyrics: bool,
}

/// The highest level of a mix that was brought to a loudness.
const CEILING: f32 = -1.0;

/// Renders the graph and writes it in the wanted format. Returns the peak.
#[allow(clippy::too_many_arguments)]
fn export_file(graph: Graph, rate: u32, total: i64, path: &Path, options: &ExportOptions, video: Option<&VideoClip>, words: Option<&Words>, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<f32> {
    let mix = path.with_extension("mix.tmp");
    let write = || -> Result<f32> {
        let mut peak = render(graph, rate, total, &mix, &|p| progress(p * 0.8), cancel)?;
        if let Some(target) = options.loudness.filter(|_| !options.stems && !cancel.load(Relaxed)) {
            peak = bring_to(&mix, target)?;
        }
        if options.format == Format::Mp4 {
            let v = video.context(tr("The project has no video"))?;
            if !cancel.load(Relaxed) {
                encode::video(&mix, &v.path, v.start, path, words, |t| {
                    progress(0.8 + 0.2 * t / v.len.max(0.1));
                    !cancel.load(Relaxed)
                })?;
            }
            return Ok(peak);
        }
        let mut done = 0;
        encode::convert(&mix, path, options.format, |_| {
            done += 1;
            if done % 65536 == 0 {
                progress(0.8 + 0.2 * done as f64 / total as f64);
            }
            !cancel.load(Relaxed)
        })?;
        Ok(peak)
    };
    let result = write();
    let _ = std::fs::remove_file(&mix);
    result
}

/// Leaves one track in a graph, past the master.
fn only(g: &mut Graph, id: u64) {
    for t in g.tracks.iter_mut().filter(|t| t.id != id) {
        (t.out, t.sends) = (Out::Nowhere, vec![]);
        // Those that steer effects have to be there, though unheard.
        if t.key.is_none() {
            (t.clips, t.fx) = (vec![], vec![]);
        }
    }
    (g.master_fx, g.master_gain) = (vec![], 1.0);
}

/// Raises or lowers a rendered mix to a loudness. Peaks that would get too
/// high are held down by a limiter. Returns the new peak.
fn bring_to(mix: &Path, target: f32) -> Result<f32> {
    let mut reader = hound::WavReader::open(mix)?;
    let spec = reader.spec();
    let rate = spec.sample_rate as f64;
    let (mut meter, mut heard) = (loudness::Meter::new(rate), History::default());
    let mut samples = reader.samples::<f32>();
    while let (Some(l), Some(r)) = (samples.next(), samples.next()) {
        meter.push([l?, r?]).into_iter().for_each(|p| heard.add(p));
    }
    let now = heard.integrated();
    if now <= loudness::SILENT {
        return Ok(0.0);
    }
    let after = mix.with_extension("level.tmp");
    let mut boost = target - now;
    let mut peak = 0.0;
    // Holding down peaks takes away some loudness, which the next round adds.
    for _ in 0..4 {
        let heard;
        (peak, heard) = limited(mix, &after, db_to_gain(boost.clamp(-40.0, 40.0)))?;
        let missing = target - heard;
        if missing.abs() < 0.15 {
            break;
        }
        boost += missing;
    }
    std::fs::rename(&after, mix)?;
    Ok(peak)
}

/// Writes a mix again at another level and below the ceiling. Returns its peak
/// and its loudness.
fn limited(mix: &Path, after: &Path, gain: f32) -> Result<(f32, f32)> {
    let limiter = Builtin::new(fx::Kind::Limiter);
    limiter.set(&[0.0, CEILING, 120.0]);
    let mut reader = hound::WavReader::open(mix)?;
    let spec = reader.spec();
    let rate = spec.sample_rate as f64;
    let (mut meter, mut heard) = (loudness::Meter::new(rate), History::default());
    let mut writer = hound::WavWriter::create(after, spec)?;
    let mut samples = reader.samples::<f32>();
    let ctx = FxContext { playing: true, recording: false, pos: 0, rate, beat: 0.0, bpm: 120.0, beats_per_bar: 4 };
    let (mut peak, mut skip, mut ended) = (0f32, limiter.latency(), false);
    while !ended {
        let (mut l, mut r) = (vec![0.0; 4096], vec![0.0; 4096]);
        let mut n = 0;
        while n < l.len() {
            let (Some(a), Some(b)) = (samples.next(), samples.next()) else {
                // The end is still inside the limiter.
                n = (n + limiter.latency()).min(l.len());
                ended = true;
                break;
            };
            (l[n], r[n]) = (a? * gain, b? * gain);
            n += 1;
        }
        limiter.process(&mut l[..n], &mut r[..n], &ctx);
        for (l, r) in l[..n].iter().zip(&r[..n]).skip(skip) {
            meter.push([*l, *r]).into_iter().for_each(|p| heard.add(p));
            for s in [*l, *r] {
                peak = peak.max(s.abs());
                writer.write_sample(s)?;
            }
        }
        skip = skip.saturating_sub(n);
    }
    writer.finalize()?;
    Ok((peak, heard.integrated()))
}

fn curve(lane: &Lane, rate: f64) -> Curve {
    Curve(lane.points.iter().map(|p| ((p.time * rate).round() as i64, p.value)).collect())
}

/// Renders the graph to a 32-bit float WAV file as fast as possible. Returns
/// the highest peak.
fn render(graph: Graph, rate: u32, total: i64, path: &Path, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<f32> {
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut file = hound::WavWriter::create(path, spec).with_context(|| trf("Cannot write {}", &[&path.display()]))?;
    // Plugin latency would shift the whole mix, so that much is discarded.
    let mut skip = graph.latency();
    let (mut processor, engine) = Processor::new(rate as f64, Arc::default());
    let (mut l, mut r) = (vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]);
    let _ = engine.cmd.send(Cmd::Graph(Box::new(graph)));
    // A second of silence first: faders are in place when the music starts, and
    // plugins that rendered another track before have faded away.
    for _ in 0..rate as usize / MAX_BLOCK {
        processor.process(&[], MAX_BLOCK, &mut l, &mut r);
    }
    let _ = engine.cmd.send(Cmd::Play { count_in: 0 });
    let (mut written, mut peak) = (0, 0f32);
    while written < total && !cancel.load(Relaxed) {
        processor.process(&[], MAX_BLOCK, &mut l, &mut r);
        for (l, r) in l.iter().zip(&r).skip(skip).take((total - written) as usize) {
            for s in [*l, *r] {
                peak = peak.max(s.abs());
                file.write_sample(s)?;
            }
            written += 1;
        }
        skip = skip.saturating_sub(MAX_BLOCK);
        progress(written as f64 / total as f64);
    }
    file.finalize()?;
    Ok(peak)
}

fn name_of_part(lead: &str, part: Part) -> String {
    format!("{} - {lead}", part.name())
}

fn timestamp
() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

pub fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_control() || r#"<>:"/|?*"#.contains(c) { '_' } else { c }).take(80).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "Track".into() } else { s.into() }
}

/// A clip as the engine plays it.
fn placed(c: &Clip, source: Arc<AudioSource>, rate: f64) -> GClip {
    let at = |t: f64| (t * rate).round() as i64;
    // Both ends are rounded on their own so that the halves of a split clip
    // meet without a gap.
    let (start, end) = (at(c.start), at(c.end()));
    GClip { source, start, len: end - start, shift: at(c.offset - c.start), fade_in: at(c.fade_in), fade_out: at(c.fade_out), gain: db_to_gain(c.gain_db) }
}

/// Writes sound to a new file in a folder that may not exist yet.
fn write_new(dir: &Path, name: &str, channels: &[Vec<f32>], rate: u32) -> Result<PathBuf> {
    // Several threads may look for a free name at once.
    static ONE: Mutex<()> = Mutex::new(());
    let spec = hound::WavSpec { channels: channels.len() as u16, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    std::fs::create_dir_all(dir)?;
    let (path, mut file) = {
        let _one = ONE.lock();
        let path = free_path(dir, name);
        let file = hound::WavWriter::create(&path, spec)?;
        (path, file)
    };
    let mut write = || -> Result<()> {
        for i in 0..channels[0].len() {
            for c in channels {
                file.write_sample(c[i])?;
            }
        }
        Ok(file.flush()?)
    };
    if let Err(e) = write() {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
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
        let peak = render(g, 48000, 6000, &path, &|_| (), &AtomicBool::new(false)).unwrap();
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
        let take = TakeInfo { start: Arc::default(), overflow: Arc::default(), rate: 48000, latency: 0, peak: 0.0, region: (0, i64::MAX), looped: None };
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
        assert_eq!(safe_name("Giọng: chính/phụ?"), "Giọng_ chính_phụ_");
        assert_eq!(safe_name(" .. "), "Track");
    }

    #[test]
    fn recordings_are_cut_into_rounds() {
        let all = (0, i64::MAX);
        let p = |start, offset, len| Pass { start, offset, len };
        assert_eq!(passes(100, 1000, 40, None, all), [p(100, 40, 960)]);
        assert_eq!(passes(100, 30, 40, None, all), []);
        // Lead-in before the part, sound after it.
        assert_eq!(passes(100, 1000, 40, None, (300, 500)), [p(300, 240, 200)]);
        assert_eq!(passes(100, 140, 40, None, (300, 500)), []);
        // Three rounds, the last one unfinished.
        let round = Some((200, 500));
        assert_eq!(passes(100, 940, 40, round, (200, 500)), [p(200, 140, 300), p(200, 440, 300), p(200, 740, 200)]);
        // Started behind the loop, which is then never reached.
        assert_eq!(passes(600, 1000, 0, round, all), [p(600, 0, 1000)]);
    }

    #[test]
    fn work_survives_a_crash_even_while_recording() {
        let dir = std::env::temp_dir().join(format!("taperoom-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("voice.wav");
        let spec = hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut w = hound::WavWriter::create(&file, spec).unwrap();
        (0..96000).for_each(|_| w.write_sample(0.5f32).unwrap());
        w.finalize().unwrap();

        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.project.bpm = 77.0;
        let track = s.project.tracks[0].id;
        let start = Arc::new(AtomicI64::new(48000));
        let info = TakeInfo { start, overflow: Arc::default(), rate: 48000, latency: 480, peak: 0.0, region: (0, i64::MAX), looped: None };
        s.recording = Some(Recording { info, tracks: vec![(track, LivePeaks::default())], files: vec![file.clone()] });
        s.write_backup().join().unwrap();
        // The program is gone, and with it the hold on its file.
        s.recovery = Recovery::new();

        let left = recovery::leftovers().into_iter().find(|l| l.copy.project.bpm == 77.0).unwrap();
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.restore(&left);
        assert!(s.unsaved() && !left.file.exists());
        let clip = &s.project.tracks[0].clips[0];
        assert_eq!((clip.source.clone(), clip.start), (file, 1.0));
        assert!((clip.len - 1.99).abs() < 1e-6 && (clip.offset - 0.01).abs() < 1e-6);
        s.recovery.clear();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn muted_clips_are_read_too() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        let clip = |id, name: &str| Clip { id, name: name.into(), source: name.into(), start: 0.0, offset: 0.0, len: 1.0, fade_in: 0.0, fade_out: 0.0, gain_db: 0.0, muted: true, pitch: 0.0, speed: 1.0, notes: vec![] };
        s.project.tracks[0].clips = vec![clip(90, "muted")];
        s.project.tracks[0].takes = vec![clip(91, "hidden take")];
        let graph = s.build_graph(false);
        assert!(graph.tracks[0].clips.is_empty());
        assert!(s.sources.contains_key(Path::new("muted")) && !s.sources.contains_key(Path::new("hidden take")));
    }

    #[test]
    fn a_second_take_keeps_the_first() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        let track = s.project.tracks[0].id;
        let mut record = |name: &str, start: i64, frames: u64, looped| {
            let info = TakeInfo { start: Arc::new(AtomicI64::new(start)), overflow: Arc::default(), rate: 1000, latency: 0, peak: 1.0, region: (0, i64::MAX), looped };
            s.finish_take(track, name.into(), Ok(frames), info);
            s.project.tracks[0].clone()
        };
        let t = record("a", 0, 4000, None);
        assert_eq!((t.takes.len(), t.clips.len(), t.show_takes), (1, 1, false));
        // Goes round twice and is stopped soon after: the second round plays.
        let t = record("b", 1000, 4100, Some((1000, 3000)));
        assert_eq!((t.takes.len(), t.show_takes), (3, true));
        let playing: Vec<_> = t.clips.iter().map(|c| c.source.to_str().unwrap()).collect();
        assert_eq!(playing.iter().filter(|s| **s == "b").count(), 1);
        let b = t.clips.iter().find(|c| c.source.to_str() == Some("b")).unwrap();
        assert!((b.offset - b.start - 1.0).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn stems_hold_one_track_each() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.project.add_track();
        s.mix_peak(vec![0.25; 4800]);
        s.project.tracks[1].volume_db = -20.0;
        s.project.master_db = -40.0;
        let options = ExportOptions { format: Format::Flac(Depth::Int24), stems: true, loudness: None, lyrics: false };
        let dir = std::env::temp_dir().join(format!("taperoom-stems-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for ((g, name), level) in s.stem_graphs().into_iter().zip([0.25, 0.025]) {
            let path = dir.join(format!("{name}.flac"));
            let peak = export_file(g, 48000, 4800, &path, &options, None, None, &|_| (), &AtomicBool::new(false)).unwrap();
            assert!((peak - level).abs() < 0.001, "{name}: {peak}");
            assert!(media::load_audio(&path, 48000).unwrap().duration() > 0.09);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_mix_is_brought_to_a_loudness() {
        let path = std::env::temp_dir().join(format!("taperoom-loud-{}.wav", std::process::id()));
        for (level, target) in [(0.02f32, -14.0), (0.9, -20.0)] {
            let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
            let mut w = hound::WavWriter::create(&path, spec).unwrap();
            // Short clicks on a tone: far louder once raised than there is room for.
            for i in 0..48000 * 4 {
                let s = (i as f32 * 0.13).sin() * level;
                let s = if i % 24000 < 8 { s.signum() * level * 6.0 } else { s };
                (0..2).for_each(|_| w.write_sample(s).unwrap());
            }
            w.finalize().unwrap();
            let peak = bring_to(&path, target).unwrap();
            assert!(peak <= db_to_gain(CEILING) + 1e-4);
            let a = media::load_audio(&path, 48000).unwrap();
            assert_eq!(a.channels[0].len(), 48000 * 4);
            let (mut m, mut h) = (loudness::Meter::new(48000.0), History::default());
            for (l, r) in a.channels[0].iter().zip(&a.channels[1]) {
                m.push([*l, *r]).into_iter().for_each(|p| h.add(p));
            }
            assert!((h.integrated() - target).abs() < 0.5, "{} for {target}", h.integrated());
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_voice_ducks_the_music_wherever_it_is_in_the_list() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.project.add_track();
        let (music, voice) = (s.project.tracks[0].id, s.project.tracks[1].id);
        let uid = s.add_builtin(Chain::Track(music), fx::Kind::Compressor);
        s.project.tracks[1].volume_db = -30.0;
        let alone = s.mix_peak(vec![0.5; 48000]);
        let slot = s.project.slots_mut().find(|p| p.uid == uid).unwrap();
        (slot.key, slot.params) = (Some(voice), vec![-50.0, 20.0, 0.1, 50.0, 0.0, 0.0, 100.0]);
        let g = s.build_graph(true);
        assert_eq!(g.tracks.iter().map(|t| t.id).collect::<Vec<_>>(), [voice, music]);
        // The first instants are not ducked yet, so look at a faded-in tone.
        let ducked = s.mix_peak((0..48000).map(|i| 0.5 * (i as f32 / 24000.0).min(1.0)).collect());
        assert!(ducked < alone * 0.3, "{ducked} {alone}");
        s.project.remove_track(voice);
        assert!(s.project.slots().all(|p| p.key.is_none()));
    }

    #[test]
    fn clips_become_one_that_sounds_the_same() {
        let dir = std::env::temp_dir().join(format!("taperoom-merge-{}", std::process::id()));
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.path = Some(dir.join("song.taperoom"));
        s.mix_peak((0..96_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect());
        let c = s.project.tracks[0].clips[0].clone();
        let clip = |id, start, offset, len| Clip { id, start, offset, len, ..c.clone() };
        // Apart, over one another, and one that is muted.
        let loud = Clip { gain_db: 6.0, fade_out: 0.2, ..clip(103, 2.2, 0.5, 0.7) };
        s.project.tracks[0].clips = vec![loud, Clip { fade_in: 0.1, ..clip(101, 0.5, 0.1, 0.5) }, clip(102, 1.7, 1.0, 0.8), Clip { muted: true, ..clip(104, 4.0, 0.0, 1.0) }];
        let sounds = |s: &mut Session| merged(&s.build_graph(false).tracks[0].clips, 0, 4 * 48_000).remove(0);
        let wait = |s: &mut Session, len: usize| (0..500).any(|_| {
            s.update();
            std::thread::sleep(Duration::from_millis(10));
            s.project.tracks[0].clips.len() == len || !s.messages.is_empty()
        });
        let before = sounds(&mut s);
        let was = s.project.tracks[0].clips.clone();
        s.merge_clips(&[101, 102, 103, 104]);
        assert!(wait(&mut s, 2) && s.messages.is_empty(), "{:?}", s.messages);
        let one = s.project.tracks[0].clips[1].clone();
        assert_eq!((one.id, one.start, one.offset, s.project.tracks[0].clips[0].id), (101, 0.5, 0.0, 104));
        assert!((one.end() - 2.9).abs() < 1e-9 && one.source.starts_with(&dir));
        let after = sounds(&mut s);
        assert!(before.iter().any(|v| *v > 0.5) && before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 1e-6));
        // The file holds the same.
        let file = media::load_audio(&one.source, 48_000).unwrap();
        assert!(file.channels.len() == 1 && file.channels[0][..] == before[24_000..][..file.channels[0].len()]);

        // What was changed while the file was made stays as it is.
        s.project.tracks[0].clips = was;
        s.merge_clips(&[101, 102]);
        s.project.tracks[0].clips[1].len = 0.4;
        assert!(wait(&mut s, 0));
        assert_eq!((s.project.tracks[0].clips.len(), std::fs::read_dir(dir.join("Audio/Merged")).unwrap().count()), (4, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_clip_plays_its_changed_notes() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        let song = notes::tests::sing(48000, &[(0.0, 0.3), (57.0, 0.8), (0.0, 0.9)], 0.0);
        s.mix_peak(song.channels[0].clone());
        let c = s.project.tracks[0].clips[0].clone();
        let done = |s: &mut Session, ready: &dyn Fn(&mut Session) -> bool| {
            let ok = (0..500).any(|_| {
                s.update();
                std::thread::sleep(Duration::from_millis(10));
                ready(s)
            });
            assert!(ok);
        };
        done(&mut s, &|s| s.voice(&c.source).is_some());
        let note = s.voice(&c.source).unwrap().1[0];
        s.project.tracks[0].clips[0].notes = vec![Note { shift: 2.0, ..note }];
        // It goes on as before until the new sound is there.
        let before = s.build_graph(false).tracks[0].clips[0].source.clone();
        assert_eq!(before.channels, song.channels);
        done(&mut s, &|s| !s.being_made(&s.project.tracks[0].clips[0]));
        // Playing measures the loudness anew, and keeps the notes.
        (0..4).for_each(|_| s.heard.add(1.0));
        s.shared.playing.store(true, Relaxed);
        s.update();
        assert!(s.heard.momentary() == crate::loudness::SILENT && s.voice(&c.source).is_some());
        s.shared.playing.store(false, Relaxed);
        let made = s.build_graph(true).tracks[0].clips[0].source.clone();
        let sung = Voice::of(&made).notes()[0].sung;
        assert!((sung - 59.0).abs() < 0.05, "{sung}");
        // Saved with the project, and the same after a split.
        let json = serde_json::to_string(&s.project).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap().tracks[0].clips[0].tone(), s.project.tracks[0].clips[0].tone());
    }

    #[test]
    fn a_clip_plays_in_another_key_and_speed() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        let tone: Vec<f32> = (0..96_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48000.0).sin() * 0.3).collect();
        s.mix_peak(tone);
        let c = &mut s.project.tracks[0].clips[0];
        c.pitch = 12.0;
        c.set_speed(2.0);
        let c = c.clone();
        s.hold = true;
        assert!(s.build_graph(false).tracks[0].clips.is_empty() && s.toned.is_empty());
        s.hold = false;
        s.build_graph(false);
        for _ in 0..500 {
            s.update();
            if !s.being_made(&c) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let g = s.build_graph(true);
        let clip = &g.tracks[0].clips[0];
        assert_eq!((clip.len, clip.source.channels[0].len()), (48_000, 48_000));
        let part = &clip.source.channels[0][12_000..36_000];
        let ups = part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((438..=442).contains(&ups), "{ups}");
        // Back to normal, the changed version is let go with the next one.
        let uid = s.add_builtin(Chain::Track(s.project.tracks[0].id), fx::Kind::Tune);
        s.find_key(Some(c.id), Some(uid));
        for _ in 0..500 {
            s.update();
            if !s.messages.is_empty() && s.project.slots().next().unwrap().params[0] == 9.0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no key: {:?}", s.messages);
    }

    #[test]
    fn a_voice_is_separated_by_an_addon() {
        let dir = std::env::temp_dir().join(format!("taperoom-split-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Stands in for the real one: what it takes for the voice is the whole song.
        let script = |name: &str, split: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("@echo off\r\nif %1==check (echo missing 1500000& echo version 1.2.3& echo licence ok& echo done& exit /b)\r\nif %1==activate (echo error key refused& exit /b)\r\necho progress 0.5\r\n{split}\r\n")).unwrap();
            path
        };
        let good = script("good.cmd", "copy /y %2 %3 >nul\r\ncopy /y %2 %4 >nul\r\necho done");
        let bad = script("bad.cmd", "copy /y %2 %3 >nul\r\necho error no luck");
        let dead = script("dead.cmd", "exit /b 1");
        let slow = script("slow.cmd", "set /p x=");
        let song = write_new(&dir, "song", &[vec![0.25; 96_000]], 48_000).unwrap();
        assert_eq!(stems::about(&good), Some(stems::About { missing: 2, version: "1.2.3".into(), licence: "ok".into() }));
        assert!(stems::activate(&good, "K").unwrap_err().to_string().contains("as many computers"));

        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.path = Some(dir.join("test.taperoom"));
        let id = s.project.new_id();
        s.project.tracks[0].clips = vec![Clip { id, name: "Song".into(), source: song, start: 1.0, offset: 0.5, len: 1.0, fade_in: 0.0, fade_out: 0.0, gain_db: -3.0, muted: false, pitch: 0.0, speed: 1.0, notes: vec![] }];
        let wait = |s: &mut Session| {
            // Add-ons give way to other programs, so a busy computer takes long.
            for _ in 0..6000 {
                s.update();
                if s.split.is_none() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("still at work");
        };
        let files = || std::fs::read_dir(dir.join("Audio").join("Separated")).unwrap().count();
        // Tests that run at the same time change the language.
        let ended = |m: &str| {
            let read = |f: std::fs::DirEntry| serde_json::from_str::<std::collections::HashMap<String, String>>(&std::fs::read_to_string(f.path()).unwrap()).unwrap();
            let mut words = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/lang")).unwrap().map(|f| read(f.unwrap()));
            m.contains("unexpectedly") || words.any(|w| w.iter().any(|(k, v)| k.contains("unexpectedly") && m.contains(v.as_str())))
        };
        for (addon, died) in [(bad, false), (dead, true)] {
            s.split_voice(id, addon, false);
            assert!(s.busy().is_some());
            wait(&mut s);
            let last = s.messages.last().unwrap();
            assert!(if died { ended(last) } else { last.contains("no luck") }, "{:?}", s.messages);
            assert_eq!((s.project.tracks.len(), files()), (1, 0));
        }
        let told = s.messages.len();
        s.split_voice(id, slow, false);
        std::thread::sleep(Duration::from_millis(500));
        let begun = Instant::now();
        s.split.as_ref().unwrap().cancel();
        wait(&mut s);
        assert!(begun.elapsed() < Duration::from_secs(20) && s.messages.len() == told && files() == 0);

        s.split_voice(id, good, true);
        // Trimmed and moved while the add-on works.
        let c = s.project.clip_mut(id).unwrap();
        (c.start, c.offset, c.len) = (3.0, 0.7, 0.5);
        wait(&mut s);
        let t = &s.project.tracks;
        assert!(t.len() == 3 && t[0].clips[0].muted && t[1].name.starts_with("Voice - ") && t[2].name.starts_with("Music - "), "{:?}", s.messages);
        for t in &t[1..] {
            let c = &t.clips[0];
            assert!(!c.muted && c.start == 3.0 && (c.offset - 0.2).abs() < 1e-9 && c.len == 0.5 && c.gain_db == -3.0);
            let sound = media::load_audio(&c.source, 44_100).unwrap();
            assert!((sound.channels[0].len(), sound.channels.len()) == (44_100, 2) && (sound.channels[1][20_000] - 0.25).abs() < 1e-3);
        }
        assert_eq!(files(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn mastering_reaches_the_loudness_and_can_be_repeated() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        (s.config.audio.backend, s.config.audio.asio_driver) = (crate::audio::Backend::Asio, "none".into());
        let sound: Vec<f32> = (0..48_000 * 5).map(|i| (i as f32 * 0.03).sin() * 0.05 * (1.0 + (i as f32 * 0.31).sin())).collect();
        s.mix_peak(sound);
        let own = s.add_builtin(Chain::Master, fx::Kind::Saturation);
        for round in 0..2 {
            s.master(None, Some(-16.0));
            for _ in 0..3000 {
                s.update();
                if s.export.is_none() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let (before, after) = s.mastered.unwrap_or_else(|| panic!("{:?}", s.messages));
            assert!(before < -20.0 && (after + 16.0).abs() < 0.5, "{round}: {before} {after}");
            let left = &s.project.master_plugins;
            assert!(left[0].uid == own && left.len() == s.project.mastering.len() + 1 && left.last().unwrap().name == "Limiter");
        }
        // The mix as it is exported now is as loud as was said.
        let path = std::env::temp_dir().join(format!("taperoom-mastered-{}.wav", std::process::id()));
        let g = s.build_graph(true);
        let total = 48_000 * 5;
        render(g, 48000, total, &path, &|_| (), &AtomicBool::new(false)).unwrap();
        let mix = media::load_audio(&path, 48000).unwrap();
        std::fs::remove_file(&path).unwrap();
        let heard = master::measure(&mix.channels[0], &mix.channels[1], 48000);
        assert!((heard + 16.0).abs() < 0.6, "{heard}");
        s.unmaster();
        assert_eq!(s.project.master_plugins.len(), 1);
    }

    #[test]
    fn a_frozen_track_sounds_the_same_until_it_is_edited() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        // Beside a project of its own, not among the recordings of whoever runs the tests.
        let dir = std::env::temp_dir().join(format!("taperoom-freeze-{}", std::process::id()));
        s.path = Some(dir.join("test.taperoom"));
        // Whether a sound card is free must not matter.
        (s.config.audio.backend, s.config.audio.asio_driver) = (crate::audio::Backend::Asio, "none".into());
        let id = s.project.tracks[0].id;
        s.add_builtin(Chain::Track(id), fx::Kind::Saturation);
        s.project.tracks[0].gain_db = 3.0;
        (s.project.tracks[0].volume_db, s.project.tracks[0].pan) = (-6.0, 0.4);
        let sound: Vec<f32> = (0..48_000).map(|i| (i as f32 * 0.03).sin() * 0.4 * (1.0 - i as f32 / 48_000.0)).collect();
        let live = s.mix_peak(sound);
        s.freeze(id);
        for _ in 0..1000 {
            s.update();
            // The file is read once something asks for it.
            if s.export.is_none() && s.build_graph(true).tracks[0].clips.iter().all(|c| c.len > 48_000) && !s.importing() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(s.project.tracks[0].frozen.is_some(), "{:?}, still at work: {}", s.messages, s.export.is_some());
        let g = s.build_graph(true);
        assert!(g.tracks[0].fx.is_empty() && g.tracks[0].clips.len() == 1);
        assert!(g.tracks[0].clips[0].len > 48_000 * 2, "room for the tail");
        let path = std::env::temp_dir().join(format!("taperoom-frozen-{}.wav", std::process::id()));
        let frozen = render(g, 48000, 48_000, &path, &|_| (), &AtomicBool::new(false)).unwrap();
        assert!((live - frozen).abs() < 1e-3, "{live} {frozen}");
        std::fs::remove_file(&path).unwrap();
        // The mixer may be used, the clips not.
        s.project.tracks[0].volume_db = 0.0;
        s.update();
        assert!(s.project.tracks[0].frozen.is_some());
        s.project.tracks[0].clips[0].gain_db = -3.0;
        s.update();
        assert!(s.project.tracks[0].frozen.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_group_turns_its_tracks_up_and_down() {
        let mut s = Session::new(std::ptr::null_mut(), Arc::new(|| {}));
        s.project.add_track();
        let ids: Vec<u64> = s.project.tracks.iter().map(|t| t.id).collect();
        let g = s.project.add_group();
        s.project.set_group(ids[0], Some(g));
        let gains = |s: &mut Session| s.build_graph(true).tracks.iter().map(|t| (t.gain * 100.0).round() as i32).collect::<Vec<_>>();
        s.project.groups[0].volume_db = -20.0;
        assert_eq!(gains(&mut s), [10, 100]);
        s.project.groups[0].solo = true;
        assert_eq!(gains(&mut s), [10, 0]);
        s.project.groups[0].mute = true;
        assert_eq!(gains(&mut s), [0, 0]);
    }
}
