//! Cuts the pauses out of recordings, shown on the clips before it is done.

use super::App;
use super::widgets::slider;
use crate::i18n::{tr, trf};
use crate::model::{Clip, JOIN, db_to_gain, gain_to_db};
use crate::session::Source;
use crate::silence::{self, Rule, STEP};
use eframe::egui::*;

#[derive(Default)]
pub struct State {
    pub rule: Rule,
    /// Length of the fades at both ends of each part, in seconds.
    pub fade: f64,
    /// What the parts below were found with.
    made: Option<(Rule, Vec<Clip>)>,
    /// The parts to keep of each clip, in seconds from its start.
    pub parts: Vec<(u64, Vec<(f64, f64)>)>,
}

impl App {
    pub fn open_silence(&mut self) {
        self.quiet.made = None;
        let levels: Vec<f32> = self.selected_clips().iter().filter_map(|c| self.levels(c)).flatten().collect();
        self.quiet.rule.threshold = silence::suggest(&levels);
        self.dialog = Some(super::Dialog::Silence);
    }

    fn selected_clips(&self) -> Vec<Clip> {
        self.session.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| self.view.clips.contains(&c.id)).cloned().collect()
    }

    /// Peaks of a clip in dB, one for each `STEP`. None while it is still loading.
    fn levels(&self, c: &Clip) -> Option<Vec<f32>> {
        let Some(Source::Ready(s)) = self.session.sources.get(&c.source) else { return None };
        let gain = db_to_gain(c.gain_db);
        let at = |t: f64| ((c.offset + t) * c.speed * s.rate as f64).max(0.0) as usize;
        let count = (c.len / STEP).ceil() as usize;
        Some((0..count).map(|i| {
            let (from, to) = (i as f64 * STEP, (i + 1) as f64 * STEP);
            gain_to_db(s.range(at(from), at(to)).map_or(0.0, |[lo, hi]| hi.max(-lo)) * gain)
        }).collect())
    }

    fn find_silence(&mut self) {
        let clips = self.selected_clips();
        let rule = self.quiet.rule;
        if self.quiet.made.as_ref().is_some_and(|(r, c)| *r == rule && *c == clips) {
            return;
        }
        let parts: Vec<_> = clips.iter().map(|c| self.levels(c).map(|l| (c.id, silence::parts(&l, c.len, &rule)))).collect();
        // Something is still loading: look again next time.
        self.quiet.made = parts.iter().all(Option::is_some).then_some((rule, clips));
        self.quiet.parts = parts.into_iter().flatten().collect();
    }

    pub fn silence_dialog(&mut self, ui: &mut Ui) {
        ui.set_max_width(400.0);
        self.find_silence();
        ui.label(tr("Takes the parts out in which nobody sings. They are shown dark on the selected clips."));
        let rule = &mut self.quiet.rule;
        Grid::new("silence").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
            ui.label(tr("Silence is below"));
            slider(ui, &self.theme, &mut rule.threshold, -60.0..=-10.0, 1.0, Some((0, " dB")));
            ui.end_row();
            for (name, value, range) in [
                (tr("Shortest pause"), &mut rule.pause, 0.1..=3.0),
                (tr("Keep in front"), &mut rule.before, 0.0..=1.0),
                (tr("Keep behind"), &mut rule.after, 0.0..=1.0),
            ] {
                ui.label(name);
                slider(ui, &self.theme, value, range, 0.0, Some((2, " s")));
                ui.end_row();
            }
            ui.label(tr("Fade both ends")).on_hover_text(tr("Every part fades in and out over this time"));
            slider(ui, &self.theme, &mut self.quiet.fade, 0.0..=1.0, 0.0, Some((2, " s")));
            ui.end_row();
        });
        let len = |id: u64| self.quiet.made.iter().flat_map(|(_, c)| c).find(|c| c.id == id).map_or(0.0, |c| c.len);
        // A clip in which nothing is loud enough is left alone.
        let cut = self.quiet.parts.iter().filter(|(_, p)| !p.is_empty());
        let (mut parts, mut gone) = (0, 0.0);
        for (id, p) in cut {
            parts += p.len();
            gone += len(*id) - p.iter().map(|(a, b)| b - a).sum::<f64>();
        }
        let text = if self.view.clips.is_empty() {
            tr("Select the clips to cut.").into()
        } else if self.quiet.made.is_none() {
            tr("Loading...").into()
        } else if parts == 0 {
            tr("Nothing is louder than this. Choose a lower level.").into()
        } else if gone < 0.01 {
            tr("There are no pauses to cut.").into()
        } else {
            trf("{} parts stay, {} seconds are taken out", &[&parts, &format!("{gone:.1}")])
        };
        ui.label(text);
        ui.horizontal(|ui| {
            if ui.add_enabled(gone >= 0.01, Button::new(tr("Cut"))).clicked() {
                self.cut_silence();
                self.dialog = None;
            }
            if ui.button(tr("Cancel")).clicked() {
                self.dialog = None;
            }
        });
    }

    fn cut_silence(&mut self) {
        let parts = std::mem::take(&mut self.quiet.parts);
        let fade = self.quiet.fade;
        self.view.clips.clear();
        let project = &mut self.session.project;
        let mut next = project.next_id;
        for track in &mut project.tracks {
            for clip in std::mem::take(&mut track.clips) {
                let Some((_, parts)) = parts.iter().find(|(id, p)| *id == clip.id && !p.is_empty()) else {
                    track.clips.push(clip);
                    continue;
                };
                for (n, (from, to)) in parts.iter().copied().enumerate() {
                    let mut c = clip.clone();
                    if n > 0 {
                        next += 1;
                        c.id = next;
                    }
                    (c.start, c.offset, c.len) = (clip.start + from, clip.offset + from, to - from);
                    // What was the end of the clip keeps a longer fade; a cut gets at least a short one against clicks.
                    let (own, cut) = (fade.min(c.len / 2.0), fade.max(JOIN).min(c.len / 2.0));
                    c.fade_in = if from <= 0.0 { clip.fade_in.max(own).min(c.len) } else { cut };
                    c.fade_out = if to >= clip.len { clip.fade_out.max(own) } else { cut }.min(c.len - c.fade_in);
                    self.view.clips.push(c.id);
                    track.clips.push(c);
                }
            }
        }
        project.next_id = next;
    }

    /// Darkens what is about to be cut out of a clip.
    pub fn show_silence(&self, p: &Painter, clip: &Clip, body: Rect, lanes: Rect, shade: Color32) {
        if self.dialog != Some(super::Dialog::Silence) {
            return;
        }
        let Some((_, parts)) = self.quiet.parts.iter().find(|(id, parts)| *id == clip.id && !parts.is_empty()) else { return };
        let mut from = 0.0;
        for (a, b) in parts.iter().copied().chain([(clip.len, clip.len)]) {
            if a > from {
                p.rect_filled(Rect::from_x_y_ranges(self.view.x(lanes, clip.start + from)..=self.view.x(lanes, clip.start + a), body.y_range()), 0, shade);
            }
            from = b;
        }
    }
}
