//! Second voices from a sung one, and finishing the mix.

use super::theme::{Theme, strong};
use super::{App, Dialog};
use crate::harmony::{self, Part};
use crate::i18n::{tr, trf};
use crate::stems::{self, Step};
use crate::stretch::Key;
use crate::tuner::KEYS;
use eframe::egui::*;
use std::path::PathBuf;

pub struct State {
    note: usize,
    minor: bool,
    /// The key was not chosen by hand.
    listen: bool,
    parts: Vec<Part>,
    /// A song to come close to.
    reference: Option<PathBuf>,
    /// In LUFS, or none to be as loud as the other song.
    loudness: Option<f32>,
    /// Take the time to separate a voice well.
    best: bool,
    /// The dialog has started the work and closes with it.
    splitting: bool,
    /// Megabytes the add-on still has to fetch.
    missing: Option<u64>,
}

impl Default for State {
    fn default() -> Self {
        State { note: 0, minor: false, listen: true, parts: vec![Part::ThirdAbove, Part::ThirdBelow], reference: None, loudness: Some(-14.0), best: false, splitting: false, missing: None }
    }
}

pub fn step_text(step: Step) -> &'static str {
    match step {
        Step::Fetching => tr("Downloading the voice model..."),
        Step::Reading => tr("Reading the song..."),
        Step::Splitting => tr("Separating the voice..."),
    }
}

impl App {
    pub fn open_split(&mut self) {
        self.polish.splitting = self.session.split.is_some();
        let about = stems::addon().and_then(|a| stems::about(&a));
        if !self.polish.splitting && about.as_ref().is_none_or(|a| a.licence == "none") {
            self.open_store();
            return;
        }
        self.polish.missing = about.map(|a| a.missing);
        self.dialog = Some(Dialog::Split);
    }

    pub fn split_dialog(&mut self, ui: &mut Ui, theme: &Theme) {
        ui.set_max_width(400.0);
        if let Some(job) = self.session.split.clone() {
            let (step, part, left) = job.now();
            ui.label(step_text(step));
            ui.add(ProgressBar::new(part as f32).show_percentage());
            let left = left.map(|s| trf("About {} minutes left.", &[&((s / 60.0).ceil() as u64)])).unwrap_or_default();
            ui.label(RichText::new(format!("{left} {}", tr("You can go on working and close this window."))).color(*theme.text_dim));
            ui.horizontal(|ui| {
                if ui.button(tr("Close")).clicked() {
                    self.dialog = None;
                }
                if ui.button(tr("Cancel")).clicked() {
                    job.cancel();
                    self.dialog = None;
                }
            });
            return;
        }
        if std::mem::take(&mut self.polish.splitting) {
            self.dialog = None;
            return;
        }
        ui.label(tr("Takes the voice out of a song. The voice and the music each get a track of their own, and the clip is muted."));
        ui.checkbox(&mut self.polish.best, tr("Better quality, takes almost twice as long"));
        if let Some(mb) = self.polish.missing.filter(|m| *m > 0) {
            ui.label(RichText::new(trf("The first time, {} MB are downloaded.", &[&mb])).color(*theme.text_dim));
        }
        let addon = stems::addon();
        let clip = match self.view.clips[..] {
            [id] => Some(id),
            _ => None,
        };
        ui.horizontal(|ui| {
            if ui.add_enabled(addon.is_some() && clip.is_some(), Button::new(tr("Separate"))).clicked() && let (Some(addon), Some(id)) = (addon, clip) {
                self.session.split_voice(id, addon, self.polish.best);
                self.polish.splitting = self.session.split.is_some();
            }
            if ui.button(tr("Cancel")).clicked() {
                self.dialog = None;
            }
        });
    }

    pub fn open_harmony(&mut self) {
        self.dialog = Some(Dialog::Harmony);
        self.polish.listen = true;
        self.session.key = None;
        // A Vocal Tune on the track knows the key already.
        let own = self.session.project.tracks.iter().filter(|t| t.clips.iter().any(|c| self.view.clips.contains(&c.id)));
        let tune = own.flat_map(|t| &t.plugins).filter(|s| crate::fx::Kind::from_id(&s.cid) == Some(crate::fx::Kind::Tune));
        let known = tune.filter_map(|s| match s.params[..] {
            [note, scale, ..] if scale == 1.0 || scale == 2.0 => Some((note as usize % 12, scale == 2.0)),
            _ => None,
        }).next();
        match known {
            Some((note, minor)) => (self.polish.note, self.polish.minor) = (note, minor),
            None => self.session.find_key(None, None),
        }
    }

    pub fn harmony_dialog(&mut self, ui: &mut Ui) {
        ui.set_max_width(400.0);
        if let Some(k) = self.session.key.take().filter(|_| self.polish.listen) {
            (self.polish.note, self.polish.minor) = (k.note, k.minor);
        }
        ui.label(tr("Makes new voices from the selected clips. Each gets a track of its own, with the effects of the lead, and its notes can be moved like those of any clip."));
        let state = &mut self.polish;
        ui.horizontal(|ui| {
            ui.label(tr("Key"));
            let before = (state.note, state.minor);
            ComboBox::from_id_salt("harmony key").width(60.0).selected_text(KEYS[state.note]).show_ui(ui, |ui| {
                for (i, name) in KEYS.into_iter().enumerate() {
                    ui.selectable_value(&mut state.note, i, name);
                }
            });
            ui.selectable_value(&mut state.minor, false, tr("Major"));
            ui.selectable_value(&mut state.minor, true, tr("Minor"));
            state.listen &= before == (state.note, state.minor);
        });
        ui.add_space(2.0);
        Grid::new("voices").num_columns(2).spacing(vec2(28.0, 6.0)).show(ui, |ui| {
            for pair in harmony::ALL.chunks(2) {
                for part in pair {
                    let mut on = state.parts.contains(part);
                    if ui.checkbox(&mut on, part.name()).changed() {
                        state.parts.retain(|p| p != part);
                        if on {
                            state.parts.push(*part);
                        }
                    }
                }
                ui.end_row();
            }
        });
        let sources: Vec<PathBuf> = self.session.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| self.view.clips.contains(&c.id)).map(|c| c.source.clone()).collect();
        let heard: Vec<_> = sources.iter().map(|s| self.session.voice(s)).collect();
        let ready = heard.iter().all(Option::is_some);
        let notes = heard.iter().flatten().any(|h| !h.1.is_empty());
        if sources.is_empty() {
            ui.label(tr("Select the clips of the lead voice."));
        } else if !ready {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(tr("Listening..."));
            });
        } else if !notes {
            ui.label(tr("No clear notes were found. This works for one voice at a time."));
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(ready && notes && !self.polish.parts.is_empty(), Button::new(tr("Make the voices"))).clicked() {
                let parts: Vec<Part> = harmony::ALL.into_iter().filter(|p| self.polish.parts.contains(p)).collect();
                let key = Key { note: self.polish.note, minor: self.polish.minor };
                self.session.add_harmony(&self.view.clips, &parts, key);
                self.dialog = None;
            }
            if ui.button(tr("Cancel")).clicked() {
                self.dialog = None;
            }
        });
    }

    pub fn master_dialog(&mut self, ui: &mut Ui, theme: &Theme) {
        ui.set_max_width(430.0);
        ui.label(tr("Listens to the whole mix, then sets an equalizer, a compressor and a limiter on the master. You can change each of them afterwards."));
        Grid::new("mastering").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
            ui.label(tr("Sound like"));
            ui.horizontal(|ui| {
                let name = self.polish.reference.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
                ui.add(Label::new(name.unwrap_or_else(|| tr("A balanced song").into())).truncate());
                if ui.button(tr("Choose a song...")).clicked() {
                    let all: Vec<&str> = crate::session::AUDIO_TYPES.into_iter().chain(crate::session::VIDEO_TYPES).collect();
                    if let Some(path) = rfd::FileDialog::new().add_filter(tr("Audio and video"), &all).pick_file() {
                        self.polish.reference = Some(path);
                    }
                }
                if self.polish.reference.is_some() && ui.button(tr("None")).clicked() {
                    self.polish.reference = None;
                }
            });
            ui.end_row();
            ui.label(tr("Loudness"));
            let o = &mut self.polish.loudness;
            if self.polish.reference.is_none() && o.is_none() {
                *o = Some(-14.0);
            }
            let text = |l: Option<f32>| match l {
                None => tr("Like that song").to_string(),
                Some(v) if v == -14.0 => format!("-14 LUFS ({})", "YouTube, Spotify"),
                Some(v) if v == -16.0 => format!("-16 LUFS ({})", "Apple Music, podcast"),
                Some(v) => format!("{v} LUFS"),
            };
            ComboBox::from_id_salt("master loudness").width(210.0).selected_text(text(*o)).show_ui(ui, |ui| {
                if self.polish.reference.is_some() {
                    ui.selectable_value(o, None, text(None));
                }
                for l in [-16.0, -14.0, -11.0, -9.0] {
                    ui.selectable_value(o, Some(l), text(Some(l)));
                }
            });
            ui.end_row();
        });
        let made = !self.session.project.mastering.is_empty() && self.session.project.master_plugins.iter().any(|s| self.session.project.mastering.contains(&s.uid));
        ui.horizontal(|ui| {
            if ui.button(RichText::new(if made { tr("Master again") } else { tr("Master the mix") }).font(strong(12.0))).clicked() {
                self.session.master(self.polish.reference.clone(), self.polish.loudness);
            }
            if made && ui.button(tr("Take it off")).clicked() {
                self.session.unmaster();
            }
            if ui.button(tr("Close")).clicked() {
                self.dialog = None;
            }
        });
        if made {
            let project = &mut self.session.project;
            let mut on = project.master_plugins.iter().any(|s| project.mastering.contains(&s.uid) && !s.bypass);
            if ui.checkbox(&mut on, tr("Hear the mastered mix")).on_hover_text(tr("Switch it off while the music plays to compare.")).changed() {
                project.master_plugins.iter_mut().filter(|s| project.mastering.contains(&s.uid)).for_each(|s| s.bypass = !on);
            }
            if let Some((before, after)) = self.session.mastered {
                ui.label(RichText::new(trf("Loudness: {} LUFS before, {} LUFS now", &[&format!("{before:.1}"), &format!("{after:.1}")])).color(*theme.text_dim));
            }
        }
    }
}
