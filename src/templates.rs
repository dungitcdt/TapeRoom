//! Projects to start from, with tracks, effects and buses already set up.

use crate::fx;
use crate::i18n::tr;
use crate::model::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Template {
    Empty,
    Vocal,
    Karaoke,
    Band,
    Podcast,
    Live,
    StudioVocal,
    StudioRap,
    StudioAcoustic,
    StudioBand,
}

pub const BASIC: [Template; 6] = [Template::Empty, Template::Vocal, Template::Karaoke, Template::Band, Template::Podcast, Template::Live];
/// Whole sessions, mixed and mastered with settings made for each part.
pub const STUDIO: [Template; 4] = [Template::StudioVocal, Template::StudioRap, Template::StudioAcoustic, Template::StudioBand];

impl Template {
    pub fn name(self) -> &'static str {
        match self {
            Template::Empty => tr("Empty project"),
            Template::Vocal => tr("Vocal recording"),
            Template::Karaoke => tr("Sing over a backing track"),
            Template::Band => tr("Band"),
            Template::Podcast => tr("Podcast"),
            Template::Live => tr("Live singing"),
            Template::StudioVocal => tr("Studio vocals"),
            Template::StudioRap => tr("Rap and hip-hop"),
            Template::StudioAcoustic => tr("Acoustic session"),
            Template::StudioBand => tr("Full band in the studio"),
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Template::Empty => tr("One track and nothing else"),
            Template::Vocal => tr("Lead and backing vocals with equalizer, compressor and a shared reverb"),
            Template::Karaoke => tr("A backing track, your voice, and reverb and echo for it"),
            Template::Band => tr("Drums, bass, guitar, keys and vocals with a drum bus"),
            Template::Podcast => tr("Host, guest and music, with a noise gate on each voice"),
            Template::Live => tr("Hears music from another program while you sing with effects"),
            Template::StudioVocal => tr("Lead, doubles, harmonies and ad-libs over a backing track, with plate, hall and echo"),
            Template::StudioRap => tr("Vocals up front: fast compression, tight doubles, short room and throw echo"),
            Template::StudioAcoustic => tr("Two guitar microphones, vocal and harmony in a warm, natural room"),
            Template::StudioBand => tr("Drums on eight tracks, bass, guitars, keys and vocals with buses and parallel compression"),
        }
    }

    pub fn project(self) -> Project {
        let mut p = Project::default();
        if self == Template::Empty {
            return p;
        }
        p.tracks.clear();
        use fx::Kind::*;
        match self {
            Template::Empty => {}
            Template::Vocal => {
                let reverb = bus(&mut p, tr("Reverb"), Reverb);
                voice(&mut p, tr("Lead vocal"), &[(reverb, -12.0)]);
                for name in [tr("Double"), tr("Harmony")] {
                    let id = voice(&mut p, name, &[(reverb, -9.0)]);
                    p.track_mut(id).unwrap().volume_db = -6.0;
                }
            }
            Template::Karaoke => {
                let reverb = bus(&mut p, tr("Reverb"), Reverb);
                let echo = bus(&mut p, tr("Echo"), Delay);
                track(&mut p, tr("Backing track"), Input::None, &[]);
                voice(&mut p, tr("Vocal"), &[(reverb, -10.0), (echo, -18.0)]);
                limit(&mut p);
            }
            Template::Band => {
                let reverb = bus(&mut p, tr("Reverb"), Reverb);
                let drums = p.add_bus();
                drums.name = tr("Drum bus").into();
                let drums = drums.id;
                add(&mut p, drums, Compressor);
                for name in [tr("Kick"), tr("Snare"), tr("Overheads")] {
                    let id = track(&mut p, name, Input::Mono(0), &[]);
                    p.track_mut(id).unwrap().output = Some(drums);
                }
                track(&mut p, tr("Bass"), Input::Mono(0), &[Compressor]);
                track(&mut p, tr("Guitar"), Input::Mono(0), &[Eq]);
                track(&mut p, tr("Keys"), Input::Stereo(0), &[]);
                voice(&mut p, tr("Vocal"), &[(reverb, -12.0)]);
            }
            Template::Podcast => {
                for (name, input) in [(tr("Host"), 0), (tr("Guest"), 1)] {
                    track(&mut p, name, Input::Mono(input), &[Gate, Eq, Compressor]);
                }
                let music = track(&mut p, tr("Music"), Input::None, &[]);
                p.track_mut(music).unwrap().volume_db = -15.0;
                limit(&mut p);
            }
            Template::Live => {
                // Little and short, so that the words stay in front.
                let reverb = studio_bus(&mut p, tr("Reverb"), SPACE, 0.0, vec![reverb(30.0, 55.0, 25.0, 350.0)]);
                let echo = studio_bus(&mut p, tr("Echo"), SPACE, 0.0, vec![echo(0, 280.0, 15.0, 3000.0, false)]);
                let music = track(&mut p, tr("Music"), Input::App, &[]);
                let t = p.track_mut(music).unwrap();
                (t.monitor, t.volume_db) = (true, -6.0);
                let vocal = track(&mut p, tr("Vocal"), Input::Mono(0), &[]);
                p.track_mut(vocal).unwrap().sends = vec![SendTo { to: reverb, db: -20.0 }, SendTo { to: echo, db: -30.0 }];
                chain(&mut p, vocal, live_voice());
                limit(&mut p);
            }
            Template::StudioVocal => studio_vocal(&mut p),
            Template::StudioRap => studio_rap(&mut p),
            Template::StudioAcoustic => studio_acoustic(&mut p),
            Template::StudioBand => studio_band(&mut p),
        }
        // Buses were needed first, but belong after the tracks.
        p.tracks.sort_by_key(|t| t.kind == Kind::Bus);
        p
    }
}

fn track(p: &mut Project, name: &str, input: Input, effects: &[fx::Kind]) -> u64 {
    let t = p.add_track();
    (t.name, t.input) = (name.into(), input);
    let id = t.id;
    effects.iter().for_each(|k| add(p, id, *k));
    id
}

/// A microphone track with the usual effects.
fn voice(p: &mut Project, name: &str, sends: &[(u64, f32)]) -> u64 {
    let id = track(p, name, Input::Mono(0), &[fx::Kind::Eq, fx::Kind::Compressor]);
    p.track_mut(id).unwrap().sends = sends.iter().map(|(to, db)| SendTo { to: *to, db: *db }).collect();
    id
}

/// A bus for sends: its effect gives only the effect sound.
fn bus(p: &mut Project, name: &str, kind: fx::Kind) -> u64 {
    let b = p.add_bus();
    b.name = name.into();
    let id = b.id;
    add(p, id, kind);
    let mix = kind.params().iter().position(|p| p.name == "Mix");
    let slot = &mut p.track_mut(id).unwrap().plugins[0];
    if let Some(i) = mix {
        slot.params[i] = 100.0;
    }
    id
}

fn limit(p: &mut Project) {
    let slot = PluginSlot::builtin(p.new_id(), fx::Kind::Limiter);
    p.master_plugins.push(slot);
}

fn add(p: &mut Project, id: u64, kind: fx::Kind) {
    let slot = PluginSlot::builtin(p.new_id(), kind);
    p.track_mut(id).unwrap().plugins.push(slot);
}

// ---- Studio sessions ----

/// An effect with its settings.
type Set = (fx::Kind, Vec<f32>);

/// Low cut in Hz, then low (Hz, dB), two mids (Hz, dB, Q) and high (Hz, dB).
fn eq(cut: f32, low: (f32, f32), mid1: (f32, f32, f32), mid2: (f32, f32, f32), high: (f32, f32)) -> Set {
    (fx::Kind::Eq, vec![cut, low.0, low.1, mid1.0, mid1.1, mid1.2, mid2.0, mid2.1, mid2.2, high.0, high.1, 0.0])
}

fn comp(threshold: f32, ratio: f32, attack: f32, release: f32, makeup: f32) -> Set {
    (fx::Kind::Compressor, vec![threshold, ratio, attack, release, 6.0, makeup, 100.0])
}

fn reverb(size: f32, damping: f32, pre_delay: f32, low_cut: f32) -> Set {
    (fx::Kind::Reverb, vec![size, damping, pre_delay, low_cut, 100.0, 100.0])
}

/// `sync` is a position of the switch: 0 for `ms`, 2 for quarters, 3 for dotted eighths.
fn echo(sync: usize, ms: f32, feedback: f32, high_cut: f32, ping_pong: bool) -> Set {
    (fx::Kind::Delay, vec![sync as f32, ms, feedback, high_cut, ping_pong as u8 as f32, 100.0])
}

/// Pitch correction to every note; the key is for the singer to choose. Low speeds sound like a robot.
fn tune(speed: f32) -> Set {
    (fx::Kind::Tune, vec![0.0, 0.0, speed, 100.0, 440.0])
}

/// How a track sits in the mix.
struct Part {
    input: Input,
    color: usize,
    db: f32,
    pan: f32,
    bus: Option<u64>,
}

fn part(p: &mut Project, name: &str, at: Part, sends: &[(u64, f32)], effects: Vec<Set>) {
    let t = p.add_track();
    t.name = name.into();
    (t.input, t.color, t.volume_db, t.pan, t.output) = (at.input, at.color, at.db, at.pan, at.bus);
    t.sends = sends.iter().map(|(to, db)| SendTo { to: *to, db: *db }).collect();
    let id = t.id;
    chain(p, id, effects);
}

fn studio_bus(p: &mut Project, name: &str, color: usize, db: f32, effects: Vec<Set>) -> u64 {
    let b = p.add_bus();
    (b.name, b.color, b.volume_db) = (name.into(), color, db);
    let id = b.id;
    chain(p, id, effects);
    id
}

fn slot((kind, params): Set, uid: u64) -> PluginSlot {
    PluginSlot { params, ..PluginSlot::builtin(uid, kind) }
}

fn chain(p: &mut Project, id: u64, effects: Vec<Set>) {
    for e in effects {
        let slot = slot(e, p.new_id());
        p.track_mut(id).unwrap().plugins.push(slot);
    }
}

/// Gentle glue and a safe peak level on the master.
fn master(p: &mut Project, low: f32, high: f32) {
    let glue = comp(-14.0, 1.6, 30.0, 180.0, 1.0);
    let limiter = (fx::Kind::Limiter, vec![0.0, -1.0, 120.0]);
    for e in [eq(25.0, (90.0, low), (350.0, -0.5, 0.8), (3000.0, 0.0, 1.0), (12000.0, high)), glue, limiter] {
        let slot = slot(e, p.new_id());
        p.master_plugins.push(slot);
    }
}

// Colours by role, as places in the theme's list.
const SPACE: usize = 7;
const VOICE: usize = 4;
const BACKING: usize = 6;
const DRUMS: usize = 0;
const LOW: usize = 5;
const STRINGS: usize = 2;
const KEYS: usize = 1;
const MUSIC: usize = 8;

/// A lead vocal: clean-up, a fast compressor for peaks, a slow one for level, then air.
fn lead() -> Vec<Set> {
    vec![
        tune(35.0),
        eq(85.0, (180.0, -1.0), (320.0, -2.5, 1.2), (900.0, -1.0, 1.4), (9000.0, 0.0)),
        comp(-16.0, 4.0, 2.0, 60.0, 0.0),
        comp(-24.0, 2.2, 15.0, 250.0, 0.0),
        eq(20.0, (120.0, 0.0), (400.0, 0.0, 1.0), (3200.0, 1.8, 0.8), (11000.0, 3.0)),
    ]
}

/// A voice heard while it is sung. Nothing is recorded that its level could be set
/// from, so the first compressor lifts a quiet microphone by about 20 dB and leaves
/// a loud one where it is. The second catches shouts and makes all of it louder.
fn live_voice() -> Vec<Set> {
    vec![
        tune(15.0),
        eq(90.0, (180.0, 0.0), (320.0, -2.5, 1.2), (3200.0, 2.0, 0.8), (11000.0, 2.0)),
        comp(-36.0, 4.0, 1.5, 150.0, 22.0),
        comp(-16.0, 6.0, 1.0, 60.0, 8.0),
    ]
}

/// Voices behind the lead: thinner, flatter and less bright.
fn backing_voice() -> Vec<Set> {
    vec![eq(150.0, (250.0, -2.0), (400.0, -3.0, 1.0), (3000.0, -1.5, 0.8), (10000.0, 1.5)), comp(-26.0, 4.0, 4.0, 120.0, 0.0)]
}

fn sung(p: &mut Project, name: &str, color: usize, db: f32, pan: f32, bus: u64, sends: &[(u64, f32)], effects: Vec<Set>) {
    part(p, name, Part { input: Input::Mono(0), color, db, pan, bus: Some(bus) }, sends, effects);
}

fn music(p: &mut Project, name: &str, db: f32) {
    // A little room where the voice has its words.
    let room = eq(20.0, (100.0, 0.0), (400.0, 0.0, 1.0), (2800.0, -1.5, 0.7), (10000.0, 0.0));
    part(p, name, Part { input: Input::None, color: MUSIC, db, pan: 0.0, bus: None }, &[], vec![room]);
}

fn studio_vocal(p: &mut Project) {
    let vocals = studio_bus(p, tr("Vocal bus"), VOICE, 0.0, vec![comp(-18.0, 1.8, 20.0, 200.0, 0.0)]);
    let plate = studio_bus(p, tr("Plate"), SPACE, 0.0, vec![reverb(48.0, 25.0, 35.0, 250.0)]);
    let hall = studio_bus(p, tr("Hall"), SPACE, 0.0, vec![reverb(82.0, 45.0, 60.0, 300.0)]);
    let throw = studio_bus(p, tr("Echo"), SPACE, 0.0, vec![echo(2, 500.0, 28.0, 4000.0, true)]);
    music(p, tr("Backing track"), -4.0);
    sung(p, tr("Lead vocal"), VOICE, 0.0, 0.0, vocals, &[(plate, -13.0), (hall, -18.0), (throw, -20.0)], lead());
    for (name, pan) in [(tr("Double left"), -0.6), (tr("Double right"), 0.6)] {
        sung(p, name, BACKING, -10.0, pan, vocals, &[(plate, -14.0)], backing_voice());
    }
    for (name, pan) in [(tr("Harmony left"), -0.85), (tr("Harmony right"), 0.85)] {
        sung(p, name, BACKING, -9.0, pan, vocals, &[(plate, -12.0), (hall, -14.0)], backing_voice());
    }
    sung(p, tr("Ad-libs"), BACKING, -8.0, 0.25, vocals, &[(hall, -10.0), (throw, -10.0)], backing_voice());
    master(p, 0.5, 1.0);
}

fn studio_rap(p: &mut Project) {
    p.bpm = 90.0;
    let vocals = studio_bus(p, tr("Vocal bus"), VOICE, 0.0, vec![comp(-16.0, 2.0, 10.0, 100.0, 0.0)]);
    let crush = studio_bus(p, tr("Parallel compression"), SPACE, -8.0, vec![comp(-36.0, 10.0, 1.0, 60.0, 8.0)]);
    let room = studio_bus(p, tr("Short room"), SPACE, 0.0, vec![reverb(18.0, 55.0, 8.0, 300.0)]);
    let throw = studio_bus(p, tr("Echo"), SPACE, 0.0, vec![echo(2, 500.0, 22.0, 3200.0, false)]);
    let verse = || {
        vec![
            tune(12.0),
            eq(95.0, (200.0, -1.0), (350.0, -3.0, 1.2), (3800.0, 2.5, 0.8), (11000.0, 2.5)),
            comp(-20.0, 6.0, 1.0, 50.0, 0.0),
            comp(-22.0, 2.5, 10.0, 150.0, 0.5),
        ]
    };
    music(p, tr("Beat"), -3.0);
    sung(p, tr("Lead vocal"), VOICE, 0.0, 0.0, vocals, &[(crush, -8.0), (room, -16.0), (throw, -26.0)], verse());
    sung(p, tr("Punch-ins"), VOICE, -1.0, 0.0, vocals, &[(crush, -10.0), (room, -16.0)], verse());
    for (name, pan) in [(tr("Double left"), -0.4), (tr("Double right"), 0.4)] {
        sung(p, name, BACKING, -9.0, pan, vocals, &[(room, -16.0)], backing_voice());
    }
    // Narrow like a telephone, so they stay out of the way of the words.
    let thin = vec![eq(400.0, (450.0, 0.0), (1200.0, 2.0, 0.8), (2500.0, 2.0, 0.8), (6000.0, -8.0)), comp(-26.0, 5.0, 2.0, 80.0, 0.0)];
    sung(p, tr("Ad-libs"), BACKING, -8.0, -0.3, vocals, &[(room, -12.0), (throw, -10.0)], thin);
    sung(p, tr("Hook"), VOICE, -1.0, 0.0, vocals, &[(room, -12.0), (throw, -16.0)], lead());
    master(p, 1.0, 1.0);
}

fn studio_acoustic(p: &mut Project) {
    p.bpm = 80.0;
    let guitars = studio_bus(p, tr("Guitar bus"), STRINGS, 0.0, vec![comp(-20.0, 1.8, 25.0, 200.0, 1.0)]);
    let vocals = studio_bus(p, tr("Vocal bus"), VOICE, 0.0, vec![comp(-18.0, 1.6, 20.0, 200.0, 0.0)]);
    let room = studio_bus(p, tr("Room"), SPACE, 0.0, vec![reverb(35.0, 50.0, 12.0, 200.0)]);
    let plate = studio_bus(p, tr("Plate"), SPACE, 0.0, vec![reverb(58.0, 35.0, 40.0, 250.0)]);
    let strings = |cut: f32, body: f32, air: f32| {
        vec![eq(cut, (180.0, body), (300.0, -2.0, 1.2), (5000.0, 1.0, 0.8), (11000.0, air)), comp(-20.0, 2.5, 20.0, 180.0, 1.5)]
    };
    let at = |input, pan| Part { input, color: STRINGS, db: -8.0, pan, bus: Some(guitars) };
    part(p, tr("Guitar, neck"), at(Input::Mono(0), -0.6), &[(room, -14.0)], strings(80.0, -1.0, 2.0));
    part(p, tr("Guitar, body"), at(Input::Mono(1), 0.6), &[(room, -14.0)], strings(70.0, -2.5, 1.0));
    // Slower and softer than for pop, to keep the breath in the voice.
    let natural = vec![
        eq(80.0, (180.0, 0.0), (300.0, -2.0, 1.2), (3500.0, 1.0, 0.8), (12000.0, 2.0)),
        comp(-22.0, 2.5, 12.0, 220.0, 0.0),
    ];
    sung(p, tr("Lead vocal"), VOICE, 0.0, 0.0, vocals, &[(room, -18.0), (plate, -14.0)], natural);
    sung(p, tr("Harmony"), BACKING, -7.0, 0.3, vocals, &[(room, -16.0), (plate, -11.0)], backing_voice());
    let shaker = vec![eq(250.0, (300.0, 0.0), (800.0, 0.0, 1.0), (4000.0, 0.0, 1.0), (9000.0, 1.5))];
    let at = Part { input: Input::Mono(0), color: DRUMS, db: -10.0, pan: 0.35, bus: None };
    part(p, tr("Percussion"), at, &[(room, -10.0)], shaker);
    master(p, 0.0, 1.0);
}

fn studio_band(p: &mut Project) {
    let drums = studio_bus(p, tr("Drum bus"), DRUMS, -3.0, vec![comp(-16.0, 2.0, 30.0, 120.0, 1.5)]);
    let crush = studio_bus(p, tr("Parallel compression"), DRUMS, -10.0, vec![comp(-34.0, 10.0, 3.0, 80.0, 8.0)]);
    let guitars = studio_bus(p, tr("Guitar bus"), STRINGS, 0.0, vec![comp(-16.0, 1.6, 30.0, 200.0, 0.5)]);
    let vocals = studio_bus(p, tr("Vocal bus"), VOICE, 0.0, vec![comp(-18.0, 1.8, 20.0, 200.0, 0.0)]);
    let room = studio_bus(p, tr("Room"), SPACE, 0.0, vec![reverb(30.0, 45.0, 6.0, 250.0)]);
    let plate = studio_bus(p, tr("Plate"), SPACE, 0.0, vec![reverb(50.0, 28.0, 30.0, 250.0)]);
    let throw = studio_bus(p, tr("Echo"), SPACE, 0.0, vec![echo(3, 350.0, 25.0, 4000.0, true)]);

    let mut drum = |name: &str, input: Input, db: f32, pan: f32, sends: &[(u64, f32)], effects: Vec<Set>| {
        part(p, name, Part { input, color: DRUMS, db, pan, bus: Some(drums) }, sends, effects);
    };
    let tom = |low: f32| vec![eq(60.0, (low, 3.0), (450.0, -5.0, 1.0), (4500.0, 3.0, 1.0), (10000.0, 0.0)), comp(-18.0, 4.0, 15.0, 120.0, 2.0)];
    let cymbals = |cut: f32| vec![eq(cut, (cut.min(500.0), 0.0), (800.0, -1.5, 1.0), (3500.0, -1.0, 1.0), (11000.0, 2.0))];
    let kick = vec![eq(30.0, (60.0, 4.0), (380.0, -6.0, 1.2), (4000.0, 4.0, 1.0), (10000.0, 0.0)), comp(-16.0, 4.0, 20.0, 80.0, 2.0)];
    let snare = vec![eq(90.0, (200.0, 2.5), (600.0, -2.5, 1.5), (4500.0, 3.0, 0.9), (10000.0, 2.0)), comp(-18.0, 4.0, 12.0, 100.0, 2.5)];
    drum(tr("Kick"), Input::Mono(0), -3.0, 0.0, &[(crush, -6.0)], kick);
    drum(tr("Snare"), Input::Mono(0), -4.0, 0.0, &[(crush, -6.0), (room, -12.0), (plate, -18.0)], snare);
    drum(tr("Hi-hat"), Input::Mono(0), -14.0, -0.3, &[], cymbals(350.0));
    drum(tr("High tom"), Input::Mono(0), -7.0, -0.35, &[(crush, -8.0), (room, -12.0)], tom(130.0));
    drum(tr("Floor tom"), Input::Mono(0), -7.0, 0.45, &[(crush, -8.0), (room, -12.0)], tom(85.0));
    drum(tr("Overheads"), Input::Stereo(0), -8.0, 0.0, &[], cymbals(200.0));
    drum(tr("Room microphones"), Input::Stereo(0), -14.0, 0.0, &[], vec![comp(-28.0, 6.0, 5.0, 120.0, 4.0)]);
    drum(tr("Percussion"), Input::Mono(0), -12.0, 0.6, &[(room, -10.0)], cymbals(250.0));

    let bass = vec![eq(35.0, (80.0, 2.0), (280.0, -3.0, 1.0), (900.0, 2.0, 1.0), (6000.0, -2.0)), comp(-22.0, 4.0, 20.0, 150.0, 3.0)];
    part(p, tr("Bass"), Part { input: Input::Mono(0), color: LOW, db: -5.0, pan: 0.0, bus: None }, &[], bass);
    let guitar = |bite: f32| vec![eq(100.0, (200.0, -1.5), (450.0, -1.5, 1.0), (2800.0, bite, 0.9), (9000.0, -1.0))];
    let at = |db, pan| Part { input: Input::Mono(0), color: STRINGS, db, pan, bus: Some(guitars) };
    part(p, tr("Rhythm guitar left"), at(-9.0, -0.9), &[(room, -20.0)], guitar(-1.0));
    part(p, tr("Rhythm guitar right"), at(-9.0, 0.9), &[(room, -20.0)], guitar(-1.0));
    part(p, tr("Lead guitar"), at(-7.0, 0.2), &[(plate, -16.0), (throw, -16.0)], guitar(1.5));
    let keys = vec![eq(120.0, (200.0, -1.5), (400.0, -1.5, 1.0), (3000.0, -1.0, 0.8), (10000.0, 1.0))];
    part(p, tr("Keys"), Part { input: Input::Stereo(0), color: KEYS, db: -10.0, pan: 0.0, bus: None }, &[(plate, -18.0)], keys);
    sung(p, tr("Lead vocal"), VOICE, -1.0, 0.0, vocals, &[(plate, -14.0), (throw, -20.0)], lead());
    for (name, pan) in [(tr("Backing vocal left"), -0.6), (tr("Backing vocal right"), 0.6)] {
        sung(p, name, BACKING, -10.0, pan, vocals, &[(plate, -12.0)], backing_voice());
    }
    master(p, 0.5, 0.5);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn templates_are_sound() {
        for t in BASIC.into_iter().chain(STUDIO) {
            let p = t.project();
            let mut ids = HashSet::new();
            assert!(p.tracks.iter().all(|t| ids.insert(t.id)), "{t:?}");
            assert!(p.slots().all(|s| ids.insert(s.uid)), "{t:?}");
            assert!(ids.iter().all(|id| *id <= p.next_id));
            let buses: HashSet<u64> = p.buses().map(|b| b.id).collect();
            for t in &p.tracks {
                assert!(t.sends.iter().map(|s| s.to).chain(t.output).all(|b| buses.contains(&b)));
                assert!(!t.armed);
            }
            assert!(p.tracks.iter().any(|t| t.kind == Kind::Audio));
            for s in p.slots() {
                let params = fx::Kind::from_id(&s.cid).unwrap().params();
                assert_eq!(s.params.len(), params.len(), "{t:?} {}", s.name);
                for (v, p) in s.params.iter().zip(params) {
                    assert!((p.min..=p.max).contains(v), "{t:?} {} {} {v}", s.name, p.name);
                }
            }
        }
    }
}
