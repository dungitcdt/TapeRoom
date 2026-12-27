//! Shows the notes of a sung clip, to move them one by one.

use super::App;
use super::theme::{Theme, digits, hair};
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::model::Clip;
use crate::notes::{Voice, Note, with_changes};
use crate::tuner::{KEYS, SCALES, nearest, note_name};
use eframe::egui::*;

/// Width of the piano at the left.
const PIANO: f32 = 40.0;
const BAR: f32 = 12.0;

#[derive(Default)]
pub struct State {
    pub clip: Option<u64>,
    /// Beginnings of the selected notes.
    pub chosen: Vec<f64>,
    key: usize,
    scale: usize,
    /// Points for a second, once it is known.
    zoom: f32,
    /// Time at the left edge, in the source.
    left: f64,
    /// Where a drag began and the shifts at that time.
    grab: Option<(f32, f64, Vec<(f64, f32)>)>,
    /// Left edge of the notes on the screen.
    #[cfg(test)]
    edge: f32,
    #[cfg(test)]
    bar: Option<Rect>,
    /// Scrolled away from the playhead by hand.
    away: bool,
    /// Corner of a frame that selects notes.
    frame: Option<Pos2>,
}

/// Times and pitches on the screen.
struct Place {
    rect: Rect,
    left: f64,
    zoom: f32,
    top: f32,
    row: f32,
}

impl Place {
    fn x(&self, t: f64) -> f32 {
        self.rect.left() + ((t - self.left) * self.zoom as f64) as f32
    }

    fn y(&self, pitch: f32) -> f32 {
        self.rect.top() + (self.top - pitch) * self.row
    }

    fn time(&self, x: f32) -> f64 {
        self.left + ((x - self.rect.left()) / self.zoom) as f64
    }
}

impl App {
    #[cfg(test)]
    pub fn notes_place(&self, t: f64) -> f32 {
        self.notes.edge + ((t - self.notes.left) * self.notes.zoom as f64) as f32
    }

    #[cfg(test)]
    pub fn notes_bar(&self) -> Rect {
        self.notes.bar.unwrap()
    }

    pub fn open_notes(&mut self, id: u64) {
        let old = std::mem::take(&mut self.notes);
        self.notes = State { clip: Some(id), key: old.key, scale: old.scale, ..Default::default() };
    }

    pub fn notes_window(&mut self, ctx: &Context) {
        let Some(clip) = self.notes.clip.and_then(|id| self.session.project.clip_mut(id).cloned()) else {
            self.notes.clip = None;
            return;
        };
        let theme = self.theme.clone();
        let mut open = true;
        let at = ctx.content_rect().center_top() + vec2(-420.0, 130.0);
        let window = Window::new("").default_size(vec2(840.0, 420.0)).min_size(vec2(520.0, 260.0)).default_pos(at);
        let title = format!("{} - {}", tr("Notes"), clip.name);
        tool_window(ctx, &theme, window, Id::unique("notes window"), &title, &mut open, |ui| match self.session.voice(&clip.source) {
            Some(heard) if heard.1.is_empty() => {
                ui.label(tr("No clear notes were found. This works for one voice at a time."));
                ui.allocate_space(ui.available_size());
            }
            Some(heard) => {
                let notes = with_changes(&heard.1, &clip.notes);
                self.note_tools(ui, &clip, &heard.1, &notes, &heard.0);
                ui.add_space(4.0);
                self.note_canvas(ui, &theme, &clip, &heard.1, &notes, &heard.0);
            }
            None => {
                ui.label(tr("Listening..."));
                ui.allocate_space(ui.available_size());
            }
        });
        if !open {
            self.notes.clip = None;
        }
    }

    /// Changes the selected notes, or all of the clip if none is selected.
    fn change_notes(&mut self, clip: &Clip, found: &[Note], notes: &[Note], change: impl Fn(&mut Note)) {
        let (from, to) = (clip.offset * clip.speed, (clip.offset + clip.len) * clip.speed);
        let chosen = &self.notes.chosen;
        let wanted = |n: &Note| if chosen.is_empty() { n.to > from && n.from < to } else { chosen.contains(&n.from) };
        let new = notes.iter().map(|n| {
            let mut n = *n;
            if wanted(&n) {
                change(&mut n);
            }
            n
        });
        // Only what differs from the recording is kept.
        let new = new.filter(|n| !found.contains(n)).collect();
        if let Some(c) = self.session.project.clip_mut(clip.id) {
            c.notes = new;
        }
    }

    /// Lets the selected notes sound as they were sung.
    pub fn reset_notes(&mut self) {
        let Some(clip) = self.notes.clip.and_then(|id| self.session.project.clip_mut(id).cloned()) else { return };
        let Some(heard) = self.session.voice(&clip.source) else { return };
        let notes = with_changes(&heard.1, &clip.notes);
        self.change_notes(&clip, &heard.1, &notes, |n| (n.shift, n.steady) = (0.0, 0.0));
    }

    fn note_tools(&mut self, ui: &mut Ui, clip: &Clip, found: &[Note], notes: &[Note], curve: &Voice) {
        ui.horizontal(|ui| {
            let s = &mut self.notes;
            ComboBox::from_id_salt("notes key").width(48.0).selected_text(KEYS[s.key]).show_ui(ui, |ui| {
                KEYS.iter().enumerate().for_each(|(i, k)| { ui.selectable_value(&mut s.key, i, *k); });
            });
            ComboBox::from_id_salt("notes scale").width(92.0).selected_text(SCALES[s.scale]).show_ui(ui, |ui| {
                SCALES.iter().enumerate().for_each(|(i, k)| { ui.selectable_value(&mut s.scale, i, *k); });
            });
            let (key, scale) = (s.key, s.scale);
            if ui.button(tr("Correct")).on_hover_text(tr("Moves the selected notes, or all of them, to the closest note of this scale")).clicked() {
                self.change_notes(clip, found, notes, |n| n.shift = nearest(n.sung, key, scale, None) as f32 - n.sung);
            }
            ui.separator();
            let first = notes.iter().find(|n| self.notes.chosen.is_empty() || self.notes.chosen.contains(&n.from));
            let mut steady = first.map_or(0.0, |n| n.steady * 100.0);
            ui.label(tr("Steady"));
            ui.spacing_mut().slider_width = 80.0;
            let r = ui.add(Slider::new(&mut steady, 0.0..=100.0).fixed_decimals(0).suffix("%")).on_hover_text(tr("Takes away the wavering of the selected notes, or of all of them"));
            if r.changed() {
                self.change_notes(clip, found, notes, |n| n.steady = steady / 100.0);
            }
            ui.separator();
            let at = clip.source_time(self.session.position());
            let here = notes.iter().find_map(|n| (n.from..n.to).contains(&at).then(|| n.split(at, curve)).flatten());
            if ui.add_enabled(here.is_some(), Button::new(tr("Split"))).on_hover_text(tr("Divides the note at the playhead")).clicked()
                && let (Some(two), Some(c)) = (here, self.session.project.clip_mut(clip.id))
            {
                c.notes.retain(|n| n.from != two[0].from);
                c.notes.extend(two);
                self.notes.chosen = vec![two[1].from];
            }
            if ui.add_enabled(!clip.notes.is_empty(), Button::new(tr("As sung"))).on_hover_text(tr("Takes back the changes of the selected notes, or of all of them")).clicked() {
                self.reset_notes();
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn note_canvas(&mut self, ui: &mut Ui, theme: &Theme, clip: &Clip, found: &[Note], notes: &[Note], curve: &Voice) {
        let (outer, _) = ui.allocate_exact_size(ui.available_size().max(vec2(400.0, 160.0 + BAR)), Sense::click_and_drag());
        let full = outer.with_max_y(outer.bottom() - BAR);
        let back = ui.interact(full, ui.scope_id().with("note canvas"), Sense::click_and_drag());
        let rect = full.with_min_x(full.left() + PIANO);
        // The corner belongs to the handle that resizes the window.
        let bar = rect.with_min_y(full.bottom()).with_max_y(outer.bottom()).with_max_x(rect.right() - 14.0);
        let (begin, end) = (clip.offset * clip.speed, (clip.offset + clip.len) * clip.speed);
        let long = (end - begin).max(0.1);
        let fit = rect.width() / long as f32;
        let s = &mut self.notes;
        if s.zoom == 0.0 {
            // Few enough seconds to take hold of a note, beginning at the playhead if it is inside.
            s.zoom = fit.max(90.0);
            let at = clip.source_time(self.session.position());
            s.left = if (begin..end).contains(&at) { at - 0.5 } else { begin };
        }
        let mut moved_view = false;
        if let Some(at) = back.hover_pos().filter(|_| ui.rect_contains_pointer(outer)) {
            let (delta, zoom) = ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta), i.zoom_delta()));
            let t = s.left + ((at.x - rect.left()) / s.zoom) as f64;
            moved_view |= delta != Vec2::ZERO || zoom != 1.0;
            s.zoom = (s.zoom * zoom).clamp(fit.min(90.0), 1200.0);
            s.left = t - ((at.x - rect.left()) / s.zoom) as f64 - ((delta.x + delta.y) / s.zoom) as f64;
        }
        let playhead = clip.source_time(self.session.position());
        #[cfg(test)]
        ((s.edge, s.bar) = (rect.left(), Some(bar)));
        let seen = (rect.width() / s.zoom) as f64;
        let mut from = s.left.min(end - seen).max(begin) - begin;
        moved_view |= scroll_bar(ui, theme, bar, &mut from, seen, end - begin, tr("Scroll through time"));
        s.left = begin + from;
        // Someone who scrolled away is left there until the playhead is seen again.
        let visible = (s.left..s.left + seen).contains(&playhead);
        if moved_view || visible || !self.session.playing() {
            s.away = moved_view && !visible;
        }
        if self.session.playing() && !s.away && s.grab.is_none() && (begin..end).contains(&playhead) && !(s.left..s.left + seen * 0.95).contains(&playhead) {
            s.left = playhead - seen * 0.05;
        }
        s.left = s.left.min(end - seen).max(begin);

        let mine: Vec<&Note> = notes.iter().filter(|n| n.to > begin && n.from < end).collect();
        // Enough room around the notes as they were sung, so nothing moves while dragging.
        let low = mine.iter().map(|n| n.sung).fold(f32::MAX, f32::min);
        let high = mine.iter().map(|n| n.sung).fold(f32::MIN, f32::max);
        let (low, high) = if mine.is_empty() { (55.0, 67.0) } else { (low.floor() - 4.0, high.ceil() + 4.0) };
        let place = Place { rect, left: s.left, zoom: s.zoom, top: high + 0.5, row: rect.height() / (high - low + 1.0) };

        let p = ui.painter().with_clip_rect(full);
        p.rect_filled(full, theme.corner(), *theme.lane);
        let mut first = true;
        for n in low as i32..=high as i32 {
            let y = place.y(n as f32);
            let row = rect.with_min_y(y - place.row / 2.0).with_max_y(y + place.row / 2.0);
            let black = KEYS[n.rem_euclid(12) as usize].len() > 1;
            if black {
                p.rect_filled(row, 0, mix(*theme.lane, Color32::BLACK, if theme.dark { 0.25 } else { 0.06 }));
            }
            p.hline(rect.x_range(), row.bottom(), hair(theme.text_dim.gamma_multiply(0.12)));
            let key = row.with_min_x(full.left()).with_max_x(rect.left() - 1.0);
            p.rect_filled(key, 0, if black { Color32::from_gray(38) } else { Color32::from_gray(222) });
            // Every C, or every key where there is room.
            if place.row >= 11.0 || n.rem_euclid(12) == 0 || std::mem::take(&mut first) {
                let ink = Color32::from_gray(if black { 200 } else { 40 });
                p.text(key.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, note_name(n), digits(place.row.clamp(8.0, 10.0)), ink);
            }
        }
        let p = p.with_clip_rect(rect);
        // What lies outside the clip is not heard.
        for (a, b) in [(rect.left(), place.x(begin)), (place.x(end), rect.right())] {
            if b > a {
                p.rect_filled(Rect::from_x_y_ranges(a..=b, rect.y_range()), 0, Color32::from_black_alpha(70));
            }
        }

        let (add, free) = ui.input(|i| (i.modifiers.command || i.modifiers.shift, i.modifiers.alt));
        let mut moved = None;
        for n in &mine {
            let x = place.x(n.from)..=place.x(n.to) - 1.0;
            if *x.end() < rect.left() || *x.start() > rect.right() {
                continue;
            }
            let y = place.y(n.pitch());
            let half = (place.row * 0.42).max(4.0);
            let body = Rect::from_x_y_ranges(x, y - half..=y + half);
            let on = self.notes.chosen.contains(&n.from);
            let changed = n.shift != 0.0 || n.steady != 0.0;
            let r = ui.interact(body.intersect(rect), ui.scope_id().with(("note", n.from.to_bits())), Sense::click_and_drag());
            let name = note_name(n.pitch().round() as i32);
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &name));
            let color = if changed { *theme.accent } else { *theme.text_dim };
            p.rect_filled(body, 4, mix(*theme.lane, color, if on { 0.75 } else if r.hovered() { 0.55 } else { 0.42 }));
            if on {
                p.rect_stroke(body, 4, hair(*theme.text), StrokeKind::Inside);
            }
            if changed {
                // Where it was sung.
                let old = Rect::from_x_y_ranges(body.x_range(), place.y(n.sung) - half..=place.y(n.sung) + half);
                p.rect_stroke(old, 4, hair(theme.text_dim.gamma_multiply(0.6)), StrokeKind::Inside);
            }
            if r.hovered() || r.dragged() {
                ui.set_cursor_icon(CursorIcon::ResizeVertical);
            }
            if r.clicked() || r.drag_started() && !on {
                let chosen = &mut self.notes.chosen;
                match (add, on) {
                    (true, true) => chosen.retain(|f| *f != n.from),
                    (true, false) => chosen.push(n.from),
                    _ => *chosen = vec![n.from],
                }
            }
            if r.double_clicked() {
                self.notes.chosen = vec![n.from];
                moved = Some((n.pitch().round() - n.sung - n.shift, notes.iter().filter(|m| m.from == n.from).map(|m| (m.from, m.shift)).collect()));
            }
            if r.drag_started() && let Some(at) = ui.input(|i| i.pointer.press_origin()) {
                let all = notes.iter().filter(|m| self.notes.chosen.contains(&m.from)).map(|m| (m.from, m.shift)).collect();
                self.notes.grab = Some((at.y, n.from, all));
            }
            if r.dragged() && let (Some(at), Some((from, held, all))) = (r.interact_pointer_pos(), &self.notes.grab) {
                let mut by = (from - at.y) / place.row;
                // The note that is held lands on a key, the others go along with it.
                if let Some((_, shift)) = all.iter().find(|(f, _)| f == held).filter(|_| !free) {
                    let old = n.sung + shift;
                    by = if by.abs() < 0.3 { 0.0 } else { (old + by).round() - old };
                }
                moved = Some((by, all.clone()));
            }
            if r.drag_stopped() {
                self.notes.grab = None;
            }
            let cents = |v: f32| { let c = ((v - v.round()) * 100.0).round(); if c == 0.0 { note_name(v.round() as i32) } else { format!("{} {c:+} ct", note_name(v.round() as i32)) } };
            r.on_hover_text(if changed { trf("{}, sung as {}", &[&cents(n.pitch()), &cents(n.sung)]) } else { cents(n.sung) });
        }
        if let Some((by, all)) = moved {
            let all: Vec<(f64, f32)> = all;
            self.change_notes(clip, found, notes, |n| {
                if let Some((_, shift)) = all.iter().find(|(f, _)| *f == n.from) {
                    n.shift = (shift + by).clamp(-12.0, 12.0);
                }
            });
        }

        // The voice itself, as it will be heard.
        let range = (place.time(rect.left()) / curve.step).max(0.0) as usize..((place.time(rect.right()) / curve.step).max(0.0) as usize + 2).min(curve.pitch.len());
        let mut line: Vec<Pos2> = vec![];
        let mut n = 0;
        for i in range {
            let t = i as f64 * curve.step;
            while n + 1 < notes.len() && notes[n].to <= t {
                n += 1;
            }
            let v = curve.pitch[i];
            let end = v.is_nan() || line.last().is_some_and(|l| (l.y - place.y(v)).abs() > place.row * 6.0);
            if end && line.len() > 1 {
                p.add(Shape::line(std::mem::take(&mut line), Stroke::new(1.3, *theme.text)));
            }
            if v.is_nan() {
                line.clear();
                continue;
            }
            let by = notes.get(n).filter(|n| (n.from..n.to).contains(&t)).map_or(0.0, |n| n.shift + n.steady * (n.sung - v).clamp(-1.5, 1.5));
            line.push(pos2(place.x(t), place.y(v + by)));
        }
        if line.len() > 1 {
            p.add(Shape::line(line, Stroke::new(1.3, *theme.text)));
        }
        p.vline(place.x(playhead), rect.y_range(), Stroke::new(1.0, *theme.playhead));

        if back.clicked() && let Some(at) = back.interact_pointer_pos() {
            self.notes.chosen.clear();
            let t = place.time(at.x.max(rect.left())) / clip.speed - clip.offset + clip.start;
            self.session.seek(t.max(0.0));
        }
        if back.drag_started() {
            self.notes.frame = ui.input(|i| i.pointer.press_origin());
        }
        if let (Some(from), Some(to)) = (self.notes.frame, ui.input(|i| i.pointer.latest_pos())) {
            let area = Rect::from_two_pos(from, to);
            p.rect(area, 0, theme.accent.gamma_multiply(0.12), hair(*theme.accent), StrokeKind::Inside);
            let hit = |n: &&&Note| area.intersects(Rect::from_x_y_ranges(place.x(n.from)..=place.x(n.to), place.y(n.pitch() + 0.4)..=place.y(n.pitch() - 0.4)));
            self.notes.chosen = mine.iter().filter(hit).map(|n| n.from).collect();
            if !ui.input(|i| i.pointer.any_down()) {
                self.notes.frame = None;
            }
        }
    }
}
