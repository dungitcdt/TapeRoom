//! What people save for later: settings of effects, whole chains, templates.

use crate::model::{PluginSlot, Project};
use crate::session::{config_dir, read_json, write_json};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Settings of one effect, or a chain of them, under a name.
#[derive(Clone, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub slots: Vec<PluginSlot>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Presets {
    pub effects: Vec<Preset>,
    pub chains: Vec<Preset>,
}

const FILE: &str = "presets.json";

impl Presets {
    pub fn load() -> Self {
        read_json(FILE)
    }

    pub fn save(&self) {
        write_json(FILE, self);
    }

    /// Presets for one effect.
    pub fn of(&self, cid: &str) -> impl Iterator<Item = (usize, &Preset)> {
        self.effects.iter().enumerate().filter(move |(_, p)| p.slots.first().is_some_and(|s| s.cid == cid))
    }

    /// Keeps a preset, in place of an older one of the same name.
    pub fn keep(&mut self, chain: bool, name: &str, mut slots: Vec<PluginSlot>) {
        // A track that steers an effect belongs to its project.
        slots.iter_mut().for_each(|s| s.key = None);
        let cid = slots.first().map(|s| s.cid.clone());
        let list = if chain { &mut self.chains } else { &mut self.effects };
        list.retain(|p| p.name != name || !chain && p.slots.first().map(|s| s.cid.clone()) != cid);
        list.push(Preset { name: name.into(), slots });
        list.sort_by_key(|p| p.name.to_lowercase());
        self.save();
    }
}

fn folder() -> PathBuf {
    config_dir().join("templates")
}

/// Templates made by the user, by name.
pub fn templates() -> Vec<(String, PathBuf)> {
    let files = std::fs::read_dir(folder()).into_iter().flatten().flatten().map(|f| f.path());
    let mut found: Vec<_> = files
        .filter(|p| p.extension().is_some_and(|e| e == "taperoom"))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    found.sort_by_key(|t| t.0.to_lowercase());
    found
}

/// Keeps the tracks, effects and settings of a project, without its sounds.
pub fn save_template(name: &str, mut project: Project) -> Result<()> {
    for t in &mut project.tracks {
        t.clips.clear();
        t.takes.clear();
        t.lanes.iter_mut().for_each(|l| l.points.clear());
    }
    project.video = None;
    project.markers.clear();
    (project.looping, project.punch) = (false, false);
    std::fs::create_dir_all(folder())?;
    let file = folder().join(format!("{}.taperoom", crate::session::safe_name(name)));
    project.save(&file).with_context(|| file.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Kind;

    #[test]
    fn a_preset_replaces_only_its_namesake() {
        let slot = |kind| PluginSlot::builtin(1, kind);
        let mut p = Presets::default();
        let mut changed = slot(Kind::Eq);
        changed.params[1] = 200.0;
        p.keep(false, "Warm", vec![slot(Kind::Eq)]);
        p.keep(false, "Warm", vec![slot(Kind::Compressor)]);
        p.keep(false, "Warm", vec![changed]);
        assert_eq!(p.effects.len(), 2);
        let (_, eq) = p.of(&Kind::Eq.id()).next().unwrap();
        assert_eq!(eq.slots[0].params[1], 200.0);
        p.keep(true, "Warm", vec![slot(Kind::Eq), slot(Kind::Reverb)]);
        assert_eq!((p.effects.len(), p.chains.len()), (2, 1));
        assert_eq!(Presets::load().chains[0].slots.len(), 2);
    }
}
