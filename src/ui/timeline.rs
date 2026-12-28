//! The arrange view: ruler, markers, video lane, track headers and clips.

use super::{App, Chain};
use super::theme::{self, Theme, digits, strong};
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::media::AudioSource;
use crate::model::*;
use crate::session::Source;
use eframe::egui::*;

pub const HEADER: f32 = 216.0;
/// Strip above the bar numbers that holds markers and the loop.
const STRIP: f32 = 20.0;
const RULER: f32 = 47.0;
const VIDEO: f32 = 40.0;
const CLIP_TITLE: f32 = 14.0;
const TRACK_HEIGHTS: std::ops::RangeInclusive<f32> = 46.0..=260.0;
const SCROLL_BAR: f32 = 12.0;
/// Shortest clip that editing can produce, in seconds.
const MIN_CLIP: f64 = 0.01;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Split,
    Erase,
    Mute,
}

/// Grid choices: name and spacing in beats. 0 stands for a whole bar.
pub const GRIDS: [(&str, Option<f64>); 9] = [
    ("Auto", None),
    ("Bar", Some(0.0)),
    ("1/2", Some(2.0)),
    ("1/4", Some(1.0)),
    ("1/8", Some(0.5)),
    ("1/8 T", Some(1.0 / 3.0)),
    ("1/16", Some(0.25)),
    ("1/16 T", Some(1.0 / 6.0)),
    ("1/32", Some(0.125)),
];

pub struct Row {
    track: u64,
    /// Counted from the top, folded ones included.
    number: usize,
    top: f32,
    bottom: f32,
    /// Below the takes, if they are shown.
    takes: f32,
    /// Below the automation as well.
    end: f32,
}

const TAKE: f32 = 34.0;
const LANE: f32 = 46.0;

pub struct View {
    /// Pixels per second.
    pub zoom: f64,
    /// Seconds at the left edge.
    pub left: f64,
    pub top: f32,
    pub snap: bool,
    /// Index into `GRIDS`.
    pub grid: usize,
    pub tool: Tool,
    /// Selected clips. The last one is shown in the inspector.
    pub clips: Vec<u64>,
    pub track: Option<u64>,
    pub follow: bool,
    /// Scrolled away from the playhead by hand.
    away: bool,
    /// The playhead, the loop or a marker is being dragged.
    scrubbing: bool,
    /// Track or bus whose name is being typed in the mixer, with the text so far.
    pub rename: Option<Rename>,
    /// Where the scroll bars are: across, down.
    pub bars: [Rect; 2],
    pub width: f32,
    drag: Option<Drag>,
    /// Where a selection box began: time and height.
    marquee: Option<(f64, f32)>,
    /// Track rows as drawn last.
    pub rows: Vec<Row>,
}

impl Default for View {
    fn default() -> Self {
        View {
            zoom: 60.0,
            left: 0.0,
            top: 0.0,
            snap: true,
            grid: 0,
            tool: Tool::Select,
            clips: vec![],
            track: None,
            follow: true,
            away: false,
            scrubbing: false,
            rename: None,
            bars: [Rect::NOTHING; 2],
            width: 800.0,
            drag: None,
            marquee: None,
            rows: vec![],
        }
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
    /// The clip under the pointer, as it was.
    clip: Clip,
    /// Everything that moves along, with its row.
    all: Vec<(u64, f64, usize)>,
    /// Pointer position when the drag began.
    from: Pos2,
}

impl View {
    /// Keeps the tools as they are and forgets what belonged to the old project.
    pub fn for_new_project(&self) -> View {
        View { snap: self.snap, grid: self.grid, tool: self.tool, follow: self.follow, width: self.width, ..View::default() }
    }

    pub fn x(&self, area: Rect, t: f64) -> f32 {
        area.left() + ((t - self.left) * self.zoom) as f32
    }
    pub fn time(&self, area: Rect, x: f32) -> f64 {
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

    /// Shows the place where playback began, unless the user is looking elsewhere.
    pub fn turn_back(&mut self, t: f64) {
        let span = self.width as f64 / self.zoom;
        if self.follow && !self.away && !(self.left..self.left + span).contains(&t) {
            self.left = (t - span * 0.05).max(0.0);
        }
    }

    /// Spacing of the drawn lines in beats, wide enough to read.
    fn lines(&self, p: &Project) -> f64 {
        let beat = 60.0 / p.tempo_map().fastest() * self.zoom;
        let bar = p.beats_per_bar as f64;
        let steps = [0.25, 0.5, 1.0].into_iter().chain((0..14).map(|n| bar * f64::from(1 << n)));
        steps.into_iter().find(|s| s * beat >= 14.0).unwrap_or(bar * 16384.0)
    }

    pub fn snapped(&self, t: f64, p: &Project, free: bool) -> f64 {
        if self.snap && !free { self.on_grid(t, p) } else { t.max(0.0) }
    }

    fn on_grid(&self, t: f64, p: &Project) -> f64 {
        let beats = match GRIDS[self.grid].1 {
            None => self.lines(p),
            Some(0.0) => p.beats_per_bar as f64,
            Some(b) => b,
        };
        let map = p.tempo_map();
        map.time((map.beat(t) / beats).round() * beats).max(0.0)
    }

    pub fn clip(&self) -> Option<u64> {
        self.clips.last().copied()
    }

    fn select(&mut self, clip: u64, add: bool) {
        if add && self.clips.contains(&clip) {
            self.clips.retain(|c| *c != clip);
        } else {
            if !add {
                self.clips.clear();
            }
            self.clips.push(clip);
        }
    }

    /// The row at a height, or the nearest one.
    fn row_at(&self, y: f32) -> usize {
        self.rows.iter().position(|r| y < r.end).unwrap_or(self.rows.len().saturating_sub(1))
    }
}

/// Tracks are a little lower in the compact look.
fn scale(theme: &Theme) -> f32 {
    if theme.compact { 0.88 } else { 1.0 }
}

impl App {
    pub fn timeline(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let outer = ui.available_rect_before_wrap();
        ui.allocate_rect(outer, Sense::hover());
        theme.fill(ui.painter(), outer, 0, *theme.background, false);
        // The scroll bars have their own strips to the right and below.
        let full = Rect::from_min_max(outer.min, outer.max - Vec2::splat(SCROLL_BAR));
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
        if !self.session.project.lyrics.is_empty() {
            let height = super::lyrics::LANE;
            self.lyrics_lane(ui, &theme, Rect::from_x_y_ranges(full.x_range(), y..=y + height), lanes);
            y += height + 1.0;
        }
        self.view.rows.clear();
        let mut heads = vec![];
        let project = &self.session.project;
        for (i, t) in project.tracks.iter().filter(|t| t.kind == Kind::Audio).enumerate() {
            let group = project.group_of(t);
            if let Some(g) = group.filter(|g| heads.last().is_none_or(|(id, _)| *id != g.id)) {
                heads.push((g.id, y));
                y += super::groups::HEAD + 1.0;
            }
            if group.is_some_and(|g| g.folded) {
                continue;
            }
            let bottom = y + (t.height * scale(&theme)).clamp(*TRACK_HEIGHTS.start(), *TRACK_HEIGHTS.end()).round();
            let takes = if t.show_takes { t.takes.len() } else { 0 };
            let takes = bottom + takes as f32 * (TAKE * scale(&theme)).round();
            let curves = if t.show_lanes { t.lanes.len() } else { 0 };
            let end = takes + curves as f32 * LANE;
            self.view.rows.push(Row { track: t.id, number: i + 1, top: y, bottom, takes, end });
            y = end + 1.0;
        }
        // The headers have no bar below them and reach the end of the panel.
        let below = outer.with_min_y(lanes.top());
        for (id, top) in heads {
            let row = Rect::from_x_y_ranges(full.x_range(), top..=top + super::groups::HEAD);
            if row.intersects(below) {
                self.group_head(ui, &theme, id, row, lanes, below);
            }
        }
        for i in 0..self.view.rows.len() {
            let Row { track, number, top, bottom, takes, end } = self.view.rows[i];
            let row = Rect::from_x_y_ranges(full.x_range(), top..=bottom);
            if row.intersects(below) {
                self.track_lane(ui, &theme, track, row, lanes);
                self.track_header(ui, &theme, number, track, row.with_max_x(full.left() + HEADER - 1.0), below);
            }
            if takes > bottom {
                self.takes(ui, &theme, track, Rect::from_x_y_ranges(full.x_range(), bottom..=takes), lanes, below);
            }
            if end > takes {
                self.lanes(ui, &theme, track, Rect::from_x_y_ranges(full.x_range(), takes..=end), lanes, below);
            }
        }
        self.empty_area(ui, &theme, lanes.with_min_y(y.max(lanes.top())));
        if let Some((t, from)) = self.view.marquee
            && let Some(at) = ui.input(|i| i.pointer.hover_pos())
        {
            let area = Rect::from_two_pos(pos2(self.view.x(lanes, t), from), at).intersect(lanes);
            let p = ui.painter();
            p.rect_filled(area, 0, theme.accent.gamma_multiply(0.12));
            p.rect_stroke(area, 0, super::theme::hair(*theme.accent), StrokeKind::Inside);
        }
        self.ruler(ui, &theme, ruler);
        self.corner(ui, &theme, Rect::from_min_size(full.min, vec2(HEADER - 1.0, RULER)));
        ui.painter().vline(full.left() + HEADER - 0.5, outer.y_range(), super::theme::hair(*theme.outline));

        // The playhead covers everything but the headers.
        let x = self.view.x(lanes, position);
        if lanes.x_range().contains(x) {
            let p = ui.painter().with_clip_rect(full.with_min_x(lanes.left() - 6.0));
            p.vline(x, full.top() + STRIP + 6.0..=full.bottom(), super::theme::hair(*theme.playhead));
            let tip = pos2(x, full.top() + STRIP + 8.0);
            let head = vec![tip + vec2(-4.5, -8.0), tip + vec2(4.5, -8.0), tip + vec2(4.5, -4.0), tip, tip + vec2(-4.5, -4.0)];
            p.add(Shape::convex_polygon(head, *theme.playhead, Stroke::NONE));
        }
        if !ui.input(|i| i.pointer.any_down()) {
            self.view.drag = None;
            self.view.marquee = None;
        }
        self.content_height = y + 60.0 + self.view.top - lanes.top();
        self.scroll_bars(ui, &theme, outer, lanes, position);
    }

    fn scroll_bars(&mut self, ui: &mut Ui, theme: &Theme, outer: Rect, lanes: Rect, position: f64) {
        theme.fill(ui.painter(), Rect::from_min_max(lanes.left_bottom(), outer.max), 0, *theme.toolbar, true);
        theme.fill(ui.painter(), outer.with_min_x(lanes.right()), 0, *theme.toolbar, true);
        let below = Rect::from_min_max(lanes.left_bottom(), pos2(lanes.right(), outer.bottom()));
        let beside = Rect::from_min_max(lanes.right_top(), pos2(outer.right(), lanes.bottom()));
        self.view.bars = [below, beside];
        let shown = lanes.width() as f64 / self.view.zoom;
        // Room for half a screen after the end, and never less than what is on screen.
        let end = self.session.project.end().max(position);
        let total = (if end > 0.0 { end + shown * 0.5 } else { 0.0 }).max(self.view.left + shown);
        if scroll_bar(ui, theme, below, &mut self.view.left, shown, total, tr("Scroll through time")) {
            self.look_away(lanes, position);
        }
        let mut top = self.view.top as f64;
        if scroll_bar(ui, theme, beside, &mut top, lanes.height() as f64, self.content_height as f64, tr("Scroll through tracks")) {
            self.view.top = top as f32;
        }
        ui.painter().hline(lanes.left()..=outer.right(), lanes.bottom() + 0.5, super::theme::hair(*theme.outline));
        ui.painter().vline(lanes.right() + 0.5, outer.y_range(), super::theme::hair(*theme.outline));
    }

    /// The user moved the view by hand: stop turning pages until the playhead is seen again.
    fn look_away(&mut self, lanes: Rect, position: f64) {
        let span = lanes.width() as f64 / self.view.zoom;
        self.view.away = !(self.view.left..self.view.left + span).contains(&position);
    }

    fn scroll(&mut self, ui: &Ui, full: Rect, lanes: Rect, position: f64) {
        if ui.rect_contains_pointer(full) {
            let (delta, zoom, at) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                let anchor = at.map_or(0.5, |p| ((p.x - lanes.left()) / lanes.width()).clamp(0.0, 1.0));
                self.view.zoom_by(zoom as f64, anchor as f64);
            }
            if delta.x != 0.0 {
                self.view.left = (self.view.left - delta.x as f64 / self.view.zoom).max(0.0);
                self.look_away(lanes, position);
            }
            self.view.top -= delta.y;
        }
        self.edge_scroll(ui, lanes, position);
        let room = (self.content_height - lanes.height()).max(0.0);
        self.view.top = self.view.top.clamp(0.0, room);
        // Turn the page when the playhead reaches the edge.
        let span = lanes.width() as f64 / self.view.zoom;
        if !self.session.playing() || (self.view.left..self.view.left + span).contains(&position) {
            self.view.away = false;
        }
        if self.view.follow
            && self.session.playing()
            && self.view.drag.is_none()
            && !self.view.away
            && !self.view.scrubbing
            && !(self.view.left..self.view.left + span * 0.95).contains(&position)
        {
            self.view.left = (position - span * 0.05).max(0.0);
        }
        self.view.scrubbing = false;
    }

    /// Scrolls while something is dragged past a side, faster the farther it is.
    fn edge_scroll(&mut self, ui: &Ui, lanes: Rect, position: f64) {
        if !(self.view.scrubbing || self.view.drag.is_some() || self.view.marquee.is_some()) {
            return;
        }
        let (at, dt) = ui.input(|i| (i.pointer.interact_pos(), i.stable_dt.min(0.05)));
        let Some(at) = at else { return };
        let past = (at.x - lanes.right()).max(0.0) + (at.x - lanes.left()).min(0.0);
        if past == 0.0 {
            return;
        }
        let speed = past.signum() * (150.0 + 12.0 * past.abs()).min(2400.0);
        let before = self.view.left;
        self.view.left = (before + (speed * dt) as f64 / self.view.zoom).max(0.0);
        if let Some(drag) = &mut self.view.drag {
            // What is held stays under the pointer.
            drag.from.x -= ((self.view.left - before) * self.view.zoom) as f32;
        }
        self.look_away(lanes, position);
        ui.ctx().request_repaint();
    }

    /// The space above the track headers.
    fn corner(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        theme.fill(ui.painter(), rect, 0, *theme.toolbar, true);
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, super::theme::hair(*theme.outline));
        let mut ui = child(ui, "corner", rect.shrink2(vec2(8.0, 0.0)), rect);
        super::theme::dense(&mut ui);
        ui.horizontal_centered(|ui| {
            if ui.button(tr("Add track")).clicked() {
                self.add_track();
            }
            ui.add_space(if theme.hardware { 5.0 } else { 0.0 });
            let group = super::hardware::Hollow::begin(ui);
            if tool_button(ui, theme, Glyph::Font(icon::LINK), None, vec2(24.0, 22.0), tr("App audio...")).clicked() {
                self.open_link();
            }
            if tool_button(ui, theme, Glyph::Font(icon::FOLDER), None, vec2(24.0, 22.0), tr("Import audio or video...")).clicked() {
                self.import();
            }
            if tool_button(ui, theme, Glyph::Font(icon::FLAG), None, vec2(24.0, 22.0), tr("Add marker (M)")).clicked() {
                self.add_marker();
            }
            group.end(ui, theme, 20.0);
        });
    }

    pub fn add_track(&mut self) {
        self.view.track = Some(self.session.project.add_track().id);
    }

    pub fn add_marker(&mut self) {
        let time = self.session.position();
        let project = &mut self.session.project;
        if project.markers.iter().any(|m| (m.time - time).abs() < 1e-3) {
            return;
        }
        let id = project.new_id();
        let name = trf("Marker {}", &[&(project.markers.len() + 1)]);
        project.markers.push(Marker { id, time, name });
        project.markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Jumps to the next or previous marker.
    pub fn go_to_marker(&mut self, forward: bool) {
        let now = self.session.position();
        let times = self.session.project.markers.iter().map(|m| m.time);
        let to = if forward {
            times.filter(|t| *t > now + 0.01).reduce(f64::min)
        } else {
            times.filter(|t| *t < now - 0.01).reduce(f64::max)
        };
        if let Some(t) = to {
            self.session.seek(t);
        }
    }

    fn empty_area(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        if !rect.is_positive() {
            return;
        }
        let r = ui.interact(rect, ui.scope_id().with("empty"), Sense::click());
        if r.clicked() {
            self.view.clips.clear();
        }
        context(&r).show(|ui| {
            if ui.button(tr("Add track")).clicked() {
                self.add_track();
            }
            if ui.button(tr("Import audio or video...")).clicked() {
                self.import();
            }
        });
        let nothing = self.session.project.tracks.iter().all(|t| t.clips.is_empty()) && self.session.recording.is_none();
        if nothing && rect.height() > 60.0 {
            let p = ui.painter().with_clip_rect(rect);
            p.text(rect.center() - vec2(0.0, 10.0), Align2::CENTER_CENTER, tr("Drop audio or video files here"), strong(14.0), *theme.text_dim);
            let tip = tr("To record, press R on a track, then the red button above");
            p.text(rect.center() + vec2(0.0, 11.0), Align2::CENTER_CENTER, tip, FontId::proportional(12.0), *theme.text_dim);
        }
    }

    /// Where a click or drag puts the playhead. It has a setting of its own, since
    /// clips are mostly wanted on the grid and the playhead mostly is not.
    fn playhead_at(&self, t: f64, free: bool) -> f64 {
        if self.session.config.snap_playhead && !free { self.view.on_grid(t, &self.session.project) } else { t.max(0.0) }
    }

    fn ruler(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        let strip = rect.with_max_y(rect.top() + STRIP);
        let p = ui.painter().with_clip_rect(rect);
        theme.fill(&p, rect, 0, *theme.toolbar, true);
        theme.fill(&p, strip, 0, *theme.panel, true);
        let project = &self.session.project;
        let view = &self.view;
        if project.loop_end > project.loop_start {
            let band = Rect::from_x_y_ranges(view.x(rect, project.loop_start)..=view.x(rect, project.loop_end), strip.bottom() - 6.0..=strip.bottom() - 1.0);
            let color = if project.looping { *theme.accent } else { *theme.control_hover };
            p.rect_filled(band, 1, color.gamma_multiply(if project.looping { 0.55 } else { 0.7 }));
            for x in [band.left(), band.right() - 3.0] {
                p.rect_filled(Rect::from_min_size(pos2(x, band.top()), vec2(3.0, band.height())), 1, color);
            }
        }
        let tempo = project.tempo_map();
        let step = view.lines(project);
        let bar = project.beats_per_bar as f64;
        let mut n = (tempo.beat(view.left) / step).floor();
        let mut free_from = f32::MIN;
        loop {
            let b = n * step;
            let x = view.x(rect, tempo.time(b));
            if x > rect.right() {
                break;
            }
            let whole = (b / bar).fract().abs() < 1e-6;
            let text_here = whole && x >= free_from;
            let height = if text_here { rect.bottom() - strip.bottom() } else if whole { 9.0 } else { 5.0 };
            p.vline(x, rect.bottom() - height..=rect.bottom(), super::theme::hair(theme.text_dim.gamma_multiply(if whole { 0.55 } else { 0.35 })));
            if text_here {
                let text = format!("{}", (b / bar) as i64 + 1);
                let a = p.text(pos2(x + 4.0, strip.bottom() + 1.0), Align2::LEFT_TOP, text, digits(11.5), *theme.text);
                let b = p.text(pos2(x + 4.0, rect.bottom() - 1.0), Align2::LEFT_BOTTOM, short_clock(tempo.time(b)), digits(8.5), *theme.text_dim);
                free_from = a.right().max(b.right()) + 14.0;
            }
            n += 1.0;
        }
        p.hline(rect.x_range(), rect.bottom() - 0.5, super::theme::hair(*theme.outline));

        let r = ui.interact(rect, ui.scope_id().with("ruler"), Sense::click_and_drag());
        let (free, shift) = ui.input(|i| (i.modifiers.alt, i.modifiers.shift));
        self.view.scrubbing |= r.dragged();
        if let Some(at) = r.interact_pointer_pos() {
            let project = &self.session.project;
            let here = self.view.time(rect, at.x.clamp(rect.left(), rect.right()));
            let (t, playhead) = (self.view.snapped(here, project, free), self.playhead_at(here, free));
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            let looping = shift || strip.y_range().contains(origin.y);
            if r.drag_started() && looping {
                // Grabbing one end keeps the other in place.
                let near = |t: f64| (self.view.x(rect, t) - origin.x).abs() < 6.0;
                self.loop_anchor = Some(if near(project.loop_end) {
                    project.loop_start
                } else if near(project.loop_start) {
                    project.loop_end
                } else {
                    self.view.snapped(self.view.time(rect, origin.x), project, free)
                });
            }
            if let Some(anchor) = self.loop_anchor {
                let project = &mut self.session.project;
                if anchor != t {
                    (project.loop_start, project.loop_end) = (anchor.min(t), anchor.max(t));
                    project.looping = true;
                }
            } else if r.clicked() || r.is_pointer_button_down_on() && !looping {
                self.session.seek(playhead);
            }
        }
        if !r.is_pointer_button_down_on() {
            self.loop_anchor = None;
        }
        let place = r.id.with("menu");
        if let Some(at) = r.interact_pointer_pos().filter(|_| r.secondary_clicked()) {
            let t = self.view.time(rect, at.x);
            ui.data_mut(|d| d.insert_temp(place, t));
        }
        context(&r).show(|ui| {
            if ui.button(tr("Change the tempo here")).clicked() {
                let t = ui.data(|d| d.get_temp(place)).unwrap_or(0.0);
                self.session.project.add_tempo(t);
            }
        });
        r.on_hover_text(tr("Click to move the playhead. Drag in the top strip to set the loop."));
        self.tempos(ui, theme, strip);
        self.markers(ui, theme, strip);

    }

    /// Tags where the tempo changes, showing the new one.
    fn tempos(&mut self, ui: &mut Ui, theme: &Theme, strip: Rect) {
        let tempo = self.session.project.tempo_map();
        let mut remove = None;
        for i in 0..self.session.project.tempos.len() {
            let c = self.session.project.tempos[i].clone();
            let x = self.view.x(strip, tempo.time(c.beat));
            let p = ui.painter().with_clip_rect(strip);
            let text = format!("{:.1}", c.bpm);
            let galley = p.layout_no_wrap(text.clone(), digits(9.5), ink_on(*theme.mute));
            let tag = Rect::from_min_size(pos2(x, strip.top() + 1.0), vec2(galley.size().x + 8.0, 13.0));
            if !tag.intersects(strip) {
                continue;
            }
            p.rect_filled(tag, CornerRadius { ne: 3, se: 3, ..CornerRadius::ZERO }, *theme.mute);
            p.galley(pos2(tag.left() + 4.0, tag.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
            let r = ui.interact(tag.intersect(strip), ui.scope_id().with(("tempo", c.id)), Sense::click_and_drag());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf("Tempo {}", &[&text])));
            if r.clicked() {
                self.session.seek(tempo.time(c.beat));
            }
            self.view.scrubbing |= r.dragged();
            if r.dragged() && let Some(at) = r.interact_pointer_pos() {
                // Measured without this change, or its own tempo would push it away.
                let project = &mut self.session.project;
                let others: Vec<_> = project.tempos.iter().filter(|o| o.id != c.id && o.beat < c.beat).cloned().collect();
                let beat = crate::tempo::TempoMap::new(project.bpm, &others).beat(self.view.time(strip, at.x)).round().max(1.0);
                // It stays between its neighbours.
                let after = others.iter().map(|o| o.beat + 1.0).fold(1.0, f64::max);
                let before = project.tempos.iter().filter(|o| o.beat > c.beat).map(|o| o.beat - 1.0).fold(f64::MAX, f64::min);
                project.tempos[i].beat = beat.min(before).max(after);
            }
            context(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.add(DragValue::new(&mut self.session.project.tempos[i].bpm).range(20.0..=300.0).speed(0.2).fixed_decimals(1).suffix(" bpm"));
                if ui.button(tr("Delete tempo change")).clicked() {
                    remove = Some(c.id);
                    ui.close();
                }
            });
            r.on_hover_text(tr("The tempo changes here. Drag to move, right-click to edit."));
        }
        if let Some(id) = remove {
            self.session.project.tempos.retain(|c| c.id != id);
        }
    }

    fn markers(&mut self, ui: &mut Ui, theme: &Theme, strip: Rect) {

        let mut remove = None;
        for i in 0..self.session.project.markers.len() {
            let m = self.session.project.markers[i].clone();
            let x = self.view.x(strip, m.time);
            let p = ui.painter().with_clip_rect(strip);
            let galley = p.layout_no_wrap(m.name.clone(), FontId::proportional(9.5), ink_on(*theme.play));
            let tag = Rect::from_min_size(pos2(x, strip.top() + 1.0), vec2(galley.size().x + 8.0, 13.0));
            if !tag.intersects(strip) {
                continue;
            }
            p.rect_filled(tag, CornerRadius { ne: 3, se: 3, ..CornerRadius::ZERO }, *theme.play);
            p.galley(pos2(tag.left() + 4.0, tag.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
            let r = ui.interact(tag.intersect(strip), ui.scope_id().with(("marker", m.id)), Sense::click_and_drag());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &m.name));
            if r.clicked() {
                self.session.seek(m.time);
            }
            self.view.scrubbing |= r.dragged();
            if r.dragged() && let Some(at) = r.interact_pointer_pos() {
                let free = ui.input(|i| i.modifiers.alt);
                self.session.project.markers[i].time = self.view.snapped(self.view.time(strip, at.x.clamp(strip.left(), strip.right())), &self.session.project, free);
            }
            context(&r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                ui.add(TextEdit::singleline(&mut self.session.project.markers[i].name).desired_width(140.0));
                if ui.button(tr("Delete marker")).clicked() {
                    remove = Some(m.id);
                    ui.close();
                }
            });
        }
        if let Some(id) = remove {
            self.session.project.markers.retain(|m| m.id != id);
        }
    }

    pub fn grid(&self, p: &Painter, theme: &Theme, row: Rect, lanes: Rect) {
        let project = &self.session.project;
        let tempo = project.tempo_map();
        let step = self.view.lines(project);
        let mut n = (tempo.beat(self.view.left) / step).floor();
        loop {
            let x = self.view.x(lanes, tempo.time(n * step));
            if x > lanes.right() {
                break;
            }
            let whole = (n * step / project.beats_per_bar as f64).fract().abs() < 1e-6;
            p.vline(x, row.y_range(), super::theme::hair(if whole { *theme.grid_bar } else { *theme.grid }));
            n += 1.0;
        }
        if project.looping {
            let x = self.view.x(lanes, project.loop_start)..=self.view.x(lanes, project.loop_end);
            p.rect_filled(Rect::from_x_y_ranges(x, row.y_range()), 0, theme.accent.gamma_multiply(0.05));
        }
        for c in &project.tempos {
            p.vline(self.view.x(lanes, tempo.time(c.beat)), row.y_range(), super::theme::hair(theme.mute.gamma_multiply(0.5)));
        }
        for m in &project.markers {
            p.vline(self.view.x(lanes, m.time), row.y_range(), super::theme::hair(theme.play.gamma_multiply(0.5)));
        }
    }

    fn video_lane(&mut self, ui: &mut Ui, theme: &Theme, row: Rect, lanes: Rect) {
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        theme.fill(&p, lane, 0, *theme.lane, false);
        self.grid(&p, theme, lane, lanes);
        let Some(video) = self.session.project.video.clone() else { return };
        let name = video.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let x = self.view.x(lanes, video.start)..=self.view.x(lanes, video.start + video.len);
        let rect = Rect::from_x_y_ranges(x, lane.top() + 2.0..=lane.bottom() - 2.0);
        p.rect_filled(rect, theme.corner(), mix(*theme.lane, *theme.text_dim, 0.3));
        // Film perforations tell it apart from sound.
        let mut hole = rect.left().max(lanes.left() - 12.0) + 4.0;
        hole -= (hole - rect.left() - 4.0) % 12.0;
        while hole < rect.right().min(lanes.right()) - 6.0 {
            for y in [rect.top() + 3.0, rect.bottom() - 7.0] {
                p.rect_filled(Rect::from_min_size(pos2(hole, y), vec2(6.0, 4.0)), 1, *theme.lane);
            }
            hole += 12.0;
        }
        let text = p.with_clip_rect(rect.intersect(lanes));
        text.text(pos2(rect.left().max(lanes.left()) + 8.0, rect.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(11.0), *theme.text);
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
        let clip = head.intersect(ui.clip_rect().with_min_y(lanes.top()));
        let mut ui = child(ui, "video head", head.shrink2(vec2(8.0, 0.0)), clip);
        theme.fill(ui.painter(), head, 0, *theme.header, true);
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(tr("Video")).font(strong(12.0)));
            let on = self.show_video.then_some(*theme.accent);
            if tool_button(ui, theme, Glyph::Font(icon::VIDEO), on, vec2(24.0, 20.0), tr("Video preview")).clicked() {
                self.show_video = !self.show_video;
            }
            if tool_button(ui, theme, Glyph::Font(icon::CLOSE), None, vec2(20.0, 20.0), tr("Remove video")).clicked() {
                self.session.project.video = None;
            }
        });
    }

    fn track_header(&mut self, ui: &mut Ui, theme: &Theme, place: usize, id: u64, rect: Rect, clip: Rect) {
        let selected = self.view.track == Some(id);
        let seen = rect.intersect(clip);
        let bg = ui.interact(seen, ui.scope_id().with(("head", id)), Sense::click());
        let number = rect.with_max_x(rect.left() + 20.0);
        let grab = ui.interact(number.intersect(clip), ui.scope_id().with(("order", id)), Sense::click_and_drag());
        if bg.clicked() || grab.clicked() {
            self.view.track = Some(id);
        }
        if grab.dragged() && let Some(at) = grab.interact_pointer_pos() {
            self.reorder(id, self.view.row_at(at.y));
        }
        let grab = grab.on_hover_text(tr("Drag to reorder"));
        let edge = Rect::from_x_y_ranges(rect.x_range(), rect.bottom() - 3.0..=rect.bottom() + 1.0);
        let inputs = self.input_choices();
        let mut link = false;
        let Some(track) = self.session.project.track_mut(id) else { return };
        let color = theme.track(track.color);
        let name = track.name.clone();
        let p = ui.painter().with_clip_rect(clip);
        theme.fill(&p, rect, 0, if selected { mix(*theme.header, *theme.text, 0.09) } else { *theme.header }, true);
        p.rect_filled(number, 0, if selected { color } else { mix(color, *theme.header, 0.35) });
        p.text(number.center_top() + vec2(0.0, 13.0), Align2::CENTER_CENTER, place, digits(11.0), ink_on(color));
        p.hline(rect.x_range(), rect.bottom() + 0.5, super::theme::hair(*theme.outline));

        let gap = if theme.compact { 3.0 } else { 5.0 };
        let inner = Rect::from_min_max(pos2(number.right() + 7.0, rect.top() + gap), pos2(rect.right() - 17.0, rect.bottom()));
        let mut label = None;
        {
            let mut ui = child(ui, ("head", id), inner, seen);
            ui.spacing_mut().item_spacing = vec2(3.0, gap);
            ui.spacing_mut().interact_size.y = 16.0;
            ui.horizontal(|ui| {
                let width = inner.width() - 4.0 * 21.0;
                let r = name_label(ui, theme, &mut track.name, &mut self.view.rename, Place::Header, id, width, 11.0);
                if r.clicked() {
                    self.view.track = Some(id);
                }
                label = Some(r);
                letter_toggle(ui, theme, "M", &mut track.mute, *theme.mute, tr("Mute"));
                letter_toggle(ui, theme, "S", &mut track.solo, *theme.solo, tr("Solo"));
                letter_toggle(ui, theme, "R", &mut track.armed, *theme.record, tr("Arm for recording"));
                letter_toggle(ui, theme, icon::HEADPHONES, &mut track.monitor, *theme.play, tr("Hear the input live"));
            });
            ui.horizontal(|ui| {
                link = super::mixer::input_picker(ui, theme, &mut track.input, &inputs, 80.0);
                fader(ui, theme, &mut track.volume_db, vec2(inner.width() - 83.0, 16.0), &trf("{} volume", &[&name]));
            });
        }
        // Buttons at the foot of the number, as many as there is room for.
        let takes = !track.takes.is_empty();
        let room = rect.height() > 62.0;
        let mut toggle = false;
        let mut on_button = false;
        for (what, shown) in [("takes", takes), ("lanes", !takes || room)] {
            if !shown {
                continue;
            }
            let (on, glyph, tip) = if what == "takes" {
                (track.show_takes, icon::LAYERS, trf("Takes ({})", &[&track.takes.len()]))
            } else {
                (track.show_lanes, "A", super::automation::lanes_tip(track))
            };
            let up = if what == "lanes" && takes { 28.0 } else { 11.0 };
            let place = Rect::from_center_size(number.center_bottom() - vec2(0.0, up), vec2(16.0, 15.0));
            let ui = child(ui, (what, id), place, seen);
            let live = what == "lanes" && track.lanes.iter().any(|l| l.on && !l.points.is_empty());
            let ink = if on { *theme.background } else { ink_on(color) };
            let r = ui.interact(place, ui.scope_id().with("button"), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &tip));
            on_button |= r.hovered();
            if on {
                ui.painter().rect_filled(place, 2, *theme.text);
            } else if r.hovered() || live {
                ui.painter().rect_filled(place, 2, ink.gamma_multiply(0.25));
            }
            let font = if what == "lanes" { strong(10.5) } else { theme::icons(10.0) };
            ui.painter().text(place.center(), Align2::CENTER_CENTER, glyph, font, ink);
            if r.on_hover_text(tip).clicked() {
                if what == "takes" {
                    track.show_takes = !track.show_takes;
                } else {
                    toggle = true;
                }
            }
        }
        // The number counts as hovered under its buttons too, as they cannot be dragged.
        if grab.dragged() || grab.hovered() && !on_button {
            ui.set_cursor_icon(CursorIcon::Grab);
        }
        if toggle {
            self.toggle_lanes(id);
        }
        self.effect_chips(ui, theme, id, Rect
::from_min_max(pos2(inner.left(), rect.top() + 37.0 + 2.0 * gap), pos2(inner.right(), rect.bottom() - 4.0)), seen);
        let meter = Rect::from_min_max(pos2(rect.right() - 11.0, rect.top() + 5.0), pos2(rect.right() - 4.0, rect.bottom() - 5.0));
        let mut m = child(ui, ("meter", id), meter, seen);
        self.meters.show(&mut m, theme, id, meter.size(), false);
        if link && self.session.config.linked_app.is_empty() {
            self.open_link();
        }
        let resize = ui.interact(edge.intersect(clip), ui.scope_id().with(("height", id)), Sense::drag());
        if resize.hovered() || resize.dragged() {
            ui.set_cursor_icon(CursorIcon::ResizeVertical);
        }
        if resize.dragged() && let (Some(at), Some(t)) = (resize.interact_pointer_pos(), self.session.project.track_mut(id)) {
            t.height = (at.y - rect.top()).clamp(*TRACK_HEIGHTS.start(), *TRACK_HEIGHTS.end()) / scale(theme);
        }
        self.drop_effect(ui, theme, id, seen);
        for r in [bg, grab].into_iter().chain(label) {
            context(&r).show(|ui| self.track_menu(ui, id, Place::Header));
        }
    }

    /// The effects of a track in a framed box: a switch and the name of each.
    fn effect_chips(&mut self, ui: &mut Ui, theme: &Theme, id: u64, area: Rect, seen: Rect) {
        let slots = self.session.chain_mut(Chain::Track(id)).cloned().unwrap_or_default();
        // The whole row takes effects, not only the header.
        let row = seen.with_max_x(self.view.bars[0].right().max(seen.right()));
        let drop = super::mixer::dragged_effect_at(ui.ctx(), row);
        let frozen = self.session.project.track_mut(id).filter(|t| t.frozen.is_some());
        if let Some(track) = frozen
            && drop.is_none()
        {
            let rect = area.with_max_y(area.top() + area.height().clamp(14.0, 21.0));
            let r = ui.interact(rect.intersect(seen), ui.scope_id().with(("frozen", id)), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, tr("Frozen")));
            let p = ui.painter().with_clip_rect(seen);
            p.rect_filled(rect, theme.corner(), mix(*theme.header, *theme.accent, if r.hovered() { 0.4 } else { 0.25 }));
            let text = p.layout_no_wrap(tr("Frozen").into(), strong(10.0), *theme.text);
            let left = rect.center().x - (text.size().x + 16.0) / 2.0;
            // A snowflake, which the icon font lacks.
            for i in 0..3 {
                let arm = Vec2::angled(std::f32::consts::PI * (i as f32 / 3.0 + 0.5)) * 5.0;
                let middle = pos2(left + 5.0, rect.center().y);
                p.line_segment([middle - arm, middle + arm], Stroke::new(1.3, *theme.text));
            }
            p.galley(pos2(left + 16.0, rect.center().y - text.size().y / 2.0), text, *theme.text);
            if r.on_hover_text(tr("This track plays a finished file. Click to use its effects again.")).clicked() {
                track.frozen = None;
            }
            return;
        }
        if slots
.is_empty() && drop.is_none() || area.height() < 15.0 {
            return;
        }
        let mut ui = child(ui, ("effects", id), area, seen);
        let ui = &mut ui;
        let p = ui.painter().clone();
        const GAP: f32 = 3.0;
        let height = 15.5f32.min(area.height() - 4.0);
        let inner = area.shrink((area.height() - height).min(2.0 * GAP) / 2.0);
        // Lay out first, so that the frame fits the rows and the last place can say what is left.
        let mut places: Vec<Rect> = vec![];
        let mut at = inner.min;
        for (i, slot) in slots.iter().enumerate() {
            let text = p.layout_no_wrap(slot.name.clone(), FontId::proportional(9.5), *theme.text).size().x;
            let width = (text + 20.0).min(inner.width());
            let more = if i + 1 < slots.len() { 20.0 } else { 0.0 };
            let last_row = at.y + 2.0 * height + GAP > inner.bottom() + 0.5;
            if at.x > inner.left() && at.x + width + if last_row { more } else { 0.0 } > inner.right() {
                if last_row {
                    break;
                }
                at = pos2(inner.left(), at.y + height + GAP);
            }
            let last_row = at.y + 2.0 * height + GAP > inner.bottom() + 0.5;
            let width = if last_row { width.min(inner.right() - at.x - more) } else { width };
            places.push(Rect::from_min_size(at, vec2(width, height)));
            at.x += width + GAP;
        }
        let bottom = places.last().map_or(inner.bottom(), |r| r.bottom()) + (inner.top() - area.top());
        let frame = area.with_max_y(bottom);
        theme.fill(&p, frame, theme.corner(), mix(*theme.background, *theme.header, 0.35), true);
        p.rect_stroke(frame, theme.corner(), super::theme::hair(theme.text_dim.gamma_multiply(0.4)), StrokeKind::Inside);

        let moving = super::mixer::moving(ui.ctx());
        let (mut open, mut toggle) = (None, None);
        for (slot, rect) in slots.iter().zip(&places) {
            let failed = self.session.plugins.get(&slot.uid).is_some_and(|p| p.live.is_err());
            let r = ui.interact(*rect, ui.scope_id().with(("chip", slot.uid)), Sense::click_and_drag());
            super::mixer::drag_effect(&r, theme, slot);
            let fade = if moving == Some(slot.uid) { 0.4 } else { 1.0 };
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &slot.name));
            let power = rect.with_max_x(rect.left() + 16.0);
            let pr = ui.interact(power, ui.scope_id().with(("chip power", slot.uid)), Sense::click());
            pr.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, !slot.bypass, trf("{} on", &[&slot.name])));
            let lit = !slot.bypass && !failed;
            let fill = if r.hovered() { *theme.control_hover } else { *theme.control };
            p.rect_filled(*rect, 2, if lit { mix(fill, *theme.accent, 0.2) } else { fill });
            if pr.hovered() {
                p.rect_filled(power, 2, *theme.control_hover);
            }
            let dot = if failed { *theme.record } else if lit { theme.on_panel(theme.accent) } else { *theme.text_dim };
            p.text(power.center(), Align2::CENTER_CENTER, icon::POWER, theme::icons(8.5), dot);
            let text = rect.with_min_x(power.right()).with_max_x(rect.right() - 2.0);
            let ink = if failed { *theme.record } else if lit { *theme.text } else { *theme.text_dim };
            p.with_clip_rect(text.intersect(seen)).text(text.left_center(), Align2::LEFT_CENTER, &slot.name, FontId::proportional(9.5), ink.gamma_multiply(fade));
            if pr.clicked() {
                toggle = Some(slot.uid);
            } else if r.clicked() {
                open = Some(slot.uid);
            }
            pr.on_hover_text(if slot.bypass { tr("Turn on") } else { tr("Bypass") });
            let r = r.on_hover_text(format!("{}\n{}", slot.name, tr("Click to open, drag to move. Right-click for more.")));
            context(&r).show(|ui| self.slot_menu(ui, Chain::Track(id), slot.uid));
        }
        let hidden = slots.len() - places.len();
        if hidden > 0 && let Some(last) = places.last() {
            let rect = Rect::from_min_max(pos2(last.right() + GAP, last.top()), pos2(inner.right(), last.bottom()));
            let r = ui.interact(rect, ui.scope_id().with(("more chips", id)), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, trf("{} more effects", &[&hidden])));
            p.text(rect.center(), Align2::CENTER_CENTER, format!("+{hidden}"), FontId::proportional(10.0), if r.hovered() { *theme.text } else { *theme.text_dim });
            if r.on_hover_text(trf("{} more effects", &[&hidden])).clicked() {
                self.view.track = Some(id);
                self.show_inspector = true;
            }
        }
        if let Some(at) = drop {
            // In front of the first effect the pointer has not passed, in reading order.
            let before = |r: &Rect| at.y < r.top() - GAP / 2.0 || at.y <= r.bottom() + GAP / 2.0 && at.x < r.center().x;
            let past = places.last().is_none_or(|r| at.x > r.right() + GAP || !frame.contains(at));
            let after = if past { slots.len() } else { places.len() };
            let place = places.iter().position(before).filter(|_| frame.contains(at)).unwrap_or(after);
            let (x, line) = match (places.get(place), places.last()) {
                (Some(r), _) => (r.left() - GAP / 2.0, *r),
                (None, Some(r)) if place > places.len() => (inner.right(), *r),
                (None, Some(r)) => (r.right() + GAP / 2.0, *r),
                _ => (inner.left(), inner.with_max_y(inner.top() + height)),
            };
            super::mixer::insert_mark(&p, theme, [pos2(x, line.top()), pos2(x, line.bottom())]);
            self.drop_spot = Some((Chain::Track(id), place));
        }
        if let Some(uid) = toggle
            && let Some(slot) = self.session.chain_mut(Chain::Track(id)).and_then(|c| c.iter_mut().find(|s| s.uid == uid))
        {
            slot.bypass = !slot.bypass;
        }
        if let Some(uid) = open {
            self.open_effect(uid);
        }
    }

    /// Moves a track to another row among the audio tracks.
    fn reorder(&mut self, id: u64, row: usize) {
        let Some(target) = self.view.rows.get(row).map(|r| r.track).filter(|t| *t != id) else { return };
        let tracks = &mut self.session.project.tracks;
        let place = |tracks: &[Track], id: u64| tracks.iter().position(|t| t.id == id);
        if let (Some(from), Some(to)) = (place(tracks, id), place(tracks, target)) {
            // It joins the group it is dragged into and leaves the one it is dragged out of.
            let group = tracks[to].group;
            let mut t = tracks.remove(from);
            t.group = group;
            tracks.insert(to, t);
        }
    }

    pub fn track_menu(&mut self, ui: &mut Ui, id: u64, at: Place) {
        let Some(track) = self.session.project.track_mut(id) else { return };
        let theme = &self.theme;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(MENU_PAD - 1.5);
            for i in 0..theme.tracks.len() {
                if swatch(ui, theme.track(i), track.color % theme.tracks.len() == i, trf("Colour {}", &[&(i + 1)])) {
                    track.color = i;
                    ui.close();
                }
            }
        });
        ui.separator();
        let audio = track.kind == Kind::Audio;
        let name = track.name.clone();
        if ui.button(tr("Rename")).clicked() {
            self.show_mixer |= at == Place::Strip;
            self.view.rename = Some(Rename::new(at, id, &name));
        }
        if !track.takes.is_empty() {
            check_item(ui, &mut track.show_takes, tr("Show takes"));
        }
        let mut lanes = track.show_lanes;
        if audio && check_item(ui, &mut lanes, tr("Show automation")).clicked() {
            self.toggle_lanes(id);
        }
        ui.menu_button(tr("Add effect"), |ui| self.effect_menu(ui, crate::session::Chain::Track(id)));
        if audio {
            ui.menu_button(tr("Send"), |ui| self.send_menu(ui, id));
            let clips: Vec<u64> = self.session.project.track_mut(id).iter().flat_map(|t| &t.clips).filter(|c| !c.muted).map(|c| c.id).collect();
            if ui.add_enabled(clips.len() > 1, Button::new(tr("Merge all clips into one"))).clicked() {
                self.session.merge_clips(&clips);
            }
            let frozen = self.session.project.track_mut(id).is_some_and(|t| t.frozen.is_some());
            if frozen && ui.button(tr("Unfreeze")).clicked() {
                self.session.project.track_mut(id).unwrap().frozen = None;
            } else if !frozen && ui.button(tr("Freeze to save computing power")).clicked() {
                self.session.freeze(id);
            }
            ui.menu_button(tr("Group"), |ui| self.group_menu(ui, id));
        }
        if audio && ui.button(tr("Duplicate track")).clicked() {

            self.view.track = self.session.duplicate_track(id);
        }
        if ui.button(if audio { tr("Delete track") } else { tr("Delete bus") }).clicked() {
            self.session.project.remove_track(id);
        }
    }

    fn track_lane(&mut self, ui: &mut Ui, theme: &Theme, id: u64, row: Rect, lanes: Rect) {
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        let selected = self.view.track == Some(id);
        theme.fill(&p, lane, 0, if selected { mix(*theme.lane, *theme.text, 0.03) } else { *theme.lane }, false);
        self.grid(&p, theme, lane, lanes);
        let Some(track) = self.session.project.track_mut(id).cloned() else { return };
        let bg = ui.interact(lane.intersect(lanes), ui.scope_id().with(("lane", id)), Sense::click_and_drag());
        let free = ui.input(|i| i.modifiers.alt);
        if bg.clicked() {
            self.view.clips.clear();
            self.view.track = Some(id);
            if let Some(at) = bg.interact_pointer_pos() {
                let t = self.view.time(lanes, at.x);
                self.session.seek(self.playhead_at(t, free));
            }
        }
        if self.view.tool == Tool::Select {
            if bg.drag_started() && let Some(from) = ui.input(|i| i.pointer.press_origin()) {
                self.view.marquee = Some((self.view.time(lanes, from.x), from.y));
            }
            if bg.dragged() && let (Some((t, y)), Some(at)) = (self.view.marquee, bg.interact_pointer_pos()) {
                self.select_box((t, self.view.time(lanes, at.x)), (y, at.y));
            }
        }
        let color = theme.track(track.color);
        for clip in &track.clips {
            let x = self.view.x(lanes, clip.start)..=self.view.x(lanes, clip.end());
            let rect = Rect::from_x_y_ranges(x, lane.top() + 1.0..=lane.bottom() - 1.0);
            if rect.intersects(lanes) {
                self.draw_clip(&p, theme, clip, rect, lanes, color, track.mute || clip.muted || self.session.project.group_of(&track).is_some_and(|g| g.mute), db_to_gain(track.gain_db));
                self.edit_clip(ui, theme, clip, &track, rect, lanes);
            }
        }
        if let Some(rec) = &self.session.recording
            && let Some((_, peaks)) = rec.tracks.iter().find(|(t, _)| *t == id)
            && let peaks = peaks.lock().unwrap()
            && let Some(pass) = rec.now(peaks.len())
        {
            // Where the file would begin on the timeline.
            let start = (pass.start - pass.offset) as f64 / rec.rate();
            let from = pass.start as f64 / rec.rate();
            let rect = Rect::from_x_y_ranges(
                self.view.x(lanes, from)..=self.view.x(lanes, from + pass.len as f64 / rec.rate()),
                lane.top() + 1.0..=lane.bottom() - 1.0,
            );
            p.rect_filled(rect, theme.corner(), mix(*theme.lane, *theme.record, 0.3));

            let view = &self.view;
            waveform(&p, rect.intersect(lanes), mix(*theme.record, Color32::WHITE, 0.35), db_to_gain(track.gain_db), |a, b| {
                let at = |x: f32| ((view.time(lanes, x) - start) / rec.seconds_per_peak()).max(0.0) as usize;
                let (a, b) = (at(a), at(b).max(at(a) + 1).min(peaks.len()));
                peaks.get(a..b)?.iter().copied().reduce(crate::media::widen)
            });
        }
        self.drop_effect(ui, theme, id, lane.intersect(lanes));
    }

    /// Everything recorded on a track, one lane for each take. Dragging over a
    /// part of a take puts that part into the track.
    fn takes(&mut self, ui: &mut Ui, theme: &Theme, id: u64, area: Rect, lanes: Rect, below: Rect) {
        let Some(track) = self.session.project.track_mut(id).cloned() else { return };
        let color = theme.track(track.color);
        let height = area.height() / track.takes.len() as f32;
        let (mut chosen, mut remove) = (None, None);
        for (i, take) in track.takes.iter().enumerate() {
            let row = Rect::from_min_size(area.min + vec2(0.0, i as f32 * height), vec2(area.width(), height));
            if !row.intersects(below) {
                continue;
            }
            let p = ui.painter().with_clip_rect(lanes);
            let lane = row.with_min_x(lanes.left());
            theme.fill(&p, lane, 0, mix(*theme.lane, *theme.background, 0.5), false);
            let x = |t: f64| self.view.x(lanes, t);
            let rect = Rect::from_x_y_ranges(x(take.start)..=x(take.end()), lane.top() + 2.0..=lane.bottom() - 1.0);
            p.rect_filled(rect, theme.corner(), mix(*theme.lane, color, 0.1));
            // The parts that play stand out.
            let used: Vec<Rect> = track.clips.iter().filter(|c| c.source == take.source && ((c.start - c.offset) - (take.start - take.offset)).abs() < 1e-3)
                .map(|c| Rect::from_x_y_ranges(x(c.start.max(take.start))..=x(c.end().min(take.end())), rect.y_range())).filter(|r| r.is_positive()).collect();
            for r in &used {
                p.rect_filled(*r, theme.corner(), mix(*theme.lane, color, 0.42));
            }
            let dim = mix(*theme.lane, color, 0.45);
            let bright = if theme.dark { mix(color, Color32::WHITE, 0.45) } else { mix(color, Color32::BLACK, 0.4) };
            if let Some(Source::Ready(s)) = self.session.sources.get(&take.source) {
                let at = |x: f32| ((self.view.time(lanes, x) - take.start + take.offset) * s.rate as f64).max(0.0) as usize;
                let gain = db_to_gain(track.gain_db);
                waveform(&p, rect.intersect(lanes).shrink2(vec2(0.0, 2.0)), dim, gain, |a, b| s.range(at(a), at(b)));
                for r in &used {
                    waveform(&p, r.intersect(lanes).shrink2(vec2(0.0, 2.0)), bright, gain, |a, b| s.range(at(a), at(b)));
                }
            }

            let seen = rect.intersect(lanes);
            if seen.is_positive() {
                let r = ui.interact(seen, ui.scope_id().with(("take", take.id)), Sense::click_and_drag());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &take.name));
                if r.hovered() {
                    ui.set_cursor_icon(CursorIcon::Text);
                }
                let free = ui.input(|i| i.modifiers.alt);
                let time = |x: f32| self.view.snapped(self.view.time(lanes, x), &self.session.project, free);
                if r.dragged() || r.drag_stopped() {
                    let ends = ui.input(|i| i.pointer.press_origin()).zip(r.interact_pointer_pos());
                    let key = r.id.with("swipe");
                    if let Some((a, b)) = ends {
                        let (a, b) = (time(a.x), time(b.x));
                        let part = (a.min(b).max(take.start), a.max(b).min(take.end()));
                        ui.data_mut(|d| d.insert_temp(key, part));
                        p.rect_filled(Rect::from_x_y_ranges(x(part.0)..=x(part.1), rect.y_range()).intersect(lanes), 0, theme.accent.gamma_multiply(0.35));
                    }
                    if r.drag_stopped() {
                        chosen = ui.data(|d| d.get_temp::<(f64, f64)>(key)).map(|(a, b)| (i, a, b));
                    }
                }
                if r.double_clicked() {
                    chosen = Some((i, take.start, take.end()));
                }
                r.on_hover_text(tr("Drag over the part you want to keep. Double-click to use the whole take."));
            }

            let head = row.with_max_x(lanes.left() - 1.0);
            let clip = head.intersect(below);
            let p = ui.painter().with_clip_rect(clip);
            theme.fill(&p, head, 0, mix(*theme.header, *theme.background, 0.35), true);
            p.rect_filled(head.with_max_x(head.left() + 4.0), 0, color);
            p.hline(head.x_range(), head.bottom() - 0.5, super::theme::hair(theme.outline.gamma_multiply(0.6)));
            let ink = if used.is_empty() { *theme.text_dim } else { *theme.text };
            let text = p.with_clip_rect(head.with_max_x(head.right() - 54.0).intersect(clip));
            text.text(head.left_center() + vec2(26.0, 0.0), Align2::LEFT_CENTER, &take.name, FontId::proportional(11.0), ink);
            let tools = head.with_min_x(head.right() - 50.0);
            let mut ui = child(ui, ("take tools", take.id), tools, clip);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if tool_button(ui, theme, Glyph::Font(icon::CHECK), None, vec2(20.0, 18.0), tr("Use the whole take")).clicked() {
                    chosen = Some((i, take.start, take.end()));
                }
                if tool_button(ui, theme, Glyph::Font(icon::CLOSE), None, vec2(20.0, 18.0), tr("Remove this take")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some((i, from, to)) = chosen {
            self.view.clips.clear();
            self.view.track = Some(id);
            self.session.project.use_take(id, &track.takes[i], from, to);
        }
        if let (Some(i), Some(t)) = (remove, self.session.project.track_mut(id)) {
            t.takes.remove(i);
        }
    }

    /// Selects every clip that touches a box.

    fn select_box(&mut self, time: (f64, f64), height: (f32, f32)) {
        let (from, to) = (time.0.min(time.1), time.0.max(time.1));
        let (top, bottom) = (height.0.min(height.1), height.0.max(height.1));
        self.view.clips.clear();
        for row in self.view.rows.iter().filter(|r| r.top < bottom && r.bottom > top) {
            let track = self.session.project.tracks.iter().find(|t| t.id == row.track);
            let hit = track.iter().flat_map(|t| &t.clips).filter(|c| c.start < to && c.end() > from);
            self.view.clips.extend(hit.map(|c| c.id));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(&self, p: &Painter, theme: &Theme, clip: &Clip, rect: Rect, lanes: Rect, color: Color32, muted: bool, trim: f32) {
        let selected = self.view.clips.contains(&clip.id);
        let color = if muted { mix(color, *theme.control, 0.75) } else { color };
        let fill = mix(*theme.lane, color, if selected { 0.5 } else { 0.36 });
        p.rect_filled(rect, theme.corner(), fill);
        if !theme.gradient.is_empty() {
            gradient(p, rect.shrink(1.0), color.gamma_multiply(0.35), Color32::TRANSPARENT);
        }
        let title = rect.with_max_y(rect.top() + CLIP_TITLE);
        let bar = if selected { mix(color, Color32::WHITE, 0.35) } else { color };
        let r = theme.rounding;
        p.rect_filled(title, CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, bar);
        let seen = rect.intersect(lanes);
        let missing = matches!(self.session.sources.get(&clip.source), Some(Source::Failed));
        let mut label = if missing { format!("{}: {}", tr("File missing"), clip.name) } else { clip.name.clone() };
        if clip.gain_db != 0.0 {
            label += &format!("   {}", db_text(clip.gain_db));
        }
        if clip.pitch != 0.0 {
            label += &format!("   {:+} st", clip.pitch);
        }
        if clip.tone().is_some_and(|t| t.2 != 0) {
            label += &format!("   {}", tr("Notes changed"));
        }
        if clip.speed != 1.0 {
            label += &format!("   {:.0}%", clip.speed * 100.0);
        }
        if clip.tone().is_some() && self.session.being_made(clip) {
            label += &format!("   {}", tr("Working..."));
        }
        let text = p.with_clip_rect(title.shrink2(vec2(3.0, 0.0)).intersect(lanes));
        let mut x = seen.left() + 5.0;
        if clip.muted {
            text.text(pos2(x, title.center().y), Align2::LEFT_CENTER, icon::MUTE, theme::icons(9.0), ink_on(bar));
            x += 13.0;
        }
        text.text(pos2(x, title.center().y), Align2::LEFT_CENTER, label, FontId::proportional(10.0), ink_on(bar));
        let body = Rect::from_min_max(pos2(seen.left(), title.bottom()), seen.max);
        // Light on dark themes, deep on light ones.
        let wave = if theme.dark { mix(color, Color32::WHITE, 0.42) } else { mix(color, Color32::BLACK, 0.4) };
        match self.session.sources.get(&clip.source) {
            Some(Source::Ready(s)) => {
                let view = &self.view;
                let rate = s.rate as f64;
                let gain = db_to_gain(clip.gain_db) * trim;
                let source: &AudioSource = s;
                let at = |x: f32| (clip.source_time(view.time(lanes, x)) * rate).max(0.0) as usize;
                waveform(p, body.shrink2(vec2(0.0, 1.0)), wave, gain, |a, b| source.range(at(a), at(b)));
            }
            Some(Source::Loading) => {
                p.text(body.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, tr("Loading..."), FontId::proportional(11.0), *theme.text_dim);
            }
            _ => {}
        }
        self.show_silence(p, clip, body, lanes, theme.lane.gamma_multiply(0.8));
        // Fades darken the part they take away.
        let (fi, fo) = (self.view.x(lanes, clip.start + clip.fade_in), self.view.x(lanes, clip.end() - clip.fade_out));
        let (top, bottom) = (title.bottom(), rect.bottom());
        let shade = theme.lane.gamma_multiply(0.6);
        for (on, corner, inner) in [(clip.fade_in > 0.0, rect.left(), fi), (clip.fade_out > 0.0, rect.right(), fo)] {
            if on {
                p.add(Shape::convex_polygon(vec![pos2(corner, top), pos2(inner, top), pos2(corner, bottom)], shade, Stroke::NONE));
                p.line_segment([pos2(corner, bottom), pos2(inner, top)], Stroke::new(1.0, mix(color, Color32::WHITE, 0.6)));
            }
        }
        p.rect_stroke(rect, theme.corner(), super::theme::hair(if selected { *theme.text } else { mix(color, Color32::BLACK, 0.45) }), StrokeKind::Inside);
        if selected && rect.width() > 30.0 {
            for x in [fi.max(rect.left() + 4.0), fo.min(rect.right() - 4.0)] {
                p.circle(pos2(x, top), 3.0, *theme.text, Stroke::new(1.0, *theme.lane));
            }
        }
    }

    fn edit_clip(&mut self, ui: &mut Ui, theme: &Theme, clip: &Clip, track: &Track, rect: Rect, lanes: Rect) {
        let base = ui.scope_id().with(("clip", clip.id));
        let (free, add) = ui.input(|i| (i.modifiers.alt, i.modifiers.command || i.modifiers.shift));
        let seen = rect.intersect(lanes);
        let tool = self.view.tool;
        let sense = if tool == Tool::Select { Sense::click_and_drag() } else { Sense::click() };
        let body = ui.interact(seen, base.with(Grip::Body as u8), sense);
        if tool != Tool::Select {
            if body.hovered() {
                ui.set_cursor_icon(if tool == Tool::Split { CursorIcon::Text } else { CursorIcon::PointingHand });
            }
            let at = body.hover_pos().map(|p| self.view.snapped(self.view.time(lanes, p.x), &self.session.project, free));
            if let (Tool::Split, Some(t)) = (tool, at) {
                ui.painter().with_clip_rect(seen).vline(self.view.x(lanes, t), rect.y_range(), super::theme::hair(*theme.record));
            }
            if body.clicked() {
                match tool {
                    Tool::Split => at.into_iter().for_each(|t| self.split_at(t, Some(&[clip.id]))),
                    Tool::Erase => self.delete_clips(&[clip.id]),
                    _ => self.session.project.clip_mut(clip.id).into_iter().for_each(|c| c.muted = !c.muted),
                }
            }
            return;
        }

        let edge = (rect.width() / 4.0).min(6.0);
        let mut grips = vec![
            (Grip::Left, rect.with_max_x(rect.left() + edge)),
            (Grip::Right, rect.with_min_x(rect.right() - edge)),
        ];
        if self.view.clips.contains(&clip.id) && rect.width() > 30.0 {
            let y = rect.top() + CLIP_TITLE;
            let dot = |x: f32| Rect::from_center_size(pos2(x, y), vec2(13.0, 12.0));
            let fade_x = [self.view.x(lanes, clip.start + clip.fade_in), self.view.x(lanes, clip.end() - clip.fade_out)];
            grips.push((Grip::FadeIn, dot(fade_x[0].max(rect.left() + 4.0))));
            grips.push((Grip::FadeOut, dot(fade_x[1].min(rect.right() - 4.0))));
        }
        let mut all = vec![(Grip::Body, body)];
        for (grip, area) in grips {
            let area = area.intersect(lanes);
            if area.is_positive() {
                all.push((grip, ui.interact(area, base.with(grip as u8), Sense::click_and_drag())));
            }
        }
        for (grip, r) in all {
            if r.hovered() || r.dragged() {
                ui.set_cursor_icon(match grip {
                    Grip::Body => CursorIcon::Grab,
                    Grip::Left | Grip::Right => CursorIcon::ResizeHorizontal,
                    _ => CursorIcon::PointingHand,
                });
            }
            if r.clicked() {
                self.view.select(clip.id, add);
                self.view.track = Some(track.id);
                if let Some(at) = r.interact_pointer_pos().filter(|_| !add) {
                    let t = self.view.time(lanes, at.x);
                    self.session.seek(self.playhead_at(t, free));
                }
            }
            if (r.drag_started() || r.secondary_clicked()) && (grip != Grip::Body || !self.view.clips.contains(&clip.id)) {
                self.view.select(clip.id, false);
                self.view.track = Some(track.id);
            }
            if r.drag_started() && let Some(from) = ui.input(|i| i.pointer.press_origin()) {
                self.start_drag(grip, clip, from, ui.input(|i| i.modifiers.command));
            }
            if r.dragged() && let Some(at) = r.interact_pointer_pos() {
                self.drag_clip(clip.id, at, free);
            }
            if grip == Grip::Body && r.double_clicked() {
                self.open_notes(clip.id);
            }
            if grip == Grip::Body {
                context(&r).show(|ui| self.clip_menu(ui));
            }
        }
    }

    fn start_drag(&mut self, grip: Grip, clip: &Clip, from: Pos2, copy: bool) {
        let mut all = vec![];
        for (i, row) in self.view.rows.iter().enumerate() {
            let track = self.session.project.tracks.iter().find(|t| t.id == row.track);
            let moving = track.iter().flat_map(|t| &t.clips).filter(|c| self.view.clips.contains(&c.id));
            all.extend(moving.map(|c| (c.id, c.start, i)));
        }
        if copy && grip == Grip::Body {
            // The copies stay behind and the originals move.
            let project = &mut self.session.project;
            for (id, ..) in &all {
                let new = project.new_id();
                for t in &mut project.tracks {
                    if let Some(c) = t.clips.iter().find(|c| c.id == *id) {
                        let stay = Clip { id: new, ..c.clone() };
                        t.clips.push(stay);
                        break;
                    }
                }
            }
        }
        self.view.drag = Some(Drag { grip, clip: clip.clone(), all, from });
    }

    fn drag_clip(&mut self, id: u64, at: Pos2, free: bool) {
        let Some(drag) = self.view.drag.as_ref().filter(|d| d.clip.id == id) else { return };
        let was = &drag.clip;
        let moved = (at.x - drag.from.x) as f64 / self.view.zoom;
        let source_len = match self.session.sources.get(&was.source) {
            Some(Source::Ready(s)) => s.duration() / was.speed,
            _ => was.offset + was.len,
        };
        let project = &self.session.project;
        let start = self.view.snapped(was.start + moved, project, free);
        let end = self.view.snapped(was.end() + moved, project, free);
        if drag.grip == Grip::Body {
            // The group keeps its shape, so its outermost clips set the limits.
            let first = drag.all.iter().map(|c| c.1).fold(f64::MAX, f64::min);
            let by = (start - was.start).max(-first);
            let rows = self.view.row_at(at.y) as i64 - self.view.row_at(drag.from.y) as i64;
            let top = drag.all.iter().map(|c| c.2).min().unwrap_or(0) as i64;
            let bottom = drag.all.iter().map(|c| c.2).max().unwrap_or(0) as i64;
            let rows = rows.clamp(-top, self.view.rows.len() as i64 - 1 - bottom);
            for (id, from, row) in &drag.all {
                let target = self.view.rows[(*row as i64 + rows) as usize].track;
                let tracks = &mut self.session.project.tracks;
                let Some(now) = tracks.iter().position(|t| t.clips.iter().any(|c| c.id == *id)) else { continue };
                let i = tracks[now].clips.iter().position(|c| c.id == *id).unwrap();
                tracks[now].clips[i].start = from + by;
                if tracks[now].id != target {
                    let clip = tracks[now].clips.remove(i);
                    tracks.iter_mut().find(|t| t.id == target).unwrap().clips.push(clip);
                }
                if *id == was.id {
                    self.view.track = Some(target);
                }
            }
            return;
        }
        let Some(clip) = self.session.project.clip_mut(id) else { return };
        match drag.grip {
            Grip::Body => {}
            Grip::Left => {
                let start = start.max(was.start - was.offset).min(was.end() - MIN_CLIP).max(0.0);
                clip.start = start;
                clip.offset = was.offset + start - was.start;
                clip.len = was.end() - start;
                clip.fade_in = was.fade_in.min(clip.len);
                clip.fade_out = was.fade_out.min(clip.len - clip.fade_in);
            }
            Grip::Right => {
                clip.len = (end - was.start).max(MIN_CLIP).min(source_len - was.offset);
                clip.fade_out = was.fade_out.min(clip.len);
                clip.fade_in = was.fade_in.min(clip.len - clip.fade_out);
            }
            Grip::FadeIn => clip.fade_in = (was.fade_in + moved).clamp(0.0, was.len - was.fade_out),
            Grip::FadeOut => clip.fade_out = (was.fade_out - moved).clamp(0.0, was.len - was.fade_in),
        }
    }

    pub fn clip_menu(&mut self, ui: &mut Ui) {
        let item = |ui: &mut Ui, text: &str, keys: &str| ui.add(Button::new(text).shortcut_text(keys)).clicked();
        if item(ui, tr("Cut"), "Ctrl+X") {
            self.copy_clips(ui.ctx());
            self.delete_selected();
        }
        if item(ui, tr("Copy"), "Ctrl+C") {
            self.copy_clips(ui.ctx());
        }
        if item(ui, tr("Duplicate"), "Ctrl+D") {
            self.duplicate_clips();
        }
        if item(ui, tr("Split at playhead"), "S") {
            self.split();
        }
        ui.separator();
        if item(ui, tr("Mute clip"), "Ctrl+M") {
            self.mute_clips();
        }
        if item(ui, tr("Normalize"), "") {
            self.normalize_clips();
        }
        if let [id] = self.view.clips[..] && item(ui, tr("Edit notes..."), "") {
            self.open_notes(id);
        }
        if item(ui, tr("Make harmonies..."), "") {
            self.open_harmony();
        }
        if let [_] = self.view.clips[..] && self.can_have_split() && item(ui, tr("Separate the voice..."), "") {
            self.open_split();
        }
        if item(ui, tr("Cut silence..."), "") {
            self.open_silence();
        }
        if item(ui, tr("Crossfade overlaps"), "X") {
            self.crossfade();
        }
        let several = self.session.project.tracks.iter().any(|t| t.clips.iter().filter(|c| !c.muted && self.view.clips.contains(&c.id)).count() > 1);
        if ui.add_enabled(several, Button::new(tr("Merge into one clip"))).clicked() {
            self.session.merge_clips(&self.view.clips);
        }
        ui.separator();
        if item(ui, tr("Delete clip"), "Delete") {
            self.delete_selected();
        }
    }

    // ---- Clip commands ----

    /// Splits the selected clips, or every clip under the playhead.
    pub fn split(&mut self) {
        let t = self.session.position();
        let chosen = self.view.clips.clone();
        let hit = chosen.iter().any(|id| self.session.project.clip_mut(*id).is_some_and(|c| c.start < t && t < c.end()));
        self.split_at(t, hit.then_some(&chosen));
    }

    fn split_at(&mut self, t: f64, only: Option<&[u64]>) {
        let project = &mut self.session.project;
        let mut next = project.next_id;
        for track in &mut project.tracks {
            let mut parts = vec![];
            for clip in track.clips.iter_mut().filter(|c| only.is_none_or(|ids| ids.contains(&c.id))) {
                if let Some(right) = clip.split(t, next + 1) {
                    next += 1;
                    parts.push(right);
                }
            }
            track.clips.extend(parts);
        }
        project.next_id = next;
    }

    fn delete_clips(&mut self, ids: &[u64]) {
        for t in &mut self.session.project.tracks {
            t.clips.retain(|c| !ids.contains(&c.id));
        }
        self.view.clips.retain(|c| !ids.contains(c));
    }

    pub fn delete_selected(&mut self) {
        let ids = std::mem::take(&mut self.view.clips);
        self.delete_clips(&ids);
    }

    /// The selected clips with the index of their track.
    fn chosen(&self) -> Vec<(usize, Clip)> {
        let tracks = self.session.project.tracks.iter().enumerate();
        tracks.flat_map(|(i, t)| t.clips.iter().filter(|c| self.view.clips.contains(&c.id)).map(move |c| (i, c.clone()))).collect()
    }

    fn insert(&mut self, clips: Vec<(usize, Clip)>, by: f64) {
        self.view.clips.clear();
        for (track, mut clip) in clips {
            clip.id = self.session.project.new_id();
            clip.start += by;
            if let Some(t) = self.session.project.tracks.get_mut(track) {
                self.view.clips.push(clip.id);
                t.clips.push(clip);
            }
        }
    }

    pub fn duplicate_clips(&mut self) {
        let clips = self.chosen();
        let first = clips.iter().map(|(_, c)| c.start).fold(f64::MAX, f64::min);
        let last = clips.iter().map(|(_, c)| c.end()).fold(0.0, f64::max);
        if !clips.is_empty() {
            self.insert(clips, last - first);
        }
    }

    pub fn copy_clips(&mut self, ctx: &Context) {
        let clips = self.chosen();
        if let Some((_, c)) = clips.first() {
            // Windows reports Ctrl+V only while its clipboard holds text.
            ctx.copy_text(c.name.clone());
            self.clipboard = clips;
        }
    }

    /// Pastes at the playhead, starting from the selected track.
    pub fn paste_clips(&mut self) {
        let at = self.session.position();
        let first = self.clipboard.iter().map(|(_, c)| c.start).fold(f64::MAX, f64::min);
        let Some(top) = self.clipboard.iter().map(|(i, _)| *i).min() else { return };
        let rows: Vec<usize> = (0..self.session.project.tracks.len()).filter(|i| self.session.project.tracks[*i].kind == Kind::Audio).collect();
        let row = |i: usize| rows.iter().position(|r| *r == i);
        let chosen = self.session.project.tracks.iter().position(|t| Some(t.id) == self.view.track);
        let to = chosen.and_then(row).or(row(top)).unwrap_or(0);
        let from = row(top).unwrap_or(0);
        let Some(end) = rows.len().checked_sub(1) else { return };
        let clips = self.clipboard.iter().map(|(i, c)| (rows[(row(*i).unwrap_or(from).saturating_sub(from) + to).min(end)], c.clone()));
        let clips = clips.collect();
        self.insert(clips, at - first);
    }

    pub fn mute_clips(&mut self) {
        let muted = self.chosen().iter().all(|(_, c)| c.muted);
        for id in self.view.clips.clone() {
            if let Some(c) = self.session.project.clip_mut(id) {
                c.muted = !muted;
            }
        }
    }

    /// Brings the loudest clip of a track to -6 dB.
    pub fn auto_gain(&mut self, id: u64) {
        let Some(track) = self.session.project.track_mut(id) else { return };
        let mut peak = 0f32;
        for c in track.clips.iter().filter(|c| !c.muted) {
            let Some(Source::Ready(s)) = self.session.sources.get(&c.source) else { continue };
            let at = |t: f64| (t * c.speed * s.rate as f64) as usize;
            if let Some([lo, hi]) = s.range(at(c.offset), at(c.offset + c.len)) {
                peak = peak.max(hi.max(-lo) * db_to_gain(c.gain_db));
            }
        }
        if peak > 0.0005 {
            track.gain_db = (-6.0 - gain_to_db(peak)).clamp(-12.0, 36.0);
        }
    }

    /// Raises or lowers each selected clip so that it peaks at 0 dB.
    pub fn normalize_clips(&mut self) {
        for (_, c) in self.chosen() {
            let Some(Source::Ready(s)) = self.session.sources.get(&c.source) else { continue };
            let at = |t: f64| (t * c.speed * s.rate as f64) as usize;
            let peak = s.range(at(c.offset), at(c.offset + c.len)).map_or(0.0, |[lo, hi]| hi.max(-lo));
            if peak > 0.001 && let Some(clip) = self.session.project.clip_mut(c.id) {
                clip.gain_db = (-gain_to_db(peak)).clamp(-40.0, 24.0);
            }
        }
    }

    /// Blends each selected clip into the clips it overlaps.
    pub fn crossfade(&mut self) {
        for t in &mut self.session.project.tracks {
            let mut order: Vec<usize> = (0..t.clips.len()).collect();
            order.sort_by(|a, b| t.clips[*a].start.total_cmp(&t.clips[*b].start));
            for pair in order.windows(2) {
                let (a, b) = (t.clips[pair[0]].clone(), t.clips[pair[1]].clone());
                let shared = a.end() - b.start;
                let wanted = self.view.clips.contains(&a.id) || self.view.clips.contains(&b.id);
                if wanted && shared > 0.0 && shared < a.len.min(b.len) {
                    t.clips[pair[0]].fade_out = shared.min(a.len - a.fade_in);
                    t.clips[pair[1]].fade_in = shared.min(b.len - b.fade_out);
                }
            }
        }
    }
}

/// `m:ss`, with the fraction only where it matters.
fn short_clock(t: f64) -> String {
    let text = clock(t + 0.0004);
    text.strip_suffix(".000").map(String::from).unwrap_or(text)
}

/// Draws one column per screen pixel. `level` gets the span of a column.
fn waveform(p: &Painter, rect: Rect, color: Color32, gain: f32, level: impl Fn(f32, f32) -> Option<[f32; 2]>) {
    if !rect.is_positive() {
        return;
    }
    let px = 1.0 / p.pixels_per_point();
    let mid = rect.center().y;
    let half = rect.height() / 2.0;
    let mut mesh = Mesh::default();
    let mut x = (rect.left() / px).floor() * px;
    while x < rect.right() {
        if let Some([lo, hi]) = level(x, x + px) {
            let y = |v: f32| mid - (v * gain).clamp(-1.0, 1.0) * half;
            // At least a hairline, so silence still shows as a line.
            let (top, bottom) = (y(hi).min(mid - px / 2.0), y(lo).max(mid + px / 2.0));
            mesh.add_colored_rect(Rect::from_min_max(pos2(x, top), pos2(x + px, bottom)), color);
        }
        x += px;
    }
    p.with_clip_rect(rect.intersect(p.clip_rect())).add(Shape::mesh(mesh));
}

pub fn child(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, rect: Rect, clip: Rect) -> Ui {
    let mut c = ui.new_child(UiBuilder::new().id_salt(("child", salt)).max_rect(rect).layout(Layout::top_down(Align::Min)));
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
