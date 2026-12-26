//! The project document: everything that is saved to disk and covered by undo.
//! Times are in seconds so a project is independent of the device sample rate.

use crate::i18n::{tr, trf};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Input {
    None,
    /// Zero-based device channel.
    Mono(usize),
    /// Zero-based first channel of a pair.
    Stereo(usize),
    /// Stereo sound of the linked program.
    App,
}

impl Input {
    pub fn is_stereo(self) -> bool {
        matches!(self, Input::Stereo(_) | Input::App)
    }

    pub fn label(self) -> String {
        match self {
            Input::None => tr("No input").into(),
            Input::Mono(c) => trf("In {}", &[&(c + 1)]),
            Input::Stereo(c) => trf("In {}+{}", &[&(c + 1), &(c + 2)]),
            Input::App => tr("App audio").into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub name: String,
    pub source: PathBuf,
    pub start: f64,
    /// Where in the source the clip begins.
    pub offset: f64,
    pub len: f64,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default)]
    pub muted: bool,
    /// Semitones up or down.
    #[serde(default)]
    pub pitch: f32,
    /// 2 is twice as fast. `offset` and `len` count time as it is played.
    #[serde(default = "normal")]
    pub speed: f64,
}

fn normal() -> f64 {
    1.0
}

/// Pitch in cents and speed in ten-thousandths, to tell versions of a sound apart.
pub type Tone = (i32, i32);

impl Clip {
    /// None for a sound that is played as it is.
    pub fn tone(&self) -> Option<Tone> {
        let tone = ((self.pitch * 100.0).round() as i32, (self.speed * 10_000.0).round() as i32);
        (tone != (0, 10_000)).then_some(tone)
    }

    /// Plays the same part of the sound faster or slower.
    pub fn set_speed(&mut self, speed: f64) {
        let by = self.speed / speed;
        for t in [&mut self.offset, &mut self.len, &mut self.fade_in, &mut self.fade_out] {
            *t *= by;
        }
        self.speed = speed;
    }

    /// A time in the sound, for a time on the timeline.
    pub fn source_time(&self, t: f64) -> f64 {
        (t - self.start + self.offset) * self.speed
    }


    pub fn end(&self) -> f64 {
        self.start + self.len
    }

    /// Cuts the clip at timeline position `t`, returning the right-hand part.
    pub fn split(&mut self, t: f64, new_id: u64) -> Option<Clip> {
        if t <= self.start || t >= self.end() {
            return None;
        }
        let mut right = self.clone();
        let left_len = t - self.start;
        right.id = new_id;
        right.start = t;
        right.offset += left_len;
        right.len -= left_len;
        right.fade_in = 0.0;
        right.fade_out = right.fade_out.min(right.len);
        self.len = left_len;
        self.fade_out = 0.0;
        self.fade_in = self.fade_in.min(self.len);
        Some(right)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginSlot {
    /// Identifies the live plugin instance.
    pub uid: u64,
    pub path: PathBuf,
    /// VST3 class id, hex encoded.
    pub cid: String,
    pub name: String,
    pub bypass: bool,
    /// Plugin state, hex encoded. Only refreshed when the project is saved.
    #[serde(default)]
    pub component_state: String,
    #[serde(default)]
    pub controller_state: String,
    /// Settings of a built-in effect.
    #[serde(default)]
    pub params: Vec<f32>,
    /// Track whose sound steers this effect, in place of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<u64>,
}

/// What an automation lane moves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Volume,
    Pan,
    /// Setting `id` of the effect `uid`.
    Param { uid: u64, id: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub time: f64,
    /// Place within the range of the target, from 0 to 1.
    pub value: f32,
}

/// The course of one value through the song.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub id: u64,
    pub target: Target,
    /// What it is called, for settings of effects.
    #[serde(default)]
    pub name: String,
    /// In order of time. Without any, the value stays as set by hand.
    pub points: Vec<Point>,
    pub on: bool,
    /// Moving the control while the music plays is written down.
    #[serde(skip)]
    pub write: bool,
}

impl Lane {
    pub fn at(&self, t: f64) -> Option<f32> {
        let i = self.points.partition_point(|p| p.time <= t);
        let (Some(b), Some(a)) = (self.points.get(i), i.checked_sub(1).map(|i| &self.points[i])) else {
            return if i == 0 { self.points.first() } else { self.points.last() }.map(|p| p.value);
        };
        Some(a.value + (b.value - a.value) * ((t - a.time) / (b.time - a.time)) as f32)
    }

    /// Puts a value down at `t`, over everything since `from`.
    pub fn draw(&mut self, from: f64, t: f64, value: f32) {
        self.points.retain(|p| p.time <= from && p.time < t || p.time > t);
        let i = self.points.partition_point(|p| p.time < t);
        // A straight run needs only its ends.
        if i >= 2 && [self.points[i - 1], self.points[i - 2]].iter().all(|p| (p.value - value).abs() < 1e-4) {
            self.points[i - 1].time = t;
        } else {
            self.points.insert(i, Point { time: t, value });
        }
    }
}

/// Volume and pan as places in a range, for automation.
pub fn volume_place(db: f32) -> f32 {
    ((db - MIN_DB) / (6.0 - MIN_DB)).clamp(0.0, 1.0)
}
pub fn volume_at(place: f32) -> f32 {
    MIN_DB + (6.0 - MIN_DB) * place
}


impl PluginSlot {
    /// One of the effects that come with the app, with its usual settings.
    pub fn builtin(uid: u64, kind: crate::fx::Kind) -> Self {
        PluginSlot {
            uid,
            path: PathBuf::new(),
            cid: kind.id(),
            name: kind.name().into(),
            bypass: false,
            component_state: String::new(),
            controller_state: String::new(),
            params: kind.defaults(),
            key: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Audio,
    /// Carries the sound of other tracks instead of clips.
    Bus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SendTo {
    /// Id of the bus.
    pub to: u64,
    pub db: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u64,
    pub time: f64,
    pub name: String,
}

fn default_height() -> f32 {
    74.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: u64,
    pub name: String,
    pub color: usize,
    pub volume_db: f32,
    /// -1 (left) to 1 (right).
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub armed: bool,
    pub monitor: bool,
    /// Raises or lowers the sound in front of the effects.
    #[serde(default)]
    pub gain_db: f32,
    pub input: Input,
    pub clips: Vec<Clip>,
    pub plugins: Vec<PluginSlot>,
    /// Everything ever recorded here, to choose the best parts from. `clips` is what plays.
    #[serde(default)]
    pub takes: Vec<Clip>,
    #[serde(default)]
    pub show_takes: bool,
    #[serde(default)]
    pub lanes: Vec<Lane>,
    #[serde(default)]
    pub show_lanes: bool,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub sends: Vec<SendTo>,
    /// Bus this track plays into, or the master.
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default = "default_height")]
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VideoClip {
    pub path: PathBuf,
    pub start: f64,
    pub len: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub tracks: Vec<Track>,
    pub video: Option<VideoClip>,
    pub master_db: f32,
    pub master_plugins: Vec<PluginSlot>,
    pub bpm: f64,
    pub beats_per_bar: u32,
    pub metronome: bool,
    pub count_in: bool,
    pub looping: bool,
    pub loop_start: f64,
    pub loop_end: f64,
    /// Recording keeps only what falls between the ends of the loop.
    #[serde(default)]
    pub punch: bool,
    /// Bars played before a recording begins.
    #[serde(default)]
    pub pre_roll: u32,
    #[serde(default)]
    pub markers: Vec<Marker>,
    pub next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Project {
            version: 1,
            tracks: vec![],
            video: None,
            master_db: 0.0,
            master_plugins: vec![],
            bpm: 120.0,
            beats_per_bar: 4,
            metronome: false,
            count_in: false,
            looping: false,
            loop_start: 0.0,
            loop_end: 8.0,
            punch: false,
            pre_roll: 0,
            markers: vec![],
            next_id: 1,
        };
        p.add_track();
        p
    }
}

impl Project {
    /// Lanes follow their effect to another track and go away with it.
    pub fn settle_lanes(&mut self) {
        let owner = |tracks: &[Track], uid: u64| tracks.iter().position(|t| t.plugins.iter().any(|s| s.uid == uid));
        let mut moved = vec![];
        for i in 0..self.tracks.len() {
            let away = |l: &Lane| match l.target {
                Target::Param { uid, .. } => !self.tracks[i].plugins.iter().any(|s| s.uid == uid),
                _ => false,
            };
            if !self.tracks[i].lanes.iter().any(away) {
                continue;
            }
            let (gone, stay): (Vec<Lane>, Vec<Lane>) = self.tracks[i].lanes.iter().cloned().partition(away);
            self.tracks[i].lanes = stay;
            moved.extend(gone);
        }
        for lane in moved {
            if let Target::Param { uid, .. } = lane.target
                && let Some(to) = owner(&self.tracks, uid)
            {
                self.tracks[to].show_lanes = true;
                self.tracks[to].lanes.push(lane);
            }
        }
    }

    pub fn new_id(
&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub fn add_track(&mut self) -> &mut Track {
        let id = self.new_id();
        let n = self.tracks.len();
        self.tracks.push(Track {
            id,
            name: trf("Track {}", &[&(n + 1)]),
            color: n,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            armed: false,
            monitor: false,
            gain_db: 0.0,
            input: Input::Mono(0),
            clips: vec![],
            plugins: vec![],
            takes: vec![],
            show_takes: false,
            lanes: vec![],
            show_lanes: false,
            kind: Kind::Audio,
            sends: vec![],
            output: None,
            height: default_height(),
        });
        self.tracks.last_mut().unwrap()
    }

    pub fn add_bus(&mut self) -> &mut Track {
        let n = self.buses().count() + 1;
        let t = self.add_track();
        (t.kind, t.input, t.height) = (Kind::Bus, Input::None, 44.0);
        t.name = trf("Bus {}", &[&n]);
        t
    }

    pub fn buses(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == Kind::Bus)
    }

    /// Removes a track along with everything that was routed to it.
    pub fn remove_track(&mut self, id: u64) {
        self.tracks.retain(|t| t.id != id);
        for t in &mut self.tracks {
            t.sends.retain(|s| s.to != id);
            t.output = t.output.filter(|o| *o != id);
        }
        for s in self.slots_mut() {
            s.key = s.key.filter(|k| *k != id);
        }
    }

    /// Copies a track below itself. Its effects start as fresh instances.
    pub fn duplicate_track(&mut self, id: u64) -> Option<u64> {
        let i = self.tracks.iter().position(|t| t.id == id)?;
        let mut copy = self.tracks[i].clone();
        copy.id = self.new_id();
        copy.armed = false;
        copy.clips.iter_mut().chain(&mut copy.takes).for_each(|c| c.id = self.new_id());
        for p in &mut copy.plugins {
            let old = std::mem::replace(&mut p.uid, self.new_id());
            for lane in &mut copy.lanes {
                if let Target::Param { uid, .. } = &mut lane.target
                    && *uid == old
                {
                    *uid = p.uid;
                }
            }
        }
        copy.lanes.iter_mut().for_each(|l| l.id = self.new_id());

        let id = copy.id;
        self.tracks.insert(i + 1, copy);
        Some(id)
    }

    pub fn track_mut(&mut self, id: u64) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    pub fn clip_mut(&mut self, id: u64) -> Option<&mut Clip> {
        self.tracks.iter_mut().flat_map(|t| &mut t.clips).find(|c| c.id == id)
    }

    /// Last moment that contains audio or video.
    pub fn end(&self) -> f64 {
        let video = self.video.as_ref().map_or(0.0, |v| v.start + v.len);
        self.tracks.iter().flat_map(|t| &t.clips).map(Clip::end).fold(video, f64::max)
    }

    pub fn slots(&self) -> impl Iterator<Item = &PluginSlot> {
        self.tracks.iter().flat_map(|t| &t.plugins).chain(&self.master_plugins)
    }

    pub fn slots_mut(&mut self) -> impl Iterator<Item = &mut PluginSlot> {
        self.tracks.iter_mut().flat_map(|t| &mut t.plugins).chain(&mut self.master_plugins)
    }

    /// Clears `[from, to)` on a track, the way recording onto tape would. The
    /// audio files are untouched, so undo brings the old take back.
    pub fn erase_range(&mut self, track_id: u64, from: f64, to: f64) {
        let mut next = self.next_id;
        if let Some(track) = self.track_mut(track_id) {
            let mut kept = vec![];
            for mut clip in std::mem::take(&mut track.clips) {
                if clip.end() <= from || clip.start >= to {
                    kept.push(clip);
                    continue;
                }
                next += 1;
                let tail = if clip.end() > to {
                    // `to` is inside the clip or before it is reached, never past it.
                    clip.split(to, next)
                } else {
                    None
                };
                if clip.start < from {
                    clip.split(from, 0);
                    kept.push(clip);
                }
                kept.extend(tail);
            }
            track.clips = kept;
        }
        self.next_id = next;
    }

    /// Puts part of a take into what the track plays. Joins get a short
    /// crossfade so that they cannot be heard.
    pub fn use_take(&mut self, track_id: u64, take: &Clip, from: f64, to: f64) {
        let (mut from, mut to) = (from.max(take.start), to.min(take.end()));
        if to - from < 2.0 * JOIN {
            return;
        }
        self.erase_range(track_id, from, to);
        let id = self.new_id();
        let Some(track) = self.track_mut(track_id) else { return };
        track.clips.retain(|c| c.len > 2.0 * JOIN);
        let (mut fade_in, mut fade_out) = (0.0, 0.0);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        if let Some(left) = track.clips.iter_mut().find(|c| near(c.end(), from)) {
            left.fade_out = left.fade_out.max(JOIN);
            fade_in = JOIN.min(from - take.start);
            from -= fade_in;
        }
        if let Some(right) = track.clips.iter_mut().find(|c| near(c.start, to)) {
            right.fade_in = right.fade_in.max(JOIN);
            fade_out = JOIN.min(take.end() - to);
            to += fade_out;
        }
        let name = track.name.clone();
        track.clips.push(Clip { id, name, start: from, offset: take.offset + from - take.start, len: to - from, fade_in, fade_out, ..take.clone() });
    }

    pub fn save(&self, path: &Path)
 -> Result<()> {
        let mut copy = self.clone();
        let dir = path.parent().unwrap_or(Path::new(""));
        copy.map_paths(|p| p.strip_prefix(dir).map(Path::to_path_buf).unwrap_or(p.to_path_buf()));
        // Write beside the target first so a crash cannot destroy the old file.
        let tmp = path.with_extension("taperoom.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&copy)?)
            .with_context(|| trf("Cannot write {}", &[&tmp.display()]))?;
        std::fs::rename(&tmp, path).with_context(|| trf("Cannot write {}", &[&path.display()]))
    }

    pub fn load(path: &Path) -> Result<Project> {
        let data = std::fs::read(path).with_context(|| trf("Cannot read {}", &[&path.display()]))?;
        let mut p: Project = serde_json::from_slice(&data).context(tr("This is not a valid TapeRoom project"))?;
        anyhow::ensure!(p.version <= 1, "{}", tr("This project was made with a newer version of TapeRoom"));
        let dir = path.parent().unwrap_or(Path::new(""));
        p.map_paths(|p| dir.join(p));
        Ok(p)
    }

    /// Applies to media only; plugin paths belong to the machine.
    fn map_paths(&mut self, f: impl Fn(&Path) -> PathBuf) {
        for clip in self.tracks.iter_mut().flat_map(|t| t.clips.iter_mut().chain(&mut t.takes)) {
            clip.source = f(&clip.source);
        }
        if let Some(v) = &mut self.video {
            v.path = f(&v.path);
        }
    }
}

/// Length of the crossfade where two takes meet, in seconds.
pub const JOIN: f64 = 0.005;

pub fn db_to_gain(db: f32) -> f32 {
    if db <= MIN_DB { 0.0 } else { 10f32.powf(db / 20.0) }
}

pub fn gain_to_db(g: f32) -> f32 {
    if g <= 0.001 { MIN_DB } else { 20.0 * g.log10() }
}

/// Faders at or below this are silent.
pub const MIN_DB: f32 = -60.0;

pub fn to_hex(data: &[u8]) -> String {
    use std::fmt::Write;
    data.iter().fold(String::with_capacity(data.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: f64, len: f64) -> Clip {
        Clip {
            id: 1,
            name: "c".into(),
            source: "a.wav".into(),
            start,
            offset: 0.5,
            len,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
            muted: false,
            pitch: 0.0,
            speed: 1.0,
        }
    }

    #[test]
    fn split_keeps_audio_in_place() {
        let mut a = clip(10.0, 4.0);
        let b = a.split(11.0, 2).unwrap();
        assert_eq!((a.start, a.offset, a.len), (10.0, 0.5, 1.0));
        assert_eq!((b.start, b.offset, b.len), (11.0, 1.5, 3.0));
        assert!(a.split(20.0, 3).is_none());
    }

    #[test]
    fn erase_middle_start_end_and_all() {
        let mut p = Project::default();
        let id = p.tracks[0].id;
        p.tracks[0].clips = vec![clip(0.0, 10.0)];
        p.erase_range(id, 4.0, 6.0);
        let spans = |p: &Project| p.tracks[0].clips.iter().map(|c| (c.start, c.end(), c.offset)).collect::<Vec<_>>();
        assert_eq!(spans(&p), [(0.0, 4.0, 0.5), (6.0, 10.0, 6.5)]);
        p.erase_range(id, 3.0, 7.0);
        assert_eq!(spans(&p), [(0.0, 3.0, 0.5), (7.0, 10.0, 7.5)]);
        p.erase_range(id, 0.0, 20.0);
        assert!(p.tracks[0].clips.is_empty());
    }

    #[test]
    fn project_round_trip_with_relative_media() {
        let dir = std::env::temp_dir().join(format!("taperoom-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::default();
        let mut c = clip(1.0, 2.0);
        c.source = dir.join("Audio/giọng hát.wav");
        p.tracks[0].clips.push(c);
        let file = dir.join("x.taperoom");
        p.save(&file).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("taperoom-model"));
        assert_eq!(Project::load(&file).unwrap(), p);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn removing_a_bus_unhooks_it() {
        let mut p = Project::default();
        let bus = p.add_bus().id;
        p.tracks[0].sends.push(SendTo { to: bus, db: 0.0 });
        p.tracks[0].output = Some(bus);
        p.remove_track(bus);
        assert_eq!((p.tracks.len(), p.tracks[0].sends.len(), p.tracks[0].output), (1, 0, None));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(from_hex(&to_hex(&[0, 255, 16])).unwrap(), [0, 255, 16]);
        assert!(from_hex("abc").is_none());
    }

    #[test]
    fn a_take_is_joined_into_the_track() {
        let mut p = Project::default();
        let id = p.tracks[0].id;
        p.tracks[0].clips = vec![clip(0.0, 10.0)];
        let take = Clip { source: "b.wav".into(), offset: 0.5, ..clip(2.0, 6.0) };
        p.use_take(id, &take, 3.0, 5.0);
        let mut c = p.tracks[0].clips.clone();
        c.sort_by(|a, b| a.start.total_cmp(&b.start));
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].end(), c[0].fade_out), (3.0, JOIN));
        assert_eq!((c[2].start, c[2].fade_in), (5.0, JOIN));
        // It reaches a little over its neighbours, and its sound stays in time.
        assert!((c[1].start - 2.995).abs() < 1e-9 && (c[1].end() - 5.005).abs() < 1e-9);
        assert!((c[1].start - c[1].offset - 1.5).abs() < 1e-9);
        // Beyond the take there is nothing to use.
        p.use_take(id, &take, 9.0, 12.0);
        assert_eq!(p.tracks[0].clips.len(), 3);
    }

    #[test]
    fn automation_runs_between_its_points() {
        let point = |time, value| Point { time, value };
        let mut l = Lane { id: 1, target: Target::Volume, name: String::new(), points: vec![], on: true, write: false };
        assert_eq!(l.at(1.0), None);
        l.points = vec![point(1.0, 0.0), point(3.0, 1.0)];
        assert_eq!([0.0, 1.0, 2.0, 3.0, 9.0].map(|t| l.at(t).unwrap()), [0.0, 0.0, 0.5, 1.0, 1.0]);
        // Holding a control still leaves two points, not hundreds.
        for i in 1..=100 {
            l.draw(1.0 + (i - 1) as f64 * 0.01, 1.0 + i as f64 * 0.01, 0.7);
        }
        assert_eq!(l.points.len(), 4, "{:?}", l.points);
        assert_eq!(l.at(1.5), Some(0.7));
        assert_eq!(l.at(3.0), Some(1.0));
    }

    #[test]
    fn a_faster_clip_keeps_its_part_of_the_sound() {
        let mut c = clip(2.0, 6.0);
        let (from, to) = (c.source_time(c.start), c.source_time(c.end()));
        c.set_speed(1.5);
        assert_eq!((c.start, c.len), (2.0, 4.0));
        assert!((c.source_time(c.start) - from).abs() < 1e-9 && (c.source_time(c.end()) - to).abs() < 1e-9);
        let right = c.split(3.0, 9).unwrap();
        assert!((right.source_time(3.0) - c.source_time(3.0)).abs() < 1e-9);
        c.set_speed(1.0);
        assert_eq!(c.tone(), None);
        // Projects from before know nothing of it.
        let mut old = serde_json::to_value(&c).unwrap();
        old.as_object_mut().unwrap().remove("speed");
        assert_eq!(serde_json::from_value::<Clip>(old).unwrap(), c);
    }
}
