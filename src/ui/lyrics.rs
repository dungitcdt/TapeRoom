//! The words of the song: large to sing from, as text, and with their times.

use super::App;
use super::theme::{Theme, digits, hair, strong};
use super::timeline::child;
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::lyrics;
use eframe::egui::*;

/// Pages of the window.
pub const SING: usize = 0;
pub const TEXT: usize = 1;
pub const TIMING: usize = 2;

/// Height of the lane on the timeline.
pub const LANE: f32 = 24.0;

#[derive(Default)]
pub struct State {
    pub open: bool,
    pub page: usize,
    /// The line that gets its time next.
    pub next: usize,
    /// Bring that line into view.
    follow: bool,
}

impl App {
    /// Shows the lyrics after a file was opened, on the page that is of use.
    fn lyrics_opened(&mut self) {
        let timed = self.session.project.lyrics.iter().any(|l| l.time.is_some());
        self.words = State { open: true, page: if timed { SING } else { TIMING }, ..Default::default() };
        self.words.next = lyrics::with_words(&self.session.project.lyrics, 0).unwrap_or(0);
    }

    /// The line at hand is sung now; on to the next one.
    pub fn time_line(&mut self) {
        let t = self.session.position();
        let lines = &mut self.session.project.lyrics;
        let Some(i) = lyrics::with_words(lines, self.words.next) else { return };
        lyrics::set_time(lines, i, t);
        self.words.next = lyrics::with_words(lines, i + 1).unwrap_or(lines.len());
        self.words.follow = true;
    }

    pub fn lyrics_window(&mut self, ctx: &Context) {
        if std::mem::take(&mut self.session.new_lyrics) {
            self.lyrics_opened();
        }
        if !self.words.open {
            return;
        }
        let theme = self.theme.clone();
        let mut open = true;
        let at = ctx.content_rect().center_top() + vec2(-270.0, 120.0);
        let window = Window::new("").default_size(vec2(540.0, 330.0)).min_size(vec2(330.0, 210.0)).default_pos(at);
        tool_window(ctx, &theme, window, Id::unique("lyrics window"), tr("Lyrics"), &mut open, |ui| {
            tabs(ui, &theme, &[tr("Sing"), tr("Text"), tr("Timing")], &mut self.words.page);
            ui.add_space(4.0);
            match self.words.page {
                SING => self.sing_page(ui, &theme),
                TEXT => self.text_page(ui),
                _ => self.timing_page(ui, &theme),
            }
        });
        self.words.open = open;
    }

    fn sing_page(&mut self, ui: &mut Ui, theme: &Theme) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size().max(vec2(300.0, 140.0)), Sense::hover());
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, theme.corner(), *theme.lcd);
        let ink = *theme.lcd_text;
        let lines = &self.session.project.lyrics;
        if !lines.iter().any(|l| l.time.is_some()) {
            let text = if lines.is_empty() { tr("No lyrics yet. Write them on the Text page, or drop an LRC file here.") } else { tr("No line has a time yet. Give them their times on the Timing page.") };
            let text = p.layout(text.into(), FontId::proportional(13.0), ink.gamma_multiply(0.7), rect.width() - 40.0);
            p.galley(rect.center() - text.size() / 2.0, text, ink);
            return;
        }
        let shown = lyrics::shown(lines, self.session.position());
        let room = rect.shrink2(vec2(18.0, 10.0));
        // As large as fits into this height.
        let fitting = |text: &str, height: f32, color: Color32| {
            let mut size = (height * 0.8).clamp(12.0, 96.0).round();
            loop {
                let mut job = text::LayoutJob::simple(text.trim().into(), strong(size), color, room.width());
                job.halign = Align::Center;
                let galley = p.layout_job(job);
                if galley.size().y <= height || size <= 12.0 {
                    return galley;
                }
                size = (size * 0.88).floor().max(12.0);
            }
        };
        if let Some(i) = shown.now {
            let g = fitting(&lines[i].text, room.height() * 0.6, ink);
            let y = room.top() + (room.height() * 0.62 - g.size().y) / 2.0;
            p.galley(pos2(room.center().x, y), g, ink);
        } else if let Some((_, wait)) = shown.next {
            // Counts down through a pause.
            let at = pos2(room.center().x, room.top() + room.height() * 0.31);
            if wait > 4.0 {
                p.text(at, Align2::CENTER_CENTER, format!("{wait:.0}"), digits(30.0), ink.gamma_multiply(0.45));
            } else {
                for n in 0..4 {
                    let on = wait > n as f64;
                    p.circle_filled(at + vec2((1.5 - n as f32) * 26.0, 0.0), 6.0, if on { theme.on_display(theme.accent) } else { ink.gamma_multiply(0.18) });
                }
            }
        }
        if let Some((i, _)) = shown.next {
            let color = ink.gamma_multiply(if shown.now.is_some() { 0.5 } else { 0.85 });
            let g = fitting(&lines[i].text, room.height() * 0.3, color);
            p.galley(pos2(room.center().x, room.bottom() - (room.height() * 0.34 + g.size().y) / 2.0), g, color);
        }
    }

    fn text_page(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button(tr("Open file...")).clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter(tr("Lyrics"), &crate::session::LYRICS_TYPES).pick_file()
            {
                let at = self.session.position();
                self.session.import(path, at);
            }
            let any = !self.session.project.lyrics.is_empty();
            if ui.add_enabled(any, Button::new(tr("Save as LRC..."))).clicked() {
                let name = format!("{}.lrc", self.project_name());
                if let Some(path) = rfd::FileDialog::new().add_filter("LRC", &["lrc"]).set_file_name(name).save_file()
                    && let Err(e) = std::fs::write(&path, lyrics::write(&self.session.project.lyrics))
                {
                    self.session.messages.push(format!("{}: {e}", path.display()));
                }
            }
        });
        let lines = &mut self.session.project.lyrics;
        let mut text = lyrics::text(lines);
        let size = ui.available_size();
        ScrollArea::vertical().max_height(size.y.max(120.0)).auto_shrink([false, false]).show(ui, |ui| {
            let edit = TextEdit::multiline(&mut text).hint_text(tr("Write or paste the lyrics here, a line of the song in each line")).desired_width(f32::INFINITY);
            if ui.add_sized(vec2(ui.available_width(), size.y.max(120.0) - 4.0), edit).changed() {
                lyrics::set_text(lines, &text);
            }
        });
    }

    fn timing_page(&mut self, ui: &mut Ui, theme: &Theme) {
        if self.session.project.lyrics.is_empty() {
            ui.label(tr("No lyrics yet. Write them on the Text page, or drop an LRC file here."));
            ui.allocate_space(ui.available_size());
            return;
        }
        let (mut tap, mut seek) = (false, None);
        ui.horizontal(|ui| {
            tap = ui.button(tr("Sung now (Enter)")).on_hover_text(tr("Play the song and press this when the marked line begins")).clicked();
            ui.separator();
            for by in [-0.1, 0.1] {
                if ui.button(format!("{by:+.1} s")).on_hover_text(tr("Moves all lines")).clicked() {
                    lyrics::shift(&mut self.session.project.lyrics, by);
                }
            }
            if ui.button(tr("Clear all times")).clicked() {
                self.session.project.lyrics.iter_mut().for_each(|l| l.time = None);
                self.words.next = lyrics::with_words(&self.session.project.lyrics, 0).unwrap_or(0);
            }
        });
        if tap {
            self.time_line();
        }
        let now = lyrics::shown(&self.session.project.lyrics, self.session.position()).now;
        let next = lyrics::with_words(&self.session.project.lyrics, self.words.next);
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (i, line) in self.session.project.lyrics.iter_mut().enumerate() {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, next == Some(i), &line.text));
                let clear = Rect::from_center_size(rect.right_center() - vec2(13.0, 0.0), Vec2::splat(17.0));
                let c = (line.time.is_some() && (r.hovered() || ui.rect_contains_pointer(clear))).then(|| ui.interact(clear, ui.scope_id().with(("no time", i)), Sense::click()));
                let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                if next == Some(i) {
                    p.rect_filled(rect, 3, *theme.control);
                    p.rect_filled(rect.with_max_x(rect.left() + 3.0), 1, *theme.accent);
                } else if r.hovered() {
                    p.rect_filled(rect, 3, theme.control.gamma_multiply(0.5));
                }
                let time = line.time.map_or("--:--".into(), |t| format!("{}:{:05.2}", t as u32 / 60, t % 60.0));
                p.text(pos2(rect.left() + 62.0, rect.center().y), Align2::RIGHT_CENTER, time, digits(11.0), *theme.text_dim);
                let color = if now == Some(i) { *theme.accent } else { *theme.text };
                p.text(pos2(rect.left() + 76.0, rect.center().y), Align2::LEFT_CENTER, &line.text, FontId::proportional(12.0), color);
                if let Some(c) = c {
                    p.text(clear.center(), Align2::CENTER_CENTER, icon::CLOSE, super::theme::icons(8.0), if c.hovered() { *theme.text } else { *theme.text_dim });
                    if c.on_hover_text(tr("Take the time away")).clicked() {
                        line.time = None;
                        continue;
                    }
                }
                if next == Some(i) && std::mem::take(&mut self.words.follow) {
                    r.scroll_to_me(Some(Align::Center));
                }
                if r.clicked() {
                    self.words.next = i;
                    seek = line.time;
                }
            }
        });
        if let Some(t) = seek {
            self.session.seek(t);
        }
    }

    /// The lines along the timeline. Dragging one gives it another time.
    pub fn lyrics_lane(&mut self, ui: &mut Ui, theme: &Theme, row: Rect, lanes: Rect) {
        let lane = row.with_min_x(lanes.left());
        let p = ui.painter().with_clip_rect(lanes);
        theme.fill(&p, lane, 0, *theme.lane, false);
        self.grid(&p, theme, lane, lanes);
        let timed: Vec<(usize, f64)> = self.session.project.lyrics.iter().enumerate().filter_map(|(i, l)| Some((i, l.time?))).collect();
        let last = self.session.project.end();
        let mut moved = None;
        for (n, (i, t)) in timed.iter().copied().enumerate() {
            let text = self.session.project.lyrics[i].text.clone();
            if text.trim().is_empty() {
                continue;
            }
            let end = timed.get(n + 1).map_or((t + 5.0).min(last.max(t + 1.0)), |(_, e)| *e);
            let rect = Rect::from_x_y_ranges(self.view.x(lanes, t)..=self.view.x(lanes, end) - 1.0, lane.top() + 2.0..=lane.bottom() - 2.0);
            let seen = rect.intersect(lanes);
            if !seen.is_positive() {
                continue;
            }
            let r = ui.interact(seen, ui.scope_id().with(("lyric", i)), Sense::click_and_drag());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &text));
            p.rect_filled(rect, 3, mix(*theme.lane, *theme.accent, if r.hovered() || r.dragged() { 0.42 } else { 0.28 }));
            p.vline(rect.left() + 0.5, rect.y_range(), hair(*theme.accent));
            p.with_clip_rect(seen).text(pos2(rect.left().max(lanes.left()) + 6.0, rect.center().y), Align2::LEFT_CENTER, text.trim(), FontId::proportional(11.0), *theme.text);
            let grab = r.id.with("grab");
            if r.drag_started() && let Some(at) = ui.input(|i| i.pointer.press_origin()) {
                ui.data_mut(|d| d.insert_temp(grab, self.view.time(lanes, at.x) - t));
            }
            if r.dragged() && let (Some(at), Some(by)) = (r.interact_pointer_pos(), ui.data(|d| d.get_temp::<f64>(grab))) {
                // It stays between its neighbours.
                let from = n.checked_sub(1).map_or(0.0, |n| timed[n].1 + 0.05);
                let to = timed.get(n + 1).map_or(f64::MAX, |(_, e)| e - 0.05);
                moved = Some((i, (self.view.time(lanes, at.x) - by).min(to).max(from)));
            }
            if r.clicked() {
                self.session.seek(t);
            }
            r.on_hover_text(trf("{}\nDrag to move it, click to play from here", &[&text.trim()]));
        }
        if let Some((i, t)) = moved {
            self.session.project.lyrics[i].time = Some(t);
        }
        let head = row.with_max_x(lanes.left() - 1.0);
        let clip = head.intersect(ui.clip_rect().with_min_y(lanes.top()));
        let mut ui = child(ui, "lyrics head", head.shrink2(vec2(8.0, 0.0)), clip);
        theme.fill(ui.painter(), head, 0, *theme.header, true);
        ui.horizontal_centered(|ui| {
            ui.label(RichText::new(tr("Lyrics")).font(strong(12.0)));
            let on = self.words.open.then_some(*theme.accent);
            if tool_button(ui, theme, Glyph::Font(icon::TEXT), on, vec2(24.0, 18.0), tr("Show the lyrics (F6)")).clicked() {
                self.words.open = !self.words.open;
            }
        });
    }
}
