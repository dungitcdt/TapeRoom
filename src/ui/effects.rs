//! Windows for the effects that come with TapeRoom.

use super::App;
use super::theme::{Theme, digits};
use super::widgets::*;
use crate::fx::{self, Builtin, Kind, Param};
use crate::i18n::tr;
use eframe::egui::*;
use std::ops::RangeInclusive;

impl App {
    pub fn effect_windows(&mut self, ctx: &Context) {
        let theme = self.theme.clone();
        let rate = self.session.rate() as f32;
        for (i, uid) in self.open_fx.clone().into_iter().enumerate() {
            let on_track = self.session.project.tracks.iter().find(|t| t.plugins.iter().any(|s| s.uid == uid));
            let place = on_track.map_or(tr("Master").to_string(), |t| t.name.clone());
            let live = self.session.builtins.get(&uid).cloned();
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
            let title = format!("{} - {place}", kind.name());
            let at = ctx.content_rect().center_top() + vec2(-240.0 + 24.0 * i as f32, 110.0 + 24.0 * i as f32);
            let window = Window::new("").resizable(false).default_pos(at);
            tool_window(ctx, &theme, window, Id::unique("effect").with(uid), &title, &mut open, |ui| {
                    ui.horizontal(|ui| {
                        let on = (!slot.bypass).then_some(*theme.accent);
                        if tool_button(ui, &theme, Glyph::Font(icon::POWER), on, vec2(22.0, 20.0), tr("Bypass")).clicked() {
                            slot.bypass = !slot.bypass;
                        }
                        if ui.button(tr("Reset")).clicked() {
                            slot.params = defaults.clone();
                        }
                    });
                    ui.add_space(4.0);
                    match kind {
                        Kind::Eq => equalizer(ui, &theme, &mut slot.params, rate),
                        Kind::Compressor | Kind::Gate | Kind::Limiter => dynamics(ui, &theme, kind, &mut slot.params, live.as_deref()),
                        _ => knobs(ui, &theme, kind, &mut slot.params, 0..=kind.params().len() - 1),
                    }
            });
            if !open {
                self.open_fx.retain(|u| *u != uid);
            }
        }
    }
}

fn value_text(p: &Param, v: f32) -> String {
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

fn knob(ui: &mut Ui, theme: &Theme, p: &Param, value: &mut f32, name: &str) {
    ui.allocate_ui_with_layout(vec2(62.0, 74.0), Layout::top_down(Align::Center), |ui| {
        ui.set_width(62.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(RichText::new(name).size(10.5).color(*theme.text_dim));
        if p.steps.is_empty() {
            let k = Knob { range: (p.min, p.max), default: p.default, log: p.log, centred: p.min == -p.max, size: 36.0, name };
            k.show(ui, theme, value, |v| value_text(p, v));
            ui.label(RichText::new(value_text(p, *value)).font(digits(10.0)));
        } else {
            ui.add_space(9.0);
            dropdown(ui, theme, &value_text(p, *value), 58.0, name, |ui| {
                for (i, step) in p.steps.iter().enumerate() {
                    ui.selectable_value(value, i as f32, *step);
                }
            });
        }
    });
}

fn knobs(ui: &mut Ui, theme: &Theme, kind: Kind, values: &mut [f32], range: RangeInclusive<usize>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for i in range {
            let p = &kind.params()[i];
            knob(ui, theme, p, &mut values[i], p.name);
        }
    });
}

/// Positions in the settings of each band's frequency, gain and width.
const BANDS: [(&str, usize, Option<usize>, Option<usize>); 5] =
    [("Low cut", 0, None, None), ("Low", 1, Some(2), None), ("Mid 1", 3, Some(4), Some(5)), ("Mid 2", 6, Some(7), Some(8)), ("High", 9, Some(10), None)];

fn equalizer(ui: &mut Ui, theme: &Theme, v: &mut [f32], rate: f32) {
    const RANGE: f32 = 20.0;
    let (rect, _) = ui.allocate_exact_size(vec2(500.0, 190.0), Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 3, *theme.lcd);
    // Three decades, from 20 Hz to 20 kHz.
    let x = |f: f32| rect.left() + rect.width() * (f / 20.0).log10() / 3.0;
    let freq = |x: f32| 20.0 * 10f32.powf((x - rect.left()) / rect.width() * 3.0);
    let y = |db: f32| rect.center().y - db / RANGE * rect.height() / 2.0;
    let line = theme.lcd_text.gamma_multiply(0.13);
    for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0] {
        p.vline(x(f), rect.y_range(), super::theme::hair(line));
        let text = if f >= 1000.0 { format!("{}k", f / 1000.0) } else { format!("{f}") };
        p.text(pos2(x(f) + 3.0, rect.bottom() - 2.0), Align2::LEFT_BOTTOM, text, digits(9.0), theme.lcd_text.gamma_multiply(0.6));
    }
    for db in [-12.0, 0.0, 12.0] {
        p.hline(rect.x_range(), y(db), super::theme::hair(if db == 0.0 { theme.lcd_text.gamma_multiply(0.3) } else { line }));
        p.text(pos2(rect.left() + 3.0, y(db) - 1.0), Align2::LEFT_BOTTOM, format!("{db:+}"), digits(9.0), theme.lcd_text.gamma_multiply(0.6));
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
    p.add(Shape::line(shape, Stroke::new(1.8, *theme.accent)));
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
                        ui.label(RichText::new(if p.unit == "Q" { format!("Q {text}") } else { text }).font(digits(9.5)));
                    });
                }
            });
        }
    });
}

fn dynamics(ui: &mut Ui, theme: &Theme, kind: Kind, v: &mut [f32], live: Option<&Builtin>) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(150.0), Sense::hover());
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
        p.add(Shape::line(curve, Stroke::new(1.8, *theme.accent)));

        // Gain reduction hangs down from the top.
        let (bar, r) = ui.allocate_exact_size(vec2(14.0, 150.0), Sense::hover());
        let cut = live.map_or(0.0, |l| -l.reduction());
        let p = ui.painter();
        p.rect_filled(bar, 2, *theme.lcd);
        p.rect_filled(bar.with_max_y(bar.top() + bar.height() * (cut / 24.0).clamp(0.0, 1.0)), 2, *theme.meter_mid);
        r.on_hover_text(format!("{}: {cut:.1} dB", tr("Gain reduction")));
        ui.vertical(|ui| {
            let count = kind.params().len();
            let half = count.div_ceil(2).max(3).min(count);
            knobs(ui, theme, kind, v, 0..=half - 1);
            if half < count {
                knobs(ui, theme, kind, v, half..=count - 1);
            }
        });
    });
}
