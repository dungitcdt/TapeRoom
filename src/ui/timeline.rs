//! The arrange view: ruler, video lane, track headers and clips.

use super::App;
use super::theme::Theme;
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::media::AudioSource;
use crate::model::*;
use crate::session::{Chain, Source};
use eframe::egui::*;

const HEADER: f32 = 236.0;
const RULER: f32 = 30.0;
const VIDEO: f32 = 46.0;
const TRACK: f32 = 96.0;
const CLIP_TITLE: f32 = 16.0;
/// Shortest clip that editing can produce, in seconds.
const MIN_CLIP: f64 = 0.01;

pub struct View {
    /// Pixels per second.
    pub zoom: f64,
    /// Seconds at the left edge.
    pub left: f64,
    pub top: f32,
    pub snap: bool,
    pub clip: Option<u64>,
    pub track: Option<u64>,
    drag: Option<Drag>,
    width: f32,
    pub follow: bool,
}

impl Default for View {
    fn default() -> Self {
        View { zoom: 60.0, left: 0.0, top: 0.0, snap: true, clip: None, track: None, drag: None, width: 800.0, follow: true }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Grip {
    Body,
    Left,
    Right,
    FadeIn,
    FadeOut,
}

struct Drag {
    grip: Grip,
    clip: Clip,
    /// Pointer position when the drag began.
    from: Pos2,
}

impl View {
    fn x(&self, area: Rect, t: f64) -> f32 {
        area.left() + ((t - self.left) * self.zoom) as f32
    }
    fn time(&self, area: Rect, x: f32) -> f64 {
        self.left + (x - area.left()) as f64 / self.zoom
    }

    /// Zooms while keeping the time under `anchor` (0 to 1 across) in place.
    pub fn zoom_by(&mut self, factor: f64, anchor: f64) {
        let t = self.left + anchor * self.width as f64 / self.zoom;
        self.zoom = (self.zoom * factor).clamp(0.5, 20_000.0);
        self.left = (t - anchor * self.width as f64 / self.zoom).max(0.0);
    }

    pub fn fit(&mut self, seconds: f64) {
        self.left = 0.0;
        self.zoom = (self.width as f64 * 0.95 / seconds.max(1.0)).clamp(0.5, 20_000.0);
    }

    /// Grid line spacing in beats, wide enough to read.
    fn grid(&self, p: &Project) -> f64 {
        let beat = 60.0 / p.bpm * self.zoom;
        let bar = p.beats_per_bar as f64;
        let steps = [0.25, 0.5, 1.0].into_iter().chain((0..14).map(|n| bar * f64::from(1 << n)));
        steps.into_iter().find(|s| s * beat >= 14.0).unwrap_or(bar * 16384.0)
    }

    pub fn snapped(&self, t: f64, p: &Project, free: bool) -> f64 {
        if !self.snap || free {
            return t.max(0.0);
        }
        let step = self.grid(p) * 60.0 / p.bpm;
        ((t / step).round() * step).max(0.0)
    }
}

impl App {
    pub fn timeline(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        ui.painter().rect_filled(full, 0, *theme.background);
        let lanes = Rect::from_min_max(full.min + vec2(HEADER, RULER), full.max);
        self.view.width = lanes.width().max(50.0);
        let position = self.session.position();
        self.scroll(ui, full, lanes, position);

        let ruler = Rect::from_min_max(pos2(lanes.left(), full.top()), pos2(full.right(), lanes.top()));
        let mut y = lanes.top() - self.view.top;
        if self.session.project.video.is_some() {
            self.video_lane(ui, &theme, Rect::from_x_y_ranges(full.x_range(), y..=y + VIDEO), lanes);
            y += VIDEO + 1.0;
        }
        let first_track = y;
        let mut remove = None;
        for i in 0..self.session.project.tracks.len() {
            let row = Rect::from_x_y_ranges(full.x_range(), y..=y + TRACK);
            y += TRACK + 1.0;
            if row.intersects(full.with_min_y(lanes.top())) {
                self.track_lane(ui, &theme, i, row, lanes, first_track);
                if self.track_header(ui, &theme, i, row.with_max_x(full.left() + HEADER - 1.0), full.with_min_y(lanes.top())) {
                    remove = Some(i);
                }
            }
        }
        if let Some(i) = remove {
            self.session.project.tracks.remove(i);
        }
        let add = Rect::from_min_size(pos2(full.left() + 10.0, y + 10.0), vec2(HEADER - 24.0, 28.0));
        if add.bottom() < full.bottom() + 40.0 {
            let mut b = child(ui, add, full.with_min_y(lanes.top()));
            if b.add_sized(add.size(), Button::new(tr("Add track"))).clicked() {
                let id = self.session.project.add_track().id;
                self.view.track = Some(id);
            }
        }
        self.ruler(ui, &theme, ruler, full.with_min_x(lanes.left()));
        ui.painter().rect_filled(Rect::from_min_size(full.min, vec2(HEADER, RULER)), 0, *theme.panel);

        // The playhead covers everything but the headers.
        let x = self.view.x(lanes, position);
        if lanes.x_range().contains(x) {
            ui.painter().vline(x, full.top() + 14.0..=full.bottom(), Stroke::new(1.5, *theme.playhead));
            let tip = pos2(x, full.top() + 20.0);
            let head = vec![tip + vec2(-5.0, -8.0), tip + vec2(5.0, -8.0), tip];
            ui.painter().add(Shape::convex_polygon(head, *theme.playhead, Stroke::NONE));
        }
        if !ui.input(|i| i.pointer.any_down()) {
            self.view.drag = None;
        }
        self.content_height = y + 60.0 + self.view.top - lanes.top();
    }

    fn scroll(&mut self, ui: &Ui, full: Rect, lanes: Rect, position: f64) {
        if ui.rect_contains_pointer(full) {
            let (delta, zoom, at) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                let anchor = at.map_or(0.5, |p| ((p.x - lanes.left()) / lanes.width()).clamp(0.0, 1.0));
                self.view.zoom_by(zoom as f64, anchor as f64);
            }
            self.view.left = (self.view.left - delta.x as f64 / self.view.zoom).max(0.0);
            self.view.top -= delta.y;
        }
        let room = (self.content_height - lanes.height()).max(0.0);
        self.view.top = self.view.top.clamp(0.0, room);
        // Turn the page when the playhead reaches the edge.
        let span = lanes.width() as f64 / self.view.zoom;
        if self.view.follow
            && self.session.playing()
            && self.view.drag.is_none()
            && !(self.view.left..self.view.left + span * 0.95).contains(&position)
        {
            self.view.left = (position - span * 0.05).max(0.0);
        }
    }

    fn ruler(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, area: Rect) {
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 0, *theme.panel);
        let project = &self.session.project;
        let view = &self.view;
        if project.looping {
            let band = Rect::from_x_y_ranges(
                view.x(area, project.loop_start)..=view.x(area, project.loop_end),
                rect.top()..=rect.top() + 6.0,
            );
            p.rect_filled(band, 0, *theme.accent);
        }
        let beat = 60.0 / project.bpm;
        let step = view.grid(project);
        let bar = project.beats_per_bar as f64;
        let mut n = (view.left / beat / step).floor();
        let mut free_from = f32::MIN;
        loop {
            let b = n * step;
            let x = view.x(area, b * beat);
            if x > rect.right() {
                break;
            }
            let whole = (b / bar).fract().abs() < 1e-6;
            p.vline(x, rect.bottom() - if whole { 10.0 } else { 5.0 }..=rect.bottom(), Stroke::new(1.0, *theme.text_dim));
            if whole && x >= free_from {
                let text = format!("{}", (b / bar) as i64 + 1);
                let r = p.text(pos2(x + 4.0, rect.top() + 7.0), Align2::LEFT_TOP, text, FontId::proportional(12.0), *theme.text_dim);
                free_from = r.right() + 22.0;
            }
            n += 1.0;
        }
        p.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, *theme.outline));

        let r = ui.interact(rect, ui.scope_id().with("ruler"), Sense::click_and_drag());
        let r = r.on_hover_text(tr("Click to move the playhead. Shift+drag to set the loop."));
        let free = ui.input(|i| i.modifiers.alt);
        let shift = ui.input(|i| i.modifiers.shift);
        if let Some(at) = r.interact_pointer_pos() {
            let t = self.view.snapped(self.view.time(area, at.x), &self.session.project, free);
            if r.drag_started() && shift {
                self.loop_anchor = Some(t);
            }
            if let Some(anchor) = self.loop_anchor {
                let project = &mut self.session.project;
                (project.loop_start, project.loop_end) = (anchor.min(t), anchor.max(t));
                project.looping = project.loop_end > project.loop_start;
            } else if r.is_pointer_button_down_on() || r.clicked() {
                self.session.seek(t);
            }
        }
        if !r.is_pointer_button_down_on() {
            self.loop_anchor = None;
        }
    }

    fn grid(&self, p: &Painter, theme: &Theme, row: Rect, lanes: Rect) {
        let project = &self.session.project;
        let beat = 60.0 / project.bpm;
        let step = self.view.grid(project);
        let mut n = (self.view.left / beat / step).floor();
        loop {
            let x = self.view.x(lanes, n * step * beat);
            if x > lanes.right() {
                break;
            }
            let whole = (n * step / project.beats_per_bar as f64).fract().abs() < 1e-6;
            p.vline(x, row.y_range(), Stroke::new(1.0, if whole { *theme.grid_bar } else { *theme.grid }));
            n += 1.0;
        }
        if project.looping {
            let x = self.view.x(lanes, project.loop_start)..=self.view.x(lanes, project.loop_end);
            p.rect_filled(Rect::from_x_y_ranges(x, row.y_range()), 0, theme.accent.gamma_multiply(0.08));
        }
    }

    fn video_lane(&mut self, ui: &mut Ui, theme: &Theme, row: Rect, lanes: Rect) {
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        p.rect_filled(lane, 0, *theme.lane);
        self.grid(&p, theme, lane, lanes);
        let Some(video) = self.session.project.video.clone() else { return };
        let name = video.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let x = self.view.x(lanes, video.start)..=self.view.x(lanes, video.start + video.len);
        let rect = Rect::from_x_y_ranges(x, lane.top() + 4.0..=lane.bottom() - 4.0);
        p.rect_filled(rect, theme.corner(), theme.text_dim.gamma_multiply(0.35));
        let text = p.with_clip_rect(rect.intersect(lanes));
        text.text(pos2(rect.left().max(lanes.left()) + 8.0, rect.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(12.0), *theme.text);
        let r = ui.interact(rect.intersect(lanes), ui.scope_id().with("video"), Sense::click_and_drag()).on_hover_text(&name);
        let id = r.id.with("from");
        if r.drag_started() {
            ui.data_mut(|d| d.insert_temp(id, (video.start, r.interact_pointer_pos().map_or(0.0, |p| p.x))));
        }
        if let (true, Some((start, from)), Some(at)) =
            (r.dragged(), ui.data(|d| d.get_temp::<(f64, f32)>(id)), r.interact_pointer_pos())
        {
            let free = ui.input(|i| i.modifiers.alt);
            let t = self.view.snapped(start + (at.x - from) as f64 / self.view.zoom, &self.session.project, free);
            self.session.project.video.as_mut().unwrap().start = t;
        }
        let head = row.with_max_x(lanes.left() - 1.0);
        let mut ui = child(ui, head.shrink2(vec2(10.0, 8.0)), head.intersect(ui.clip_rect().with_min_y(lanes.top())));
        ui.painter().rect_filled(head, 0, *theme.panel);
        ui.horizontal_centered(|ui| {
            ui.strong(tr("Video"));
            ui.toggle_value(&mut self.show_video, tr("Preview"));
            if ui.button(tr("Remove")).clicked() {
                self.session.project.video = None;
            }
        });
    }

    /// Returns true if the user removed the track.
    fn track_header(&mut self, ui: &mut Ui, theme: &Theme, index: usize, rect: Rect, clip: Rect) -> bool {
        let id = self.session.project.tracks[index].id;
        let selected = self.view.track == Some(id);
        let bg = ui.interact(rect.intersect(clip), ui.scope_id().with(("head", id)), Sense::click());
        if bg.clicked() {
            self.view.track = Some(id);
        }
        let mut ui = child(ui, rect.shrink2(vec2(12.0, 7.0)), clip.intersect(rect));
        let p = ui.painter().clone();
        p.rect_filled(rect, 0, if selected { *theme.control } else { *theme.panel });
        let inputs = self.input_choices();
        let mut remove = false;
        let mut link = false;
        let track = &mut self.session.project.tracks[index];
        p.rect_filled(rect.with_max_x(rect.left() + 5.0), 0, theme.track(track.color));
        let name = track.name.clone();
        ui.spacing_mut().item_spacing = vec2(5.0, 6.0);
        ui.horizontal(|ui| {
            let edit = TextEdit::singleline(&mut track.name).frame(Frame::NONE).desired_width(88.0);
            if ui.add(edit).on_hover_text(tr("Track name")).gained_focus() {
                self.view.track = Some(id);
            }
            letter_toggle(ui, theme, "M", &mut track.mute, *theme.mute, tr("Mute"));
            letter_toggle(ui, theme, "S", &mut track.solo, *theme.solo, tr("Solo"));
            letter_toggle(ui, theme, "R", &mut track.armed, *theme.record, tr("Arm for recording"));
        });
        ui.horizontal(|ui| {
            ComboBox::from_id_salt(("input", id)).width(118.0).truncate().selected_text(track.input.label()).show_ui(ui, |ui| {
                for (input, label) in &inputs {
                    if ui.selectable_value(&mut track.input, *input, label).clicked() && *input == Input::App {
                        link = true;
                    }
                }
            });
            letter_toggle(ui, theme, "I", &mut track.monitor, *theme.play, tr("Hear the input live"));
            ui.menu_button("...", |ui| {
                if ui.button(tr("Next colour")).clicked() {
                    track.color += 1;
                }
                if ui.button(tr("Delete track")).clicked() {
                    remove = true;
                }
            });
        });
        ui.horizontal(|ui| {
            fader(ui, theme, &mut track.volume_db, vec2(112.0, 14.0), &trf("{} volume", &[&name]));
            self.meters.show(ui, theme, id, vec2(86.0, 12.0));
        });
        if link && self.session.config.linked_app.is_empty() {
            self.dialog = Some(super::Dialog::LinkApp);
        }
        bg.context_menu(|ui| {
            if ui.button(tr("Add effect...")).clicked() {
                self.browse_plugins(Chain::Track(id));
            }
            if ui.button(tr("Delete track")).clicked() {
                remove = true;
            }
        });
        remove
    }

    fn track_lane(&mut self, ui: &mut Ui, theme: &Theme, index: usize, row: Rect, lanes: Rect, first_track: f32) {
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        p.rect_filled(lane, 0, *theme.lane);
        self.grid(&p, theme, lane, lanes);
        let track = self.session.project.tracks[index].clone();
        let bg = ui.interact(lane.intersect(lanes), ui.scope_id().with(("lane", track.id)), Sense::click());
        if bg.clicked() {
            self.view.clip = None;
            self.view.track = Some(track.id);
            if let Some(at) = bg.interact_pointer_pos() {
                let t = self.view.time(lanes, at.x);
                self.session.seek(self.view.snapped(t, &self.session.project, ui.input(|i| i.modifiers.alt)));
            }
        }
        let color = theme.track(track.color);
        for clip in &track.clips {
            let x = self.view.x(lanes, clip.start)..=self.view.x(lanes, clip.end());
            let rect = Rect::from_x_y_ranges(x, lane.top() + 3.0..=lane.bottom() - 3.0);
            if rect.intersects(lanes) {
                self.draw_clip(&p, theme, clip, rect, lanes, color, track.mute);
                self.edit_clip(ui, clip, &track, rect, lanes, first_track);
            }
        }
        if let Some(rec) = &self.session.recording
            && let Some((_, peaks)) = rec.tracks.iter().find(|(id, _)| *id == track.id)
            && let Some(start) = rec.start()
        {
            let peaks = peaks.lock().unwrap();
            let start = start - rec.latency();
            let end = start + peaks.len() as f64 * rec.seconds_per_peak();
            let rect = Rect::from_x_y_ranges(
                self.view.x(lanes, start + rec.latency())..=self.view.x(lanes, end),
                lane.top() + 3.0..=lane.bottom() - 3.0,
            );
            p.rect_filled(rect, theme.corner(), theme.record.gamma_multiply(0.3));
            let view = &self.view;
            waveform(&p, rect.intersect(lanes), *theme.record, 1.0, |x| {
                let at = |x: f32| ((view.time(lanes, x) - start) / rec.seconds_per_peak()).max(0.0) as usize;
                let (a, b) = (at(x), at(x + 1.0).max(at(x) + 1).min(peaks.len()));
                peaks.get(a..b)?.iter().copied().reduce(crate::media::widen)
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(&self, p: &Painter, theme: &Theme, clip: &Clip, rect: Rect, lanes: Rect, color: Color32, muted: bool) {
        let selected = self.view.clip == Some(clip.id);
        let fade = if muted { 0.4 } else { 1.0 };
        p.rect_filled(rect, theme.corner(), color.gamma_multiply(0.28 * fade));
        let title = rect.with_max_y(rect.top() + CLIP_TITLE);
        p.rect_filled(title, theme.corner(), color.gamma_multiply(fade));
        let seen = rect.intersect(lanes);
        let missing = matches!(self.session.sources.get(&clip.source), Some(Source::Failed));
        let label = if missing { format!("{}: {}", tr("File missing"), clip.name) } else { clip.name.clone() };
        // Black or white, whichever reads better on the track colour.
        let [r, g, b, _] = color.to_array();
        let bright = r as u32 * 3 + g as u32 * 6 + b as u32 > 1300;
        let ink = if bright { Color32::from_gray(20) } else { Color32::from_gray(250) };
        p.with_clip_rect(title.intersect(lanes)).text(pos2(seen.left() + 6.0, title.center().y), Align2::LEFT_CENTER, label, FontId::proportional(11.5), ink);
        let body = Rect::from_min_max(pos2(seen.left(), title.bottom() + 1.0), seen.max);
        match self.session.sources.get(&clip.source) {
            Some(Source::Ready(s)) => {
                let view = &self.view;
                let rate = s.rate as f64;
                let gain = db_to_gain(clip.gain_db);
                let source: &AudioSource = s;
                waveform(p, body, color.gamma_multiply(fade), gain, |x| {
                    let at = |x: f32| ((view.time(lanes, x) - clip.start + clip.offset) * rate).max(0.0) as usize;
                    source.range(at(x), at(x + 1.0))
                });
            }
            Some(Source::Loading) => {
                p.text(body.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, tr("Loading..."), FontId::proportional(12.0), *theme.text_dim);
            }
            _ => {}
        }
        let line = Stroke::new(1.5, *theme.text);
        let (fi, fo) = (self.view.x(lanes, clip.start + clip.fade_in), self.view.x(lanes, clip.end() - clip.fade_out));
        let (top, bottom) = (title.bottom(), rect.bottom());
        if clip.fade_in > 0.0 {
            p.line_segment([pos2(rect.left(), bottom), pos2(fi, top)], line);
        }
        if clip.fade_out > 0.0 {
            p.line_segment([pos2(fo, top), pos2(rect.right(), bottom)], line);
        }
        if selected {
            p.rect_stroke(rect, theme.corner(), Stroke::new(2.0, *theme.text), StrokeKind::Inside);
            for x in [fi.max(rect.left() + 4.0), fo.min(rect.right() - 4.0)] {
                p.circle_filled(pos2(x, top), 4.0, *theme.text);
            }
        }
    }

    fn edit_clip(&mut self, ui: &mut Ui, clip: &Clip, track: &Track, rect: Rect, lanes: Rect, first_track: f32) {
        let base = ui.scope_id().with(("clip", clip.id));
        let edge = (rect.width() / 4.0).min(7.0);
        let y = rect.top() + CLIP_TITLE;
        let fade_x = [self.view.x(lanes, clip.start + clip.fade_in), self.view.x(lanes, clip.end() - clip.fade_out)];
        let mut grips = vec![
            (Grip::Body, rect),
            (Grip::Left, rect.with_max_x(rect.left() + edge)),
            (Grip::Right, rect.with_min_x(rect.right() - edge)),
        ];
        if self.view.clip == Some(clip.id) && rect.width() > 30.0 {
            let dot = |x: f32| Rect::from_center_size(pos2(x, y), vec2(14.0, 12.0));
            grips.push((Grip::FadeIn, dot(fade_x[0].max(rect.left() + 4.0))));
            grips.push((Grip::FadeOut, dot(fade_x[1].min(rect.right() - 4.0))));
        }
        for (grip, area) in grips {
            let area = area.intersect(lanes);
            if !area.is_positive() {
                continue;
            }
            let r = ui.interact(area, base.with(grip as u8), Sense::click_and_drag());
            if r.hovered() || r.dragged() {
                ui.set_cursor_icon(match grip {
                    Grip::Body => CursorIcon::Grab,
                    Grip::Left | Grip::Right => CursorIcon::ResizeHorizontal,
                    _ => CursorIcon::PointingHand,
                });
            }
            if r.clicked() || r.drag_started() || r.secondary_clicked() {
                self.view.clip = Some(clip.id);
                self.view.track = Some(track.id);
            }
            if r.clicked() && let Some(at) = r.interact_pointer_pos() {
                let t = self.view.time(lanes, at.x);
                self.session.seek(self.view.snapped(t, &self.session.project, ui.input(|i| i.modifiers.alt)));
            }
            if r.drag_started() && let Some(from) = ui.input(|i| i.pointer.press_origin()) {
                self.view.drag = Some(Drag { grip, clip: clip.clone(), from });
            }
            if r.dragged() && let Some(at) = r.interact_pointer_pos() {
                self.drag_clip(clip.id, at, ui.input(|i| i.modifiers.alt), first_track);
            }
            if grip == Grip::Body {
                r.context_menu(|ui| self.clip_menu(ui, clip.id));
            }
        }
    }

    fn drag_clip(&mut self, id: u64, at: Pos2, free: bool, first_track: f32) {
        let Some(drag) = self.view.drag.as_ref().filter(|d| d.clip.id == id) else { return };
        let was = drag.clip.clone();
        let moved = (at.x - drag.from.x) as f64 / self.view.zoom;
        let grip = drag.grip;
        let source_len = match self.session.sources.get(&was.source) {
            Some(Source::Ready(s)) => s.duration(),
            _ => was.offset + was.len,
        };
        let project = &self.session.project;
        let start = self.view.snapped(was.start + moved, project, free);
        let end = self.view.snapped(was.end() + moved, project, free);
        let Some(clip) = self.session.project.clip_mut(id) else { return };
        match grip {
            Grip::Body => {
                clip.start = start;
                let row = ((at.y - first_track) / (TRACK + 1.0)).floor();
                let tracks = &mut self.session.project.tracks;
                if row >= 0.0 && (row as usize) < tracks.len() {
                    let from = tracks.iter().position(|t| t.clips.iter().any(|c| c.id == id)).unwrap();
                    if from != row as usize {
                        let i = tracks[from].clips.iter().position(|c| c.id == id).unwrap();
                        let clip = tracks[from].clips.remove(i);
                        tracks[row as usize].clips.push(clip);
                        self.view.track = Some(tracks[row as usize].id);
                    }
                }
            }
            Grip::Left => {
                let start = start.max(was.start - was.offset).min(was.end() - MIN_CLIP).max(0.0);
                clip.start = start;
                clip.offset = was.offset + start - was.start;
                clip.len = was.end() - start;
                clip.fade_in = was.fade_in.min(clip.len);
            }
            Grip::Right => {
                clip.len = (end - was.start).max(MIN_CLIP).min(source_len - was.offset);
                clip.fade_out = was.fade_out.min(clip.len);
            }
            Grip::FadeIn => clip.fade_in = (was.fade_in + moved).clamp(0.0, was.len - was.fade_out),
            Grip::FadeOut => clip.fade_out = (was.fade_out - moved).clamp(0.0, was.len - was.fade_in),
        }
    }

    fn clip_menu(&mut self, ui: &mut Ui, id: u64) {
        if ui.button(tr("Split at playhead")).clicked() {
            self.split();
        }
        if ui.button(tr("Duplicate")).clicked() {
            self.duplicate_clip();
        }
        if let Some(clip) = self.session.project.clip_mut(id) {
            ui.horizontal(|ui| {
                ui.label(tr("Clip gain"));
                ui.add(DragValue::new(&mut clip.gain_db).range(-40.0..=24.0).speed(0.1).fixed_decimals(1).suffix(" dB"));
            });
        }
        if ui.button(tr("Delete clip")).clicked() {
            self.delete_clip();
        }
    }

    /// Splits the selected clip, or every clip under the playhead.
    pub fn split(&mut self) {
        let t = self.session.position();
        let project = &mut self.session.project;
        let only = self.view.clip.filter(|id| project.clip_mut(*id).is_some_and(|c| c.start < t && t < c.end()));
        let mut next = project.next_id;
        for track in &mut project.tracks {
            let mut parts = vec![];
            for clip in track.clips.iter_mut().filter(|c| only.is_none_or(|id| id == c.id)) {
                if let Some(right) = clip.split(t, next + 1) {
                    next += 1;
                    parts.push(right);
                }
            }
            track.clips.extend(parts);
        }
        project.next_id = next;
    }

    pub fn delete_clip(&mut self) {
        if let Some(id) = self.view.clip.take() {
            for t in &mut self.session.project.tracks {
                t.clips.retain(|c| c.id != id);
            }
        }
    }

    pub fn duplicate_clip(&mut self) {
        let Some(id) = self.view.clip else { return };
        let new = self.session.project.new_id();
        for t in &mut self.session.project.tracks {
            if let Some(c) = t.clips.iter().find(|c| c.id == id) {
                let copy = Clip { id: new, start: c.end(), ..c.clone() };
                t.clips.push(copy);
                self.view.clip = Some(new);
                return;
            }
        }
    }
}

/// Draws one min/max line per pixel column.
fn waveform(p: &Painter, rect: Rect, color: Color32, gain: f32, level: impl Fn(f32) -> Option<[f32; 2]>) {
    if !rect.is_positive() {
        return;
    }
    let mid = rect.center().y;
    let half = rect.height() / 2.0 - 1.0;
    let mut lines = vec![];
    let mut x = rect.left().floor();
    while x < rect.right() {
        if let Some([lo, hi]) = level(x) {
            let y = |v: f32| mid - (v * gain).clamp(-1.0, 1.0) * half;
            // At least a hairline, so silence still shows as a line.
            let (top, bottom) = (y(hi).min(mid - 0.4), y(lo).max(mid + 0.4));
            lines.push(Shape::line_segment([pos2(x + 0.5, top), pos2(x + 0.5, bottom)], Stroke::new(1.0, color)));
        }
        x += 1.0;
    }
    p.with_clip_rect(rect.intersect(p.clip_rect())).extend(lines);
}

fn child(ui: &mut Ui, rect: Rect, clip: Rect) -> Ui {
    let salt = (rect.left() as i32, rect.top() as i32, "child");
    let mut c = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(Layout::top_down(Align::Min)));
    c.set_clip_rect(clip.intersect(ui.clip_rect()));
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_the_anchor_still() {
        let mut v = View { left: 10.0, width: 1000.0, zoom: 100.0, ..View::default() };
        v.zoom_by(2.0, 0.5);
        assert!((v.left + 0.5 * 1000.0 / v.zoom - 15.0).abs() < 1e-9);
    }

    #[test]
    fn snapping_follows_the_tempo() {
        let p = Project::default(); // 120 bpm: a beat is half a second
        let v = View { zoom: 40.0, ..View::default() };
        assert_eq!(v.snapped(0.7, &p, false), 0.5);
        assert_eq!(v.snapped(0.7, &p, true), 0.7);
        assert_eq!(v.snapped(-3.0, &p, false), 0.0);
    }
}
