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
}

pub const ALL: [Template; 6] = [Template::Empty, Template::Vocal, Template::Karaoke, Template::Band, Template::Podcast, Template::Live];

impl Template {
    pub fn name(self) -> &'static str {
        match self {
            Template::Empty => tr("Empty project"),
            Template::Vocal => tr("Vocal recording"),
            Template::Karaoke => tr("Sing over a backing track"),
            Template::Band => tr("Band"),
            Template::Podcast => tr("Podcast"),
            Template::Live => tr("Live singing"),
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
                let reverb = bus(&mut p, tr("Reverb"), Reverb);
                let echo = bus(&mut p, tr("Echo"), Delay);
                let music = track(&mut p, tr("Music"), Input::App, &[]);
                p.track_mut(music).unwrap().monitor = true;
                voice(&mut p, tr("Vocal"), &[(reverb, -8.0), (echo, -16.0)]);
                limit(&mut p);
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn templates_are_sound() {
        for t in ALL {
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
        }
    }
}
