//! Windows for the effects that come with TapeRoom.

use super::App;
use super::theme::{Theme, digits};
use super::widgets::*;
use crate::fx::{self, Builtin, Kind, Param};
use crate::i18n::{tr, trf};
use crate::model::{Kind as TrackKind, PluginSlot, Project};
use crate::presets::Presets;
use eframe::egui::*;
use std::ops::RangeInclusive;

impl App {
    pub fn effect_windows(&mut self, ctx: &Context) {
        let theme = self.theme.clone();
        let rate = self.session.rate() as f32;
        let (mut wish, mut find) = (None, None);
        for (i, uid) in self.open_fx.clone().into_iter().enumerate() {
            let on_track = self.session.project.tracks.iter().find(|t| t.plugins.iter().any(|s| s.uid == uid));
            let place = on_track.map_or(tr("Master").to_string(), |t| t.name.clone());
            let live = self.session.builtins.get(&uid).cloned();
            let keys = key_choices(&self.session.project, uid);
            let slot = self.session.project.slots_mut().find(|s| s.uid == uid);
            let Some((slot, kind)) = slot.and_then(|s| Kind::from_id(&s.cid).map(|k| (s, k))) else {
                self.open_fx.retain(|u| *u != uid);
                continue;
            };
            let defaults = kind.defaults();
            for value in defaults.iter().skip(slot.params.len()) {
                slot.params.push(*value);
            }
            let mut open = true;
            let at = ctx.content_rect().center_top() + vec2(-240.0 + 24.0 * i as f32, 110.0 + 24.0 * i as f32);
            let window = Window::new("").resizable(false).default_pos(at);
            let now = self.presets.of(&slot.cid).find(|(_, p)| p.slots[0].params == slot.params).map(|(_, p)| p.name.clone());
            // Both parts of the window change the effect, one after the other.
            let shared = std::cell::RefCell::new(slot);
            let head = |ui: &mut Ui| {
                let slot = &mut **shared.borrow_mut();
                ui.spacing_mut().item_spacing.x = 7.0;
                if power(ui, &theme, !slot.bypass, vec2(16.0, 20.0), tr("Bypass")).clicked() {
                    slot.bypass = !slot.bypass;
                }
                dropdown_on(ui, &theme, if theme.dark { *theme.lcd } else { *theme.control }, now.as_deref().unwrap_or(tr("Presets")), 150.0, tr("Presets"), |ui| {
                    if ui.button(tr("Reset")).clicked() {
                        slot.params = defaults.clone();
                    }
                    ui.separator();
                    if let Some(w) = preset_menu(ui, &self.presets, slot) {
                        wish = Some((uid, w));
                    }
                });
            };
            super::hardware::device(ctx, &theme, window, Id::unique("effect").with(uid), if theme.hardware { *theme.control_hover } else { *theme.panel }, &place, &mut open, head, |ui| {
                let slot = &mut **shared.borrow_mut();
                ui.horizontal(|ui| {
                    word(ui, kind.name(), FontId::proportional(15.0), *theme.text);
                    ui.add_space(8.0);
                    if kind == Kind::Tune && ui.button(tr("Find the key of the song")).clicked() {
                        find = Some(uid);
                    }
                    if kind.has_key() {
                        key_picker(ui, &theme, slot, &keys, 150.0);
                    }
                });
                ui.add_space(4.0);
                editor(ui, &theme, kind, &mut slot.params, live.as_deref(), rate, false);
            });
            if !open {
                self.open_fx.retain(|u| *u != uid);
            }
        }
        if find.is_some() {
            self.session.find_key(None, find);
        }
        if let Some((uid, wish)) = wish {
            self.preset_wish(uid, wish);
        }
    }

    pub fn preset_wish(&mut self, uid: u64, wish: PresetWish) {
        match wish {
            PresetWish::Save => self.ask_name(super::Naming::Preset(uid)),
            PresetWish::Use(i) => {
                let slot = self.presets.effects[i].slots[0].clone();
                self.session.apply_settings(uid, &slot);
            }
            PresetWish::Remove(i) => {
                self.presets.effects.remove(i);
                self.presets.save();
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum PresetWish {
    Save,
    Use(usize),
    Remove(usize),
}

/// The saved settings for an effect.
pub fn preset_menu(ui: &mut Ui, presets: &Presets, slot: &PluginSlot) -> Option<PresetWish> {
    let mut wish = None;
    for (i, p) in presets.of(&slot.cid) {
        match saved_row(ui, &p.name) {
            Some(true) => wish = Some(PresetWish::Use(i)),
            Some(false) => wish = Some(PresetWish::Remove(i)),
            None => {}
        }
    }
    if presets.of(&slot.cid).next().is_some() {
        ui.separator();
    }
    if ui.button(tr("Save these settings...")).clicked() {
        wish = Some(PresetWish::Save);
    }
    wish
}

/// Something saved, in a menu: true to use it, false to remove it.
pub fn saved_row(ui: &mut Ui, name: &str) -> Option<bool> {
    ui.horizontal(|ui| {
        let cross = Button::new(RichText::new(icon::CLOSE).font(super::theme::icons(8.0))).frame_when_inactive(false);
        let gone = ui.add(cross).on_hover_text(trf("Remove {}", &[&name])).clicked();
        let used = ui.button(name).clicked();
        if used { Some(true) } else { gone.then_some(false) }
    }).inner
}

/// Tracks whose sound can steer an effect.
pub fn key_choices(project: &Project, uid: u64) -> Vec<(u64, String)> {
    let other = |t: &&crate::model::Track| t.kind == TrackKind::Audio && !t.plugins.iter().any(|s| s.uid == uid);
    project.tracks.iter().filter(other).map(|t| (t.id, t.name.clone())).collect()
}

pub fn key_picker(ui: &mut Ui, theme: &Theme, slot: &mut PluginSlot, choices: &[(u64, String)], width: f32) {
    let now = slot.key.and_then(|k| choices.iter().find(|c| c.0 == k));
    let text = now.map_or(tr("Sidechain: off").to_string(), |(_, name)| trf("Sidechain: {}", &[name]));
    dropdown(ui, theme, &text, width, tr("React to the sound of another track, for example to turn the music down under a voice"), |ui| {
        ui.selectable_value(&mut slot.key, None, tr("Off"));
        for (id, name) in choices {
            ui.selectable_value(&mut slot.key, Some(*id), name);
        }
    });
}


/// The controls of an effect: spread out in a window, or `narrow` for a side panel.
pub fn editor(ui: &mut Ui, theme: &Theme, kind: Kind, v: &mut [f32], live: Option<&Builtin>, rate: f32, narrow: bool) {
    match kind {
        Kind::Eq => equalizer(ui, theme, v, live, rate, narrow),
        Kind::Compressor | Kind::Gate | Kind::Limiter => dynamics(ui, theme, kind, v, live, narrow),
        Kind::Tune => {
            tuner(ui, theme, live);
            ui.add_space(8.0);
            all_knobs(ui, theme, kind, v, narrow);
        }
        _ => all_knobs(ui, theme, kind, v, narrow),
    }
}

fn all_knobs(ui: &mut Ui, theme: &Theme, kind: Kind, v: &mut [f32], narrow: bool) {
    let params = kind.params();
    if !narrow {
        return knobs(ui, theme, kind, v, 0..=params.len() - 1, false);
    }
    // As many in a row as fit.
    let room = ui.available_width();
    let mut from = 0;
    while from < params.len() {
        let mut used = knob_width(&params[from]);
        let mut to = from;
        while to + 1 < params.len() && used + 4.0 + knob_width(&params[to + 1]) <= room {
            to += 1;
            used += 4.0 + knob_width(&params[to]);
        }
        knobs(ui, theme, kind, v, from..=to, true);
        from = to + 1;
    }
}

fn knob_width(p: &Param) -> f32 {
    if p.steps.iter().any(|s| s.len() > 7) { 92.0 } else { 62.0 }
}

pub fn value_text(p: &Param, v: f32) -> String {
    match p.unit {
        _ if !p.steps.is_empty() => p.steps[(v.round() as usize).min(p.steps.len() - 1)].into(),
        "Hz" if v >= 1000.0 => format!("{:.2} kHz", v / 1000.0),
        "Hz" => format!("{v:.0} Hz"),
        "dB" => format!("{v:+.1} dB"),
        "ms" if v < 10.0 => format!("{v:.1} ms"),
        "ms" | "%" => format!("{v:.0} {}", p.unit),
        ":1" => format!("{v:.1}:1"),
        _ => format!("{v:.2}"),
    }
}

fn knob(ui: &mut Ui, theme: &Theme, p: &Param, value: &mut f32, name: &str, narrow: bool) {
    let width = knob_width(p);
    let size = if theme.hardware && !narrow { 46.0 } else { 36.0 };
    ui.allocate_ui_with_layout(vec2(width, 38.0 + size), Layout::top_down(Align::Center), |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(name).size(10.5).color(mix(*theme.text_dim, *theme.text, if narrow { 0.0 } else { 0.6 })));
        if p.steps.is_empty() {
            let k = Knob { range: (p.min, p.max), default: p.default, log: p.log, centred: p.min == -p.max, size, name };
            k.show(ui, theme, value, |v| value_text(p, v));
            ui.label(RichText::new(value_text(p, *value)).font(digits(10.0)));
        } else {
            ui.add_space(9.0);
            dropdown(ui, theme, &value_text(p, *value), width - 4.0, name, |ui| {
                for (i, step) in p.steps.iter().enumerate() {
                    ui.selectable_value(value, i as f32, *step);
                }
            });
        }
    });
}

fn knobs(ui: &mut Ui, theme: &Theme, kind: Kind, values: &mut [f32], range: RangeInclusive<usize>, narrow: bool) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for i in range {
            let p = &kind.params()[i];
            knob(ui, theme, p, &mut values[i], p.name, narrow);
        }
    });
}

/// Positions in the settings of each band's frequency, gain and width.
const BANDS: [(&str, usize, Option<usize>, Option<usize>); 5] =
    [("Low cut", 0, None, None), ("Low", 1, Some(2), None), ("Mid 1", 3, Some(4), Some(5)), ("Mid 2", 6, Some(7), Some(8)), ("High", 9, Some(10), None)];

/// Quietest level in the picture behind the curve.
const FLOOR: f32 = -84.0;

/// How loud each frequency is, for `count` places from 20 Hz to 20 kHz. Rises
/// at once and falls slowly, so that the eye can follow.
fn heard(ui: &Ui, live: Option<&Builtin>, rate: f32, count: usize) -> Option<Vec<f32>> {
    let scope = live?.scope.as_ref()?;
    let id = ui.scope_id().with("heard");
    let written = scope.count();
    let (mut shown, before): (Vec<f32>, usize) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    shown.resize(count, FLOOR);
    // Nothing new means that the sound has stopped.
    let levels = (written != before).then(|| scope.levels());
    let fall = 45.0 * ui.input(|i| i.stable_dt).min(0.1);
    let bin = |i: f32| 20.0 * 10f32.powf(i / count as f32 * 3.0) / rate * crate::spectrum::Scope::SIZE as f32;
    for (i, now) in shown.iter_mut().enumerate() {
        let level = levels.as_ref().map_or(FLOOR, |l| {
            let (a, b) = (bin(i as f32), bin(i as f32 + 1.0));
            let level = if b - a > 1.0 {
                l[(a as usize).min(l.len() - 1)..(b.ceil() as usize).min(l.len())].iter().copied().fold(FLOOR, f32::max)
            } else {
                // Low notes lie between the steps of the analysis.
                let k = (a as usize).min(l.len() - 2);
                l[k] + (l[k + 1] - l[k]) * (a - k as f32).clamp(0.0, 1.0)
            };
            // Music gets quieter towards the top. This much more there makes it look even.
            level + 3.0 * (bin(i as f32) / bin(count as f32 * 0.566)).log2()
        });
        *now = level.max(*now - fall).clamp(FLOOR, 6.0);
    }
    let any = shown.iter().any(|l| *l > FLOOR);
    if any {
        ui.ctx().request_repaint();
    }
    ui.data_mut(|d| d.insert_temp(id, (shown.clone(), written)));
    any.then_some(shown)
}

fn equalizer(ui: &mut Ui, theme: &Theme, v: &mut [f32], live: Option<&Builtin>, rate: f32, narrow: bool) {
    const RANGE: f32 = 20.0;
    let (rect, _) = ui.allocate_exact_size(if narrow { vec2(ui.available_width(), 104.0) } else { vec2(500.0, 190.0) }, Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 3, *theme.lcd);
    // Three decades, from 20 Hz to 20 kHz.
    let x = |f: f32| rect.left() + rect.width() * (f / 20.0).log10() / 3.0;
    let freq = |x: f32| 20.0 * 10f32.powf((x - rect.left()) / rect.width() * 3.0);
    let y = |db: f32| rect.center().y - db / RANGE * rect.height() / 2.0;
    let line = theme.lcd_text.gamma_multiply(0.13);
    let picked = ui.scope_id().with("picked band");
    let marks: &[f32] = if narrow { &[100.0, 1000.0, 10000.0] } else { &[50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] };
    for f in marks.iter().copied() {
        p.vline(x(f), rect.y_range(), super::theme::hair(line));
        let text = if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") };
        p.text(pos2(x(f) + 3.0, rect.bottom() - 2.0), Align2::LEFT_BOTTOM, text, digits(9.0), theme.lcd_text.gamma_multiply(0.6));
    }
    for db in [-12.0, 0.0, 12.0] {
        p.hline(rect.x_range(), y(db), super::theme::hair(if db == 0.0 { theme.lcd_text.gamma_multiply(0.3) } else { line }));
        p.text(pos2(rect.left() + 3.0, y(db) - 1.0), Align2::LEFT_BOTTOM, format!("{db:+}"), digits(9.0), theme.lcd_text.gamma_multiply(0.6));
    }
    let count = (rect.width() / if narrow { 2.0 } else { 3.0 }) as usize;
    if let Some(levels) = heard(ui, live, rate, count) {
        let step = rect.width() / (count - 1) as f32;
        let ink = theme.lcd_text.gamma_multiply(0.16);
        let mut fill = Mesh::default();
        let mut top = vec![];
        for (i, level) in levels.iter().enumerate() {
            let at = pos2(rect.left() + i as f32 * step, rect.bottom() - (level - FLOOR) / (6.0 - FLOOR) * rect.height());
            fill.colored_vertex(at, ink);
            fill.colored_vertex(pos2(at.x, rect.bottom()), ink);
            if i > 0 {
                let n = 2 * i as u32;
                fill.add_triangle(n - 2, n - 1, n);
                fill.add_triangle(n - 1, n, n + 1);
            }
            top.push(at);
        }
        p.add(Shape::mesh(fill));
        p.add(Shape::line(top, Stroke::new(1.0, theme.lcd_text.gamma_multiply(0.38))));
    }
    for (n, (name, f, gain, width)) in BANDS.into_iter().enumerate() {
        let at = pos2(x(v[f]).clamp(rect.left() + 6.0, rect.right() - 6.0), y(gain.map_or(0.0, |g| v[g])));
        let r = ui.interact(Rect::from_center_size(at, Vec2::splat(16.0)), ui.scope_id().with(("band", n)), Sense::click_and_drag());
        let params = Kind::Eq.params();
        if r.dragged() && let Some(to) = r.interact_pointer_pos() {
            v[f] = freq(to.x).clamp(params[f].min, params[f].max);
            if let Some(g) = gain {
                let db = (rect.center().y - to.y) / (rect.height() / 2.0) * RANGE;
                v[g] = db.clamp(params[g].min, params[g].max);
            }
        }
        if let (true, Some(q)) = (r.hovered(), width) {
            let turn = ui.input(|i| i.smooth_scroll_delta().y);
            v[q] = (v[q] * (turn * 0.005).exp()).clamp(params[q].min, params[q].max);
        }
        if r.clicked() || r.drag_started() {
            ui.data_mut(|d| d.insert_temp(picked, n));
        }
        if r.double_clicked() {
            for i in [Some(f), gain, width].into_iter().flatten() {
                v[i] = params[i].default;
            }
        }
        let hot = r.hovered() || r.dragged();
        p.circle(at, if hot { 6.5 } else { 5.0 }, theme.track(n).gamma_multiply(if hot { 1.0 } else { 0.8 }), Stroke::new(1.0, *theme.lcd_text));
        r.on_hover_text(name);
    }
    let points = (0..=250).map(|i| rect.left() + rect.width() * i as f32 / 250.0);
    let curve = fx::eq_curve(v, rate, points.clone().map(freq));
    let shape = points.zip(curve).map(|(x, db)| pos2(x, y(db.clamp(-RANGE - 2.0, RANGE + 2.0)))).collect();
    p.add(Shape::line(shape, theme.curve_stroke(1.8)));
    if narrow {
        return one_band(ui, theme, v, picked);
    }
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let all = BANDS.into_iter().chain([("Output", 11, None, None)]);
        for (n, (name, f, gain, width)) in all.enumerate() {
            ui.vertical(|ui| {
                ui.set_width(72.0);
                let (bar, _) = ui.allocate_exact_size(vec2(72.0, 2.0), Sense::hover());
                ui.painter().rect_filled(bar, 1, if n < 5 { theme.track(n) } else { *theme.text_dim });
                caption(ui, theme, name);
                for i in [Some(f), gain, width].into_iter().flatten() {
                    let p = &Kind::Eq.params()[i];
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let k = Knob { range: (p.min, p.max), default: p.default, log: p.log, centred: p.min == -p.max, size: 24.0, name };
                        k.show(ui, theme, &mut v[i], |v| value_text(p, v));
                        let text = value_text(p, v[i]);
                        number(ui, &if p.unit == "Q" { format!("Q {text}") } else { text }, 9.5, *theme.text);
                    });
                }
            });
        }
    });
}

/// Buttons for the bands and the knobs of the chosen one.
fn one_band(ui: &mut Ui, theme: &Theme, v: &mut [f32], picked: Id) {
    let mut now: usize = ui.data(|d| d.get_temp(picked)).unwrap_or(0);
    let names = ["LC", "Lo", "M1", "M2", "Hi", "Out"];
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let width = ((ui.available_width() - 10.0) / 6.0).floor();
        for (i, name) in names.into_iter().enumerate() {
            let full = if i < 5 { BANDS[i].0 } else { "Output" };
            let (rect, r) = ui.allocate_exact_size(vec2(width, 17.0), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, now == i, full));
            let color = if i < 5 { theme.track(i) } else { *theme.text_dim };
            let p = ui.painter();
            p.rect_filled(rect, 2, if now == i { *theme.control_hover } else if r.hovered() { *theme.control } else { theme.control.gamma_multiply(0.5) });
            p.rect_filled(rect.with_min_y(rect.bottom() - 2.0), 1, color);
            p.text(rect.center() - vec2(0.0, 0.5), Align2::CENTER_CENTER, name, FontId::proportional(10.0), *theme.text);
            focus_ring(p, &r, theme);
            if r.clicked() {
                now = i;
            }
            r.on_hover_text(full);
        }
    });
    ui.data_mut(|d| d.insert_temp(picked, now));
    let (f, gain, width) = if now < 5 { (Some(BANDS[now].1), BANDS[now].2, BANDS[now].3) } else { (None, Some(11), None) };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, name) in [(f, "Freq"), (gain, "Gain"), (width, "Q")] {
            if let Some(i) = i {
                knob(ui, theme, &Kind::Eq.params()[i], &mut v[i], name, true);
            }
        }
    });
}

/// The note that is sung, how far off it is, and where it is taken.
fn tuner(ui: &mut Ui, theme: &Theme, live: Option<&Builtin>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(330.0), 84.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 3, *theme.lcd);
    let ink = *theme.lcd_text;
    let sung = live.and_then(|l| l.pitch());
    // Half a semitone to each side of the note that is wanted.
    let scale = Rect::from_min_max(rect.min + vec2(96.0, 30.0), rect.max - vec2(16.0, 30.0));
    let x = |off: f32| scale.center().x + off.clamp(-1.0, 1.0) * scale.width() / 2.0;
    for i in -4..=4 {
        let tall = if i % 4 == 0 { 9.0 } else { 5.0 };
        let y = scale.center().y;
        p.vline(x(i as f32 / 4.0), y - tall..=y + tall, super::theme::hair(ink.gamma_multiply(if i == 0 { 0.8 } else { 0.35 })));
    }
    for (off, text) in [(-1.0, "-100"), (0.0, "0"), (1.0, "+100")] {
        p.text(pos2(x(off), rect.bottom() - 6.0), Align2::CENTER_BOTTOM, text, digits(9.0), ink.gamma_multiply(0.6));
    }
    let Some((note, shift)) = sung else {
        p.text(pos2(rect.left() + 46.0, rect.center().y), Align2::CENTER_CENTER, "--", digits(24.0), ink.gamma_multiply(0.35));
        return;
    };
    let target = (note + shift).round();
    p.text(pos2(rect.left() + 46.0, rect.center().y), Align2::CENTER_CENTER, crate::tuner::note_name(target as i32), digits(26.0), ink);
    let bar = |off: f32, color: Color32, width: f32| {
        p.vline(x(off), scale.center().y - 13.0..=scale.center().y + 13.0, Stroke::new(width, color));
    };
    bar(note - target, ink.gamma_multiply(0.55), 2.0);
    bar(note + shift - target, theme.on_display(theme.accent), 3.0);
    p.text(pos2(scale.right(), rect.top() + 6.0), Align2::RIGHT_TOP, format!("{:+.0} cent", shift * 100.0), digits(10.0), theme.on_display(theme.accent));
}

fn dynamics(ui: &mut Ui, theme: &Theme, kind: Kind, v: &mut [f32], live: Option<&Builtin>, narrow: bool) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(if narrow { vec2(ui.available_width() - 24.0, 96.0) } else { Vec2::splat(150.0) }, Sense::hover());
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, 3, *theme.lcd);
        let at = |input: f32, out: f32| pos2(rect.left() + (input + 60.0) / 60.0 * rect.width(), rect.bottom() - (out + 60.0) / 60.0 * rect.height());
        for db in [-45.0, -30.0, -15.0] {
            let line = super::theme::hair(theme.lcd_text.gamma_multiply(0.13));
            p.vline(at(db, 0.0).x, rect.y_range(), line);
            p.hline(rect.x_range(), at(0.0, db).y, line);
        }
        p.line_segment([at(-60.0, -60.0), at(0.0, 0.0)], Stroke::new(1.0, theme.lcd_text.gamma_multiply(0.25)));
        let out = |input: f32| match kind {
            Kind::Compressor => input + fx::compress(input, v[0], v[1], v[4]) + v[5],
            Kind::Gate => input + if input < v[0] { v[1] } else { 0.0 },
            _ => (input + v[0]).min(v[1]),
        };
        let curve = (0..=150).map(|i| -60.0 + i as f32 * 0.4).map(|i| at(i, out(i))).collect();
        p.add(Shape::line(curve, theme.curve_stroke(1.8)));

        // Gain reduction hangs down from the top.
        let (bar, r) = ui.allocate_exact_size(vec2(14.0, rect.height()), Sense::hover());
        let cut = live.map_or(0.0, |l| -l.reduction());
        let p = ui.painter();
        p.rect_filled(bar, 2, *theme.lcd);
        p.rect_filled(bar.with_max_y(bar.top() + bar.height() * (cut / 24.0).clamp(0.0, 1.0)), 2, *theme.meter_mid);
        r.on_hover_text(format!("{}: {cut:.1} dB", tr("Gain reduction")));
        if narrow {
            return;
        }
        ui.vertical(|ui| {
            let count = kind.params().len();
            let half = count.div_ceil(2).max(3).min(count);
            knobs(ui, theme, kind, v, 0..=half - 1, false);
            if half < count {
                knobs(ui, theme, kind, v, half..=count - 1, false);
            }
        });
    });
    if narrow {
        ui.add_space(6.0);
        all_knobs(ui, theme, kind, v, true);
    }
}
