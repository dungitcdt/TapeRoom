//! Small drawn controls shared by the panels. They take every colour from the
//! theme.

use super::theme::Theme;
use crate::engine::StripState;
use crate::i18n::trf;
use crate::model::{MIN_DB, gain_to_db};
use eframe::egui::*;
use std::collections::HashMap;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Start,
    Stop,
    Play,
    Record,
    Loop,
    Metronome,
}

/// A transport button. The tooltip doubles as its accessible name.
pub fn icon_button(ui: &mut Ui, theme: &Theme, icon: Icon, on: Option<Color32>, tip: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(38.0, 32.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on.is_some(), tip));
    let fill = on.unwrap_or(if r.hovered() { *theme.control_hover } else { *theme.control });
    let ink = if on.is_some() {
        *theme.text_on_color
    } else if icon == Icon::Record {
        *theme.record
    } else {
        *theme.text
    };
    let p = ui.painter();
    p.rect_filled(rect, theme.corner(), fill);
    if r.has_focus() {
        p.rect_stroke(rect, theme.corner(), Stroke::new(1.5, *theme.accent), StrokeKind::Outside);
    }
    let c = rect.center();
    let line = Stroke::new(1.8, ink);
    match icon {
        Icon::Start => {
            p.rect_filled(Rect::from_center_size(c - vec2(6.0, 0.0), vec2(2.5, 12.0)), 0, ink);
            p.add(Shape::convex_polygon(vec![c + vec2(-4.0, 0.0), c + vec2(6.0, -6.0), c + vec2(6.0, 6.0)], ink, Stroke::NONE));
        }
        Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, vec2(11.0, 11.0)), 1, ink);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(vec![c + vec2(-5.0, -7.0), c + vec2(7.0, 0.0), c + vec2(-5.0, 7.0)], ink, Stroke::NONE));
        }
        Icon::Record => {
            p.circle_filled(c, 6.5, ink);
        }
        Icon::Loop => {
            p.rect_stroke(Rect::from_center_size(c, vec2(18.0, 10.0)), 5, line, StrokeKind::Middle);
            let tip = c + vec2(3.0, -5.0);
            p.add(Shape::convex_polygon(vec![tip + vec2(-3.0, -4.0), tip + vec2(3.0, 0.0), tip + vec2(-3.0, 4.0)], ink, Stroke::NONE));
        }
        Icon::Metronome => {
            p.line(vec![c + vec2(-3.0, -8.0), c + vec2(3.0, -8.0), c + vec2(7.0, 8.0), c + vec2(-7.0, 8.0), c + vec2(-3.0, -8.0)], line);
            p.line_segment([c + vec2(0.0, 5.0), c + vec2(7.0, -6.0)], line);
        }
    }
    r.on_hover_text(tip).clicked()
}

/// A lettered on/off button such as M, S or R.
pub fn letter_toggle(ui: &mut Ui, theme: &Theme, letter: &str, on: &mut bool, color: Color32, tip: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    if r.clicked() {
        *on = !*on;
    }
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, tip));
    let fill = if *on {
        color
    } else if r.hovered() {
        *theme.control_hover
    } else {
        *theme.control
    };
    let ink = if *on { *theme.text_on_color } else { *theme.text };
    ui.painter().rect_filled(rect, theme.corner(), fill);
    if r.has_focus() {
        ui.painter().rect_stroke(rect, theme.corner(), Stroke::new(1.5, *theme.accent), StrokeKind::Outside);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, letter, FontId::proportional(13.0), ink);
    r.on_hover_text(tip);
}

pub const MAX_DB: f32 = 6.0;

/// Fader travel for a level: more room near 0 dB, where it matters.
fn db_to_pos(db: f32) -> f32 {
    ((db.max(MIN_DB) - MIN_DB) / (MAX_DB - MIN_DB)).clamp(0.0, 1.0).powf(1.8)
}
fn pos_to_db(pos: f32) -> f32 {
    MIN_DB + pos.clamp(0.0, 1.0).powf(1.0 / 1.8) * (MAX_DB - MIN_DB)
}

pub fn db_text(db: f32) -> String {
    if db <= MIN_DB { "-∞ dB".into() } else { trf("{} dB", &[&format!("{db:+.1}")]) }
}

/// A volume slider. Double-click returns to 0 dB, and arrow keys move by 1 dB.
pub fn fader(ui: &mut Ui, theme: &Theme, db: &mut f32, size: Vec2, name: &str) {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let vertical = size.y > size.x;
    let (length, knob) = if vertical { (rect.height() - 16.0, vec2(rect.width(), 16.0)) } else { (rect.width() - 12.0, vec2(12.0, rect.height())) };
    if r.dragged() {
        // Relative movement, so touching the fader never makes the level jump.
        let d = if vertical { -r.drag_delta().y } else { r.drag_delta().x };
        let fine = if ui.input(|i| i.modifiers.shift) { 0.2 } else { 1.0 };
        let key = r.id.with("pos");
        let from = if r.drag_started() { db_to_pos(*db) } else { ui.data(|m| m.get_temp(key)).unwrap_or(db_to_pos(*db)) };
        let to = from + d / length * fine;
        ui.data_mut(|m| m.insert_temp(key, to));
        *db = pos_to_db(to);
        if db.abs() < 0.3 && fine == 1.0 {
            *db = 0.0;
        }
    }
    if r.double_clicked() {
        *db = 0.0;
    }
    if r.has_focus() {
        ui.input(|i| {
            let step = i.num_presses(Key::ArrowUp) as f32 - i.num_presses(Key::ArrowDown) as f32;
            *db = (*db + step).clamp(MIN_DB, MAX_DB);
        });
    }
    r.widget_info(|| WidgetInfo::slider(true, *db as f64, name));
    let p = ui.painter();
    let pos = db_to_pos(*db);
    let zero = db_to_pos(0.0);
    let track = Color32::from(*theme.background);
    let handle = if r.hovered() || r.dragged() { *theme.text } else { *theme.text_dim };
    if vertical {
        let y = |t: f32| rect.bottom() - 8.0 - t * length;
        p.rect_filled(Rect::from_center_size(rect.center(), vec2(5.0, length + 6.0)), 2, track);
        p.hline(rect.x_range(), y(zero), Stroke::new(1.0, *theme.outline));
        let k = Rect::from_center_size(pos2(rect.center().x, y(pos)), knob);
        p.rect_filled(k, theme.corner(), handle);
        p.hline(k.x_range().shrink(3.0), k.center().y, Stroke::new(1.5, *theme.background));
    } else {
        let x = |t: f32| rect.left() + 6.0 + t * length;
        p.rect_filled(Rect::from_center_size(rect.center(), vec2(length + 6.0, 4.0)), 2, track);
        p.rect_filled(Rect::from_x_y_ranges(rect.left() + 3.0..=x(pos), rect.center().y - 2.0..=rect.center().y + 2.0), 2, theme.accent.gamma_multiply(0.7));
        let k = Rect::from_center_size(pos2(x(pos), rect.center().y), knob);
        p.rect_filled(k, theme.corner(), handle);
    }
    r.on_hover_text(format!("{name}: {}", db_text(*db)));
}

/// Left/right balance. Double-click centres it.
pub fn pan(ui: &mut Ui, theme: &Theme, value: &mut f32, width: f32, name: &str) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click_and_drag());
    if r.dragged() {
        let key = r.id.with("pos");
        let from = if r.drag_started() { *value } else { ui.data(|m| m.get_temp(key)).unwrap_or(*value) };
        let to = (from + r.drag_delta().x / width * 2.0).clamp(-1.2, 1.2);
        ui.data_mut(|m| m.insert_temp(key, to));
        *value = if to.abs() < 0.04 { 0.0 } else { to.clamp(-1.0, 1.0) };
    }
    if r.double_clicked() {
        *value = 0.0;
    }
    if r.has_focus() {
        ui.input(|i| {
            let step = i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32;
            *value = (*value + step * 0.05).clamp(-1.0, 1.0);
        });
    }
    r.widget_info(|| WidgetInfo::slider(true, *value as f64, name));
    let p = ui.painter();
    let x = |v: f32| rect.center().x + v * (width / 2.0 - 4.0);
    let y = rect.center().y;
    p.rect_filled(Rect::from_center_size(rect.center(), vec2(width - 2.0, 4.0)), 2, *theme.background);
    let (a, b) = (x(0.0).min(x(*value)), x(0.0).max(x(*value)));
    p.rect_filled(Rect::from_x_y_ranges(a..=b, y - 2.0..=y + 2.0), 0, *theme.accent);
    p.vline(x(0.0), y - 5.0..=y + 5.0, Stroke::new(1.0, *theme.outline));
    p.circle_filled(pos2(x(*value), y), 5.0, if r.hovered() || r.dragged() { *theme.text } else { *theme.text_dim });
    let text = match (*value * 100.0).round() as i32 {
        0 => "C".into(),
        v if v < 0 => format!("L{}", -v),
        v => format!("R{v}"),
    };
    r.on_hover_text(format!("{name}: {text}"));
}

#[derive(Clone, Copy)]
struct Level {
    now: f32,
    hold: f32,
    held_at: Instant,
    clipped: bool,
}

/// Meter levels with fall-back and peak hold, read once per frame.
#[derive(Default)]
pub struct Meters(HashMap<u64, [Level; 2]>);

impl Meters {
    pub fn read(&mut self, id: u64, strip: &StripState, dt: f32) {
        let new = Level { now: MIN_DB, hold: MIN_DB, held_at: Instant::now(), clipped: false };
        let levels = self.0.entry(id).or_insert([new; 2]);
        for (level, peak) in levels.iter_mut().zip(strip.peak.take()) {
            let db = gain_to_db(peak);
            level.now = db.max(level.now - 26.0 * dt).max(MIN_DB);
            level.clipped |= peak > 1.0;
            if db >= level.hold {
                (level.hold, level.held_at) = (db, Instant::now());
            } else if level.held_at.elapsed().as_secs_f32() > 1.5 {
                level.hold = (level.hold - 30.0 * dt).max(MIN_DB);
            }
        }
    }

    pub fn silent(&self) -> bool {
        self.0.values().flatten().all(|l| l.now <= MIN_DB)
    }

    /// Click to clear the clip light.
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme, id: u64, size: Vec2) {
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let Some(levels) = self.0.get_mut(&id) else { return };
        if r.clicked() {
            levels.iter_mut().for_each(|l| l.clipped = false);
        }
        let vertical = size.y > size.x;
        let across = if vertical { rect.width() } else { rect.height() };
        let bar = (across - 1.0) / 2.0;
        let p = ui.painter();
        let place = |c: usize, from: f32, to: f32| {
            let a = c as f32 * (bar + 1.0);
            if vertical {
                Rect::from_min_max(
                    pos2(rect.left() + a, rect.bottom() - to * rect.height()),
                    pos2(rect.left() + a + bar, rect.bottom() - from * rect.height()),
                )
            } else {
                Rect::from_min_max(
                    pos2(rect.left() + from * rect.width(), rect.top() + a),
                    pos2(rect.left() + to * rect.width(), rect.top() + a + bar),
                )
            }
        };
        for (c, level) in levels.iter().enumerate() {
            p.rect_filled(place(c, 0.0, 1.0), 1, *theme.background);
            let at = db_to_pos(level.now);
            let (mid, high) = (db_to_pos(-12.0), db_to_pos(-3.0));
            for (from, to, color) in [(0.0, mid, theme.meter_low), (mid, high, theme.meter_mid), (high, 1.0, theme.meter_high)] {
                if at > from {
                    p.rect_filled(place(c, from, at.min(to)), 0, *color);
                }
            }
            if level.hold > MIN_DB {
                let h = db_to_pos(level.hold);
                p.rect_filled(place(c, (h - 0.01).max(0.0), h), 0, *theme.text);
            }
            if level.clipped {
                p.rect_filled(place(c, 0.97, 1.0), 0, *theme.meter_high);
            }
        }
        let hold = levels[0].hold.max(levels[1].hold);
        r.on_hover_text(db_text(hold));
    }
}

/// `m:ss.mmm`
pub fn clock(t: f64) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    format!("{}:{:02}.{:03}", ms / 60000, ms / 1000 % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fader_positions_round_trip() {
        for db in [-60.0, -30.0, -6.0, 0.0, 6.0] {
            assert!((pos_to_db(db_to_pos(db)) - db).abs() < 0.01);
        }
        assert_eq!(clock(61.0005), "1:01.001");
    }
}
