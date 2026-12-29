//! Small drawn controls shared by the panels. They take every colour from the
//! theme.

use super::theme::{Theme, digits, icons, strong};
use crate::engine::StripState;
use crate::i18n::{tr, trf};
use crate::model::{MIN_DB, gain_to_db};
use eframe::egui::*;
use std::collections::HashMap;
use std::time::Instant;

/// Symbols from the icon font of Windows.
pub mod icon {
    pub const FINISH: &str = "\u{E945}";
    pub const START: &str = "\u{E892}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const CUT: &str = "\u{E8C6}";
    pub const ERASE: &str = "\u{E75C}";
    pub const MUTE: &str = "\u{E74F}";
    pub const SPEAKER: &str = "\u{E767}";
    pub const PLUG: &str = "\u{EA86}";
    pub const PALETTE: &str = "\u{E790}";
    pub const PICTURE: &str = "\u{E8B9}";
    pub const GLOBE: &str = "\u{E774}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const MICROPHONE: &str = "\u{E720}";
    pub const MUSIC: &str = "\u{E8D6}";
    pub const PEOPLE: &str = "\u{E716}";
    pub const CHAT: &str = "\u{E8F2}";
    pub const LIVE: &str = "\u{E93E}";
    pub const INFO: &str = "\u{E946}";
    pub const HOME: &str = "\u{E80F}";
    pub const NEXT: &str = "\u{E76C}";
    pub const ADD: &str = "\u{E710}";
    pub const CHECK: &str = "\u{E73E}";
    pub const LAYERS: &str = "\u{E81E}";
    pub const CLOSE: &str = "\u{E711}";
    pub const DOWN: &str = "\u{E70D}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const LEFT_PANEL: &str = "\u{E90C}";
    pub const RIGHT_PANEL: &str = "\u{E90D}";
    pub const BOTTOM_PANEL: &str = "\u{E90E}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const VIDEO: &str = "\u{E714}";
    pub const POWER: &str = "\u{E7E8}";
    pub const HEADPHONES: &str = "\u{E7F6}";
    pub const LOOP: &str = "\u{E8EE}";
    pub const FLAG: &str = "\u{E7C1}";
    pub const ZOOM_IN: &str = "\u{E8A3}";
    pub const ZOOM_OUT: &str = "\u{E71F}";
    pub const FIT: &str = "\u{E9A6}";
    pub const LINK: &str = "\u{E71B}";
    pub const SUN: &str = "\u{E706}";
    pub const MOON: &str = "\u{E708}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const MAXIMIZE: &str = "\u{E922}";
    pub const RESTORE: &str = "\u{E923}";
    pub const CLOSE_WINDOW: &str = "\u{E8BB}";
}

/// Transport and tool symbols that the icon font lacks or draws too lightly.
#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    Stop,
    Play,
    Record,
    Metronome,
    Pointer,
    Magnet,
    CountIn,
    Punch,
    PreRoll,
    Return,
    SnapPlayhead,
    /// Beside each other on a card, drawn with the same line: open or folded, and away with it.
    Fold(bool),
    Cross,
    Font(&'static str),
    /// The same as a solid shape, if there is one.
    Solid(&'static str),
}

pub fn draw_glyph(p: &Painter, c: Pos2, glyph: Glyph, size: f32, ink: Color32) {
    let k = size / 14.0;
    let at = |x: f32, y: f32| c + vec2(x, y) * k;
    let line = Stroke::new(1.3 * k, ink);
    match glyph {
        Glyph::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(9.0 * k)), 1, ink);
        }
        Glyph::Play => {
            p.add(Shape::convex_polygon(vec![at(-3.8, -5.4), at(5.6, 0.0), at(-3.8, 5.4)], ink, Stroke::NONE));
        }
        Glyph::Record => {
            p.circle_filled(c, 5.0 * k, ink);
        }
        Glyph::Metronome => {
            p.add(Shape::closed_line(vec![at(-2.2, -6.0), at(2.2, -6.0), at(5.0, 6.0), at(-5.0, 6.0)], line));
            p.line_segment([at(0.0, 3.0), at(5.4, -4.6)], line);
            p.line_segment([at(-4.2, 3.0), at(4.2, 3.0)], line);
        }
        Glyph::Pointer => {
            let shaft = vec![at(-0.6, 1.6), at(1.2, 0.8), at(3.2, 5.2), at(1.4, 6.0)];
            p.add(Shape::convex_polygon(shaft, ink, Stroke::NONE));
            p.add(Shape::convex_polygon(vec![at(-3.6, -6.4), at(4.6, 1.4), at(-3.6, 4.6)], ink, Stroke::NONE));
        }
        Glyph::Magnet => {
            let thick = Stroke::new(2.6 * k, ink);
            let arc = (0..=12).map(|i| {
                let a = std::f32::consts::PI * i as f32 / 12.0;
                at(-a.cos() * 3.8, 1.0 + a.sin() * 3.8)
            });
            let points = std::iter::once(at(-3.8, -1.6)).chain(arc).chain([at(3.8, -1.6)]);
            p.add(Shape::line(points.collect(), thick));
            for x in [-3.8, 3.8] {
                p.line_segment([at(x, -5.2), at(x, -3.0)], thick);
            }
        }
        Glyph::Fold(folded) => {
            let points = [(-4.4, -2.2), (0.0, 2.2), (4.4, -2.2)].map(|(x, y)| if folded { at(y, x) } else { at(x, y) });
            p.add(Shape::line(points.to_vec(), Stroke::new(1.7 * k, ink)));
        }
        Glyph::Cross => {
            for y in [-3.9, 3.9] {
                p.line_segment([at(-3.9, y), at(3.9, -y)], Stroke::new(1.7 * k, ink));
            }
        }
        Glyph::CountIn => {
            for (x, h) in [(-4.5, 5.0), (-1.5, 3.0), (1.5, 3.0), (4.5, 3.0)] {
                p.line_segment([at(x, -h), at(x, h)], Stroke::new(1.6 * k, ink));
            }
        }
        Glyph::Punch => {
            for side in [-1.0, 1.0] {
                p.add(Shape::line(vec![at(side * 4.0, -5.0), at(side * 6.2, -5.0), at(side * 6.2, 5.0), at(side * 4.0, 5.0)], line));
            }
            p.circle_filled(c, 2.9 * k, ink);
        }
        Glyph::PreRoll => {
            p.line_segment([at(-6.0, 0.0), at(0.5, 0.0)], line);
            p.add(Shape::line(vec![at(-2.2, -2.8), at(0.6, 0.0), at(-2.2, 2.8)], line));
            p.circle_filled(at(4.2, 0.0), 2.6 * k, ink);
        }
        Glyph::Return => {
            // An arrow that turns around and runs back to a line.
            p.line_segment([at(-6.0, -5.2), at(-6.0, 5.2)], line);
            let turn = (0..=8).map(|i| {
                let a = std::f32::consts::PI * i as f32 / 8.0;
                at(2.2 + a.sin() * 3.4, -0.2 - a.cos() * 3.4)
            });
            p.add(Shape::line(std::iter::once(at(-1.0, -3.6)).chain(turn).chain([at(-3.2, 3.2)]).collect(), line));
            p.add(Shape::line(vec![at(-0.8, 0.6), at(-3.6, 3.2), at(-0.8, 5.8)], line));
        }
        Glyph::SnapPlayhead => {
            // The playhead on the middle one of three lines.
            p.add(Shape::convex_polygon(vec![at(-3.6, -6.2), at(3.6, -6.2), at(0.0, -1.8)], ink, Stroke::NONE));
            p.line_segment([at(0.0, -3.0), at(0.0, 6.2)], line);
            for x in [-5.4, 5.4] {
                p.line_segment([at(x, 0.4), at(x, 6.2)], line);
            }
        }
        Glyph::Solid(s) if super::hardware::solid(p, c, s, size, ink) => {}
        Glyph::Font(s) | Glyph::Solid(s) => {
            p.text(c, Align2::CENTER_CENTER, s, icons(size), ink);
        }
    }
}

pub fn focus_ring(p: &Painter, r: &Response, theme: &Theme) {
    if r.has_focus() {
        p.rect_stroke(r.rect, theme.corner(), super::theme::hair(*theme.accent), StrokeKind::Inside);
    }
}

/// A flat button that lights up. The tooltip doubles as its accessible name.
pub fn tool_button(ui: &mut Ui, theme: &Theme, glyph: Glyph, on: Option<Color32>, size: Vec2, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on.is_some(), tip));
    let p = ui.painter();
    match on {
        Some(c) => drop(p.rect_filled(rect, theme.corner(), c)),
        None if r.is_pointer_button_down_on() => drop(p.rect_filled(rect, theme.corner(), *theme.control)),
        None if r.hovered() => drop(p.rect_filled(rect, theme.corner(), *theme.control_hover)),
        None => {}
    }
    let ink = match (on, glyph) {
        (Some(c), _) => theme.on(c),
        (None, Glyph::Record) => *theme.record,
        // Solid shapes overlap, which would show if they were transparent.
        _ if !ui.is_enabled() && theme.hardware => mix(*theme.toolbar, *theme.text_dim, 0.4),
        _ if !ui.is_enabled() => theme.text_dim.gamma_multiply(0.45),
        _ => *theme.text,
    };
    let glyph = match glyph {
        Glyph::Font(s) if theme.hardware => Glyph::Solid(s),
        other => other,
    };
    draw_glyph(p, rect.center(), glyph, size.y.min(size.x) * 0.58, ink);
    focus_ring(p, &r, theme);
    r.on_hover_text(tip)
}

/// Turns something on and off: only the outline of the symbol, lit while it is on.
pub fn power(ui: &mut Ui, theme: &Theme, on: bool, size: Vec2, tip: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, tip));
    power_mark(ui.painter(), theme, rect.center(), 11.5, on, r.hovered());
    focus_ring(ui.painter(), &r, theme);
    r.on_hover_text(tip)
}

pub fn power_mark(p: &Painter, theme: &Theme, c: Pos2, size: f32, on: bool, hot: bool) {
    let ink = if on { theme.on_panel(theme.accent) } else { *theme.text_dim };
    let ink = if hot { mix(ink, *theme.text, 0.5) } else { ink };
    draw_glyph(p, c, if theme.hardware { Glyph::Solid(icon::POWER) } else { Glyph::Font(icon::POWER) }, size, ink);
}

/// A lettered on/off button such as M, S or R: letter, state, colour and tooltip.
pub type Toggle<'a> = (&'static str, &'a mut bool, Color32, &'a str);

/// Width of so many of them together.
pub fn toggles_width(count: usize) -> f32 {
    count as f32 * 21.0 - 3.0
}

/// Lettered buttons that belong together. Real devices have them side by side in one frame.
pub fn toggles<const N: usize>(ui: &mut Ui, theme: &Theme, list: [Toggle; N]) {
    let joined = theme.hardware;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = if joined { 0.0 } else { 3.0 };
        let back = ui.painter().add(Shape::Noop);
        let round = CornerRadius::same(if joined { 3 } else { 2 });
        let width = if joined { toggles_width(N) / N as f32 } else { 18.0 };
        let (mut all, mut fills) = (Rect::NOTHING, vec![]);
        for (i, (letter, on, color, tip)) in list.into_iter().enumerate() {
            let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click());
            if r.clicked() {
                *on = !*on;
            }
            r.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, tip));
            let (fill, ink) = match (*on, r.hovered()) {
                (true, _) => (color, theme.on(color)),
                (false, true) => (*theme.control_hover, *theme.text),
                (false, false) if joined => (mix(*theme.panel, *theme.toolbar, 0.8), mix(*theme.text_dim, *theme.text, 0.5)),
                (false, false) => (*theme.control, *theme.text_dim),
            };
            let mut corner = round;
            if joined && i > 0 {
                (corner.nw, corner.sw) = (0, 0);
            }
            if joined && i + 1 < N {
                (corner.ne, corner.se) = (0, 0);
            }
            fills.push(Shape::rect_filled(rect, corner, fill));
            if joined && i > 0 {
                fills.push(Shape::vline(rect.left(), rect.y_range(), super::theme::hair(*theme.outline)));
            }
            all = all.union(rect);
            let p = ui.painter();
            if joined && letter == "R" {
                p.circle_filled(rect.center(), 3.6, if *on { Color32::WHITE } else { ink });
            } else if letter.is_ascii() {
                p.text(rect.center(), Align2::CENTER_CENTER, letter, if joined { FontId::proportional(10.5) } else { strong(10.0) }, ink);
            } else {
                draw_glyph(p, rect.center(), if joined { Glyph::Solid(letter) } else { Glyph::Font(letter) }, 10.0, ink);
            }
            focus_ring(p, &r, theme);
            r.on_hover_text(tip);
        }
        if joined {
            fills.push(Shape::rect_stroke(all, round, super::theme::hair(*theme.outline), StrokeKind::Outside));
        }
        ui.painter().set(back, Shape::Vec(fills));
    });
}

/// Text whose digits all take the same width, so that a running clock stands still.
pub fn steady_text(p: &Painter, center: Pos2, text: &str, font: FontId, ink: Color32) {
    let digit = ('0'..='9').map(|c| p.layout_no_wrap(c.into(), font.clone(), ink).size().x).fold(0.0, f32::max);
    let parts: Vec<_> = text
        .chars()
        .map(|c| {
            let g = p.layout_no_wrap(c.into(), font.clone(), ink);
            let width = if c.is_ascii_digit() { digit } else { g.size().x };
            (g, width)
        })
        .collect();
    let mut x = center.x - parts.iter().map(|(_, w)| w).sum::<f32>() / 2.0;
    for (g, width) in parts {
        let size = g.size();
        p.galley(pos2(x + (width - size.x) / 2.0, center.y - size.y / 2.0), g, ink);
        x += width;
    }
}

/// A field for searching, with a cross that empties it once something is typed.
pub fn search_field(ui: &mut Ui, theme: &Theme, text: &mut String, hint: &str, width: f32) -> Response {
    const CROSS: f32 = 18.0;
    let margin = Margin { left: 8, right: CROSS as i8 + 2, top: 3, bottom: 3 };
    let r = ui.add(TextEdit::singleline(text).hint_text(hint).desired_width(width).margin(margin));
    if text.is_empty() {
        return r;
    }
    let rect = Rect::from_center_size(r.rect.right_center() - vec2(CROSS / 2.0 + 1.0, 0.0), Vec2::splat(CROSS - 2.0));
    let x = ui.interact(rect, r.id.with("clear"), Sense::click());
    x.widget_info(|| WidgetInfo::labeled(Role::Button, true, tr("Clear search")));
    let p = ui.painter();
    if x.hovered() {
        p.rect_filled(rect, 3, *theme.control_hover);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, icon::CLOSE, super::theme::icons(8.0), if x.hovered() { *theme.text } else { *theme.text_dim });
    focus_ring(p, &x, theme);
    if x.on_hover_cursor(CursorIcon::Default).on_hover_text(tr("Clear search")).clicked() {
        text.clear();
        // Ready for the next words.
        r.request_focus();
    }
    r
}

/// A scroll bar. Only its handle shows until the pointer is over it. `offset`, `shown` and `total` share any unit. True if it was moved.
pub fn scroll_bar(ui: &mut Ui, theme: &Theme, rect: Rect, offset: &mut f64, shown: f64, total: f64, name: &str) -> bool {
    let p = ui.painter().with_clip_rect(rect);
    let wide = rect.width() > rect.height();
    let room = total - shown;
    if room <= 0.0 {
        return false;
    }
    let along = |v: Vec2| if wide { v.x } else { v.y };
    let length = along(rect.size()) - 4.0;
    let handle = (length * (shown / total) as f32).clamp(24.0_f32.min(length), length);
    let travel = (length - handle).max(1.0);
    let r = ui.interact(rect, ui.scope_id().with(("scroll bar", name)), Sense::click_and_drag());
    let before = *offset;
    let start = |offset: f64| 2.0 + travel * (offset / room).clamp(0.0, 1.0) as f32;
    if let Some(at) = r.interact_pointer_pos()
        && (r.drag_started() || r.clicked())
    {
        // Pressed beside the handle: bring it there.
        let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
        let at = along(origin - rect.min);
        if !(start(*offset)..=start(*offset) + handle).contains(&at) {
            *offset = ((at - 2.0 - handle / 2.0) / travel) as f64 * room;
        }
    }
    if r.dragged() {
        *offset += (along(r.drag_delta()) / travel) as f64 * room;
    }
    *offset = offset.clamp(0.0, room);
    r.widget_info(|| WidgetInfo::slider(true, *offset, name));
    if r.hovered() || r.dragged() {
        p.rect_filled(rect, 0, *theme.toolbar);
    }
    let from = start(*offset);
    let size = if wide { vec2(handle, rect.height() - 5.0) } else { vec2(rect.width() - 5.0, handle) };
    let min = rect.min + if wide { vec2(from, 2.5) } else { vec2(2.5, from) };
    let ink = theme.text_dim.gamma_multiply(if r.dragged() { 0.85 } else if r.hovered() { 0.65 } else { 0.45 });
    p.rect_filled(Rect::from_min_size(min, size), 3.5, ink);
    *offset != before
}

/// Room between the text of a menu item and the edge of its highlight.
pub const MENU_PAD: f32 = 8.0;

/// The look of menus, for every menu in the app and the menus inside them.
pub fn menu_style(style: &mut Style) {
    containers::menu::menu_style(style);
    style.spacing.button_padding.x = MENU_PAD;
}

/// A menu that opens with a click.
pub fn menu(r: &Response) -> Popup<'_> {
    Popup::menu(r).style(menu_style)
}

/// A menu that opens with the right button.
pub fn context(r: &Response) -> Popup<'_> {
    Popup::context_menu(r).style(menu_style)
}

/// A box to tick in a menu, in line with the text of the other items.
pub fn check_item(ui: &mut Ui, on: &mut bool, text: impl Into<WidgetText>) -> Response {
    ui.horizontal(|ui| {
        ui.add_space(MENU_PAD);
        ui.checkbox(on, text.into())
    })
    .inner
}

/// Where a name is being changed. The same track shows its name in several places.
#[derive(Clone, Copy, PartialEq)]
pub enum Place {
    Header,
    Strip,
    Group,
}

/// A name that is being changed; `id` is a track or a group.
pub struct Rename {
    pub place: Place,
    pub id: u64,
    pub text: String,
}

impl Rename {
    pub fn new(place: Place, id: u64, name: &str) -> Self {
        Self { place, id, text: name.into() }
    }

    pub fn is(&self, place: Place, id: u64) -> bool {
        self.place == place && self.id == id
    }
}

/// The field for a new name. Gives something once it is left: the name, or
/// nothing when it was cancelled or empty.
pub fn name_field(ui: &mut Ui, salt: Id, text: &mut String, rect: Rect, clip: Rect, size: f32) -> Option<Option<String>> {
    let mut field = super::timeline::child(ui, ("rename", salt), rect, clip);
    let edit = TextEdit::singleline(text).id(salt).font(strong(size)).frame(Frame::NONE).margin(Margin::ZERO).desired_width(rect.width());
    let mut out = edit.show(&mut field);
    let started = salt.with("started");
    if !ui.data(|d| d.get_temp(started).unwrap_or(false)) {
        ui.data_mut(|d| d.insert_temp(started, true));
        out.response.request_focus();
        out.response.scroll_to_me(None);
        let all = text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(text.chars().count()));
        out.state.cursor.set_char_range(Some(all));
        out.state.store(ui.ctx(), out.response.id);
        return None;
    }
    if out.response.has_focus() {
        return None;
    }
    ui.data_mut(|d| d.remove::<bool>(started));
    let name = text.trim();
    let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
    Some((!cancelled && !name.is_empty()).then(|| name.to_string()))
}

/// A name on the timeline. It is plain text until a double-click makes it a field.
#[allow(clippy::too_many_arguments)]
pub fn name_label(ui: &mut Ui, theme: &Theme, name: &mut String, rename: &mut Option<Rename>, place: Place, id: u64, width: f32, size: f32) -> Response {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click());
    if let Some(now) = rename.as_mut().filter(|n| n.is(place, id)) {
        ui.painter().rect_filled(rect.expand2(vec2(3.0, 1.0)), 2, *theme.lcd);
        let clip = rect.intersect(ui.clip_rect());
        if let Some(new) = name_field(ui, r.id.with("name"), &mut now.text, rect, clip, size) {
            *rename = None;
            if let Some(new) = new {
                *name = new;
            }
        }
        return r;
    }
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name.as_str()));
    let text = WidgetText::from(RichText::new(name.as_str()).font(strong(size)));
    let text = text.into_galley(ui, Some(TextWrapMode::Truncate), width, FontId::default());
    ui.painter().galley(pos2(rect.left(), rect.center().y - text.size().y / 2.0), text, *theme.text);
    if r.double_clicked() {
        *rename = Some(Rename::new(place, id, name));
    }
    r.on_hover_text(crate::i18n::tr("Double-click to rename"))
}

/// A compact box that opens a menu.
pub fn dropdown<R>(ui: &mut Ui, theme: &Theme, text: &str, width: f32, tip: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    dropdown_on(ui, theme, *theme.control, text, width, tip, add)
}

pub fn dropdown_on<R>(ui: &mut Ui, theme: &Theme, fill: Color32, text: &str, width: f32, tip: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{tip}: {text}")));
    let p = ui.painter();
    p.rect_filled(rect, 2, if r.hovered() { mix(fill, *theme.control_hover, 0.6) } else { fill });
    let clip = rect.shrink2(vec2(5.0, 0.0)).with_max_x(rect.right() - 13.0);
    level(&p.with_clip_rect(clip.intersect(ui.clip_rect())), clip.left_center(), text, FontId::proportional(10.0), *theme.text);
    p.text(rect.right_center() - vec2(7.0, 0.0), Align2::CENTER_CENTER, icon::DOWN, icons(7.0), *theme.text_dim);
    focus_ring(p, &r, theme);
    let shown = menu(&r).show(|ui| {
        ui.set_min_width(width.max(120.0));
        ScrollArea::vertical().max_height(360.0).show(ui, add).inner
    });
    r.on_hover_text(tip);
    shown.map(|s| s.inner)
}

/// Writes a line whose capitals are exactly in the middle of `at.y`, level with the
/// icons beside them. Fonts leave uneven room above and below their letters.
pub fn level(p: &Painter, at: Pos2, text: impl Into<String>, font: FontId, ink: Color32) -> Rect {
    level_job(p, at, text::LayoutJob::simple_singleline(text.into(), font, ink))
}

/// The same, ending at `at.x`.
pub fn level_right(p: &Painter, at: Pos2, text: impl Into<String>, font: FontId, ink: Color32) -> Rect {
    let job = text::LayoutJob::simple_singleline(text.into(), font, ink);
    let width = p.layout_job(job.clone()).size().x;
    level_job(p, at - vec2(width, 0.0), job)
}

/// The same, with `at` in its middle.
pub fn level_center(p: &Painter, at: Pos2, text: impl Into<String>, font: FontId, ink: Color32) -> Rect {
    let job = text::LayoutJob::simple_singleline(text.into(), font, ink);
    let width = p.layout_job(job.clone()).size().x;
    level_job(p, at - vec2(width / 2.0, 0.0), job)
}

/// A label with a number, level with the knob or slider beside it.
pub fn number(ui: &mut Ui, text: &str, size: f32, ink: Color32) {
    level_label(ui, text, text::LayoutJob::simple_singleline(text.into(), digits(size), ink));
}

/// A word on a line with buttons, level with them.
pub fn word(ui: &mut Ui, text: &str, font: FontId, ink: Color32) {
    level_label(ui, text, text::LayoutJob::simple_singleline(text.into(), font, ink));
}

fn level_label(ui: &mut Ui, name: &str, job: text::LayoutJob) {
    let size = ui.painter().layout_job(job.clone()).size();
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    level_job(ui.painter(), rect.left_center(), job);
}

pub fn level_job(p: &Painter, at: Pos2, job: text::LayoutJob) -> Rect {
    let font = job.sections.first().map_or(FontId::default(), |s| s.format.font_id.clone());
    let middle = p.layout_no_wrap("H".into(), font, Color32::WHITE).mesh_bounds.center().y;
    let galley = p.layout_job(job);
    let px = p.pixels_per_point();
    let rect = Rect::from_min_size(pos2(at.x, ((at.y - middle) * px).round() / px), galley.size());
    p.galley(rect.min, galley, Color32::WHITE);
    rect
}

/// The handle of a level slider: a small round button that lights up under the pointer.
fn handle(p: &Painter, theme: &Theme, at: Pos2, hot: bool) {
    if hot {
        p.circle_filled(at, 8.0, theme.accent.gamma_multiply(0.3));
    }
    p.circle_filled(at + vec2(0.0, 0.8), 5.4, Color32::from_black_alpha(80));
    p.circle_filled(at, 4.8, if hot { theme.handle() } else { mix(theme.handle(), *theme.control, 0.18) });
}

/// The rail of a level slider, coloured up to the handle.
fn rail(p: &Painter, theme: &Theme, y: f32, x: Rangef, at: f32, hot: bool) {
    let bar = |a: f32, b: f32| Rect::from_x_y_ranges(a..=b, y - 1.5..=y + 1.5);
    p.rect_filled(bar(x.min, x.max), 1.5, *theme.lcd);
    p.rect_filled(bar(x.min, at), 1.5, theme.accent.gamma_multiply(if hot { 1.0 } else { 0.8 }));
    handle(p, theme, pos2(at, y), hot);
}

/// A slider in the look of the track volumes. `value_text` are the decimals and the unit
/// of the number beside it, where there is one.
pub fn slider<N: emath::Numeric>(ui: &mut Ui, theme: &Theme, value: &mut N, range: std::ops::RangeInclusive<N>, step: f64, value_text: Option<(usize, &str)>) -> Response {
    let Some((decimals, unit)) = value_text else {
        // egui handles the mouse, the keys and screen readers; only the look is ours.
        let r = ui.scope(|ui| {
            let v = ui.visuals_mut();
            v.handle_shape = style::HandleShape::Circle;
            v.slider_trailing_fill = false;
            for state in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
                state.bg_fill = Color32::TRANSPARENT;
                state.fg_stroke = Stroke::NONE;
            }
            ui.add(Slider::new(value, range.clone()).step_by(step).show_value(false))
        }).inner;
        // The same room at the ends as egui leaves for its handle.
        let x = r.rect.x_range().shrink(r.rect.height() / 2.5);
        let (from, to) = (range.start().to_f64(), range.end().to_f64());
        let t = ((value.to_f64() - from) / (to - from)).clamp(0.0, 1.0) as f32;
        rail(ui.painter(), theme, r.rect.center().y, x, x.min + t * x.span(), r.hovered() || r.dragged() || r.has_focus());
        return r;
    };
    ui.horizontal(|ui| {
        let r = slider(ui, theme, value, range.clone(), step, None);
        r | ui.add(DragValue::new(value).range(range).fixed_decimals(decimals).suffix(unit))
    }).inner
}

/// A dim, spaced caption above a group of controls.
pub fn caption(ui: &mut Ui, theme: &Theme, text: &str) {
    let mut job = text::LayoutJob::default();
    job.append(&text.to_uppercase(), 0.0, TextFormat { font_id: strong(9.0), color: *theme.text_dim, extra_letter_spacing: 0.6, ..Default::default() });
    level_label(ui, text, job);
}

/// Fills with a vertical blend, which gives flat areas some depth.
pub fn gradient(p: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    for (pos, c) in [(rect.left_top(), top), (rect.right_top(), top), (rect.left_bottom(), bottom), (rect.right_bottom(), bottom)] {
        m.colored_vertex(pos, c);
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 2, 3);
    p.add(Shape::mesh(m));
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// Black or white, whichever reads better on a colour.
pub fn ink_on(c: Color32) -> Color32 {
    let [r, g, b, _] = c.to_array();
    if r as u32 * 3 + g as u32 * 6 + b as u32 > 1250 { Color32::from_gray(18) } else { Color32::from_gray(250) }
}

/// Drag handling shared by knobs and faders. Moves relative to where the drag
/// began, so touching a control never makes it jump. `travel` runs 0 to 1.
fn drag(ui: &Ui, r: &Response, travel: f32, delta: f32) -> Option<f32> {
    if !r.dragged() {
        return None;
    }
    let key = r.id.with("travel");
    let from = if r.drag_started() { travel } else { ui.data(|m| m.get_temp(key)).unwrap_or(travel) };
    let fine = if ui.input(|i| i.modifiers.shift) { 0.15 } else { 1.0 };
    let to = (from + delta * fine).clamp(-0.05, 1.05);
    ui.data_mut(|m| m.insert_temp(key, to));
    Some(to.clamp(0.0, 1.0))
}

fn arrow_steps(ui: &Ui, r: &Response) -> f32 {
    if !r.has_focus() {
        return 0.0;
    }
    ui.input(|i| {
        let n = |k| i.num_presses(k) as f32;
        n(Key::ArrowUp) + n(Key::ArrowRight) - n(Key::ArrowDown) - n(Key::ArrowLeft)
    })
}

pub struct Knob<'a> {
    pub range: (f32, f32),
    pub default: f32,
    pub log: bool,
    /// The arc grows from the middle, for values around zero.
    pub centred: bool,
    pub size: f32,
    pub name: &'a str,
}

impl Knob<'_> {
    fn travel(&self, v: f32) -> f32 {
        let (a, b) = self.range;
        if self.log { (v / a).ln() / (b / a).ln() } else { (v - a) / (b - a) }
    }
    fn value(&self, t: f32) -> f32 {
        let (a, b) = self.range;
        if self.log { a * (b / a).powf(t) } else { a + (b - a) * t }
    }

    /// Drag up and down, scroll, or use the arrow keys. Double-click resets.
    pub fn show(&self, ui: &mut Ui, theme: &Theme, value: &mut f32, format: impl Fn(f32) -> String) -> Response {
        let (rect, r) = ui.allocate_exact_size(Vec2::splat(self.size), Sense::click_and_drag());
        let t = self.travel(*value).clamp(0.0, 1.0);
        let d = r.drag_delta();
        if let Some(t) = drag(ui, &r, t, (d.x - d.y) / 160.0) {
            *value = self.value(t);
            if self.centred && (t - 0.5).abs() < 0.012 {
                *value = self.value(0.5);
            }
        }
        let steps = arrow_steps(ui, &r);
        if steps != 0.0 {
            *value = self.value((t + steps * 0.01).clamp(0.0, 1.0));
        }
        if r.double_clicked() {
            *value = self.default;
        }
        r.widget_info(|| WidgetInfo::slider(true, *value as f64, self.name));
        let t = self.travel(*value).clamp(0.0, 1.0);
        let c = rect.center();
        let p = ui.painter();
        let hot = r.hovered() || r.dragged();
        let from = if self.centred { 0.5 } else { 0.0 };
        if let Some(art) = theme.art {
            super::hardware::knob(p, theme, art, rect, t, from, hot);
        } else {
            let radius = self.size / 2.0 - 1.5;
            let width = (self.size / 13.0).clamp(1.6, 3.2);
            let point = |t: f32, radius: f32| {
                let a = (0.75 + t * 1.5) * std::f32::consts::PI;
                c + vec2(a.cos(), a.sin()) * radius
            };
            let arc = |from: f32, to: f32, stroke: Stroke| {
                let n = ((to - from).abs() * 40.0).ceil().max(1.0) as usize;
                let points = (0..=n).map(|i| point(from + (to - from) * i as f32 / n as f32, radius)).collect();
                p.add(Shape::line(points, stroke));
            };
            arc(0.0, 1.0, Stroke::new(width, *theme.lcd));
            if (t - from).abs() > 0.002 {
                arc(from, t, Stroke::new(width, *theme.accent));
            }
            let body = radius - width - 0.5;
            p.circle_filled(c + vec2(0.0, 0.8), body, Color32::from_black_alpha(70));
            p.circle_filled(c, body, mix(*theme.control_hover, *theme.text, if hot { 0.18 } else { 0.06 }));
            p.circle_filled(c, body - 1.0, if hot { *theme.control_hover } else { *theme.control });
            p.line_segment([point(t, body * 0.35), point(t, body - 0.5)], Stroke::new(width * 0.8, *theme.text));
        }
        if r.has_focus() {
            p.circle_stroke(c, self.size / 2.0, Stroke::new(1.0, *theme.accent));
        }
        let text = format!("{}: {}", self.name, format(*value));
        if r.dragged() {
            Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), r.id.with("value"), rect).show(|ui| ui.label(&text));
            return r;
        }
        r.on_hover_text(text)
    }
}

pub fn pan_text(v: f32) -> String {
    match (v * 100.0).round() as i32 {
        0 => "C".into(),
        v if v < 0 => format!("L{}", -v),
        v => format!("R{v}"),
    }
}

pub fn pan(ui: &mut Ui, theme: &Theme, value: &mut f32, size: f32, name: &str) {
    Knob { range: (-1.0, 1.0), default: 0.0, log: false, centred: true, size, name }.show(ui, theme, value, pan_text);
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

/// Level without the unit, for tight places.
pub fn db_short(db: f32) -> String {
    if db <= MIN_DB { "-∞".into() } else { format!("{db:.1}") }
}

/// Room above and below the fader travel, shared with the meter and its scale.
const FADER_END: f32 = 12.0;

/// A volume slider. Double-click returns to 0 dB, and arrow keys move by 1 dB.
pub fn fader(ui: &mut Ui, theme: &Theme, db: &mut f32, size: Vec2, name: &str) -> Response {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let vertical = size.y > size.x;
    let end = if vertical { FADER_END } else { 4.0 };
    let length = size.x.max(size.y) - end * 2.0;
    let delta = if vertical { -r.drag_delta().y } else { r.drag_delta().x };
    if let Some(t) = drag(ui, &r, db_to_pos(*db), delta / length) {
        *db = pos_to_db(t);
        if db.abs() < 0.25 && !ui.input(|i| i.modifiers.shift) {
            *db = 0.0;
        }
    }
    if r.double_clicked() {
        *db = 0.0;
    }
    let steps = arrow_steps(ui, &r);
    if steps != 0.0 {
        *db = (*db + steps).clamp(MIN_DB, MAX_DB);
    }
    r.widget_info(|| WidgetInfo::slider(true, *db as f64, name));
    let p = ui.painter();
    let pos = db_to_pos(*db);
    let hot = r.hovered() || r.dragged();
    let c = rect.center();
    if vertical {
        let y = |t: f32| rect.bottom() - end - t * length;
        p.rect_filled(Rect::from_center_size(c, vec2(3.0, length + 4.0)), 1.5, *theme.lcd);
        let zero = y(db_to_pos(0.0));
        p.hline(c.x - 8.0..=c.x + 8.0, zero, super::theme::hair(theme.text_dim.gamma_multiply(0.6)));
        let k = Rect::from_center_size(pos2(c.x, y(pos)), vec2(17.0, 25.0));
        let face = mix(*theme.text, *theme.control, if hot { 0.12 } else { 0.28 });
        p.rect_filled(k.translate(vec2(0.0, 1.5)).expand(0.5), 3, Color32::from_black_alpha(90));
        p.rect_filled(k, 2, mix(face, Color32::BLACK, 0.35));
        gradient(p, k.shrink2(vec2(1.0, 1.0)).with_max_y(k.center().y), face, mix(face, Color32::BLACK, 0.22));
        gradient(p, k.shrink2(vec2(1.0, 1.0)).with_min_y(k.center().y), mix(face, Color32::BLACK, 0.12), mix(face, Color32::BLACK, 0.3));
        p.hline(k.x_range().shrink(1.0), k.center().y, Stroke::new(super::theme::px(2.0), *theme.lcd));
    } else {
        let x = |t: f32| rect.left() + end + t * length;
        rail(p, theme, c.y, Rangef::new(x(0.0), x(1.0)), x(pos), hot);
    }
    focus_ring(p, &r, theme);
    let text = format!("{name}: {}", db_text(*db));
    if r.dragged() {
        Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), r.id.with("value"), rect).show(|ui| ui.label(&text));
        return r;
    }
    r.on_hover_text(text)
}

/// Decibel marks that line up with a vertical fader and meter.
pub fn db_scale(ui: &mut Ui, theme: &Theme, size: Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let length = rect.height() - FADER_END * 2.0;
    let mut last = f32::MIN;
    for db in [6i32, 0, -6, -12, -18, -24, -36, -48, -60] {
        let y = rect.bottom() - FADER_END - db_to_pos(db as f32) * length;
        if y - last < 10.0 {
            continue;
        }
        last = y;
        let ink = if db == 0 { *theme.text } else { *theme.text_dim };
        level_right(ui.painter(), pos2(rect.right() - 1.0, y), format!("{}", db.abs()), digits(8.5), ink);
    }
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

    pub fn hold(&self, id: u64) -> f32 {
        self.0.get(&id).map_or(MIN_DB, |l| l[0].hold.max(l[1].hold))
    }

    /// Click to clear the clip light. `inset` lines a tall meter up with a fader.
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme, id: u64, size: Vec2, inset: bool) {
        let (rect, r) = ui.allocate_exact_size(size, Sense::click());
        let rect = if inset { rect.shrink2(vec2(0.0, FADER_END)) } else { rect };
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
            p.rect_filled(place(c, 0.0, 1.0), 0, *theme.lcd);
            let at = db_to_pos(level.now);
            let (mid, high) = (db_to_pos(-12.0), db_to_pos(-3.0));
            for (from, to, color) in [(0.0, mid, theme.meter_low), (mid, high, theme.meter_mid), (high, 1.0, theme.meter_high)] {
                // The unlit part of the scale stays faintly visible.
                p.rect_filled(place(c, from, to), 0, color.gamma_multiply(0.10));
                if at > from {
                    p.rect_filled(place(c, from, at.min(to)), 0, *color);
                }
            }
            if level.hold > MIN_DB {
                let h = db_to_pos(level.hold);
                let thick = 1.2 / if vertical { rect.height() } else { rect.width() };
                p.rect_filled(place(c, (h - thick).max(0.0), h), 0, *theme.text);
            }
            if level.clipped {
                p.rect_filled(place(c, 0.975, 1.0), 0, *theme.meter_high);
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

/// Reads `m:ss.mmm` or plain seconds.
pub fn parse_clock(text: &str) -> Option<f64> {
    let mut total = 0.0;
    for part in text.trim().split(':') {
        total = total * 60.0 + part.replace(',', ".").parse::<f64>().ok()?;
    }
    Some(total)
}

/// Tabs side by side over the whole width.
pub fn tabs(ui: &mut Ui, theme: &Theme, names: &[&str], chosen: &mut usize) {
    let height = if theme.compact { 19.0 } else { 22.0 };
    let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(area, theme.corner(), theme.lcd.gamma_multiply(if theme.dark { 0.7 } else { 0.12 }));
    let width = area.width() / names.len() as f32;
    for (i, name) in names.iter().enumerate() {
        let rect = Rect::from_min_size(area.min + vec2(i as f32 * width, 0.0), vec2(width, height)).shrink(2.0);
        let r = ui.interact(rect, ui.scope_id().with(("tab", i)), Sense::click());
        let on = *chosen == i;
        r.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, *name));
        let p = ui.painter();
        if on || r.hovered() {
            p.rect_filled(rect, theme.corner(), if on { *theme.control } else { theme.control.gamma_multiply(0.45) });
        }
        p.text(rect.center(), Align2::CENTER_CENTER, name, strong(10.5), if on { *theme.text } else { *theme.text_dim });
        focus_ring(p, &r, theme);
        if r.clicked() {
            *chosen = i;
        }
    }
}

/// A small square of colour to choose from.
pub fn swatch(ui: &mut Ui, color: Color32, on: bool, tip: String) -> bool {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::click());
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &tip));
    let p = ui.painter();
    p.rect_filled(rect.shrink(if r.hovered() { 0.5 } else { 1.5 }), 2, color);
    if on {
        p.circle_filled(rect.center(), 2.5, ink_on(color));
    }
    r.on_hover_text(tip).clicked()
}

/// A thin line between groups of buttons.
pub fn divider(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(11.0, 18.0), Sense::hover());
    if theme.hardware {
        // The groups have edges of their own.
        return;
    }
    ui.painter().vline(rect.center().x, rect.y_range(), super::theme::hair(theme.text_dim.gamma_multiply(0.3)));
}

/// A window with its title in a dark frame. It moves by dragging any empty part.
pub fn tool_window(ctx: &Context, theme: &Theme, window: Window<'_>, id: Id, title: &str, open: &mut bool, add: impl FnOnce(&mut Ui)) {
    let head = |ui: &mut Ui| word(ui, title, strong(11.5), *theme.text);
    super::hardware::device(ctx, theme, window, id, super::hardware::plate(theme), "", open, head, add);
}

pub fn close_button(ui: &mut Ui, theme: &Theme, rect: Rect) -> bool {
    let r = ui.interact(rect, ui.scope_id().with("close window"), Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, crate::i18n::tr("Close")));
    if r.hovered() {
        ui.painter().rect_filled(rect.shrink(1.0), theme.corner(), *theme.control_hover);
    }
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon::CLOSE, icons(9.0), *theme.text);
    focus_ring(ui.painter(), &r, theme);
    r.clicked()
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
        assert_eq!(parse_clock("1:01.5"), Some(61.5));
        assert_eq!(parse_clock("x"), None);
    }
}
