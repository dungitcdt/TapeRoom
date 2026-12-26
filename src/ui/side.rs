//! The panels beside the timeline: the inspector and the effect browser.

use super::App;
use super::mixer::{self, Pick};
use super::theme::{Theme, digits, strong};
use super::widgets::*;
use crate::fx;
use crate::i18n::{tr, trf};
use crate::model::Kind;
use crate::session::Chain;
use eframe::egui::*;

impl App {
    pub fn inspector(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            match self.view.track.filter(|id| self.session.project.track_mut(*id).is_some()) {
                Some(id) => {
                    ui.push_id(id, |ui| self.inspect_track(ui, &theme, id));
                }
                None => {
                    heading(ui, &theme, tr("Track"));
                    ui.label(RichText::new(tr("Select a track to see its settings.")).color(*theme.text_dim));
                }
            }
            if let Some(id) = self.view.clip() {
                ui.add_space(6.0);
                self.inspect_clip(ui, &theme, id);
            }
        });
    }

    fn inspect_track(&mut self, ui: &mut Ui, theme: &Theme, id: u64) {
        let Some(kind) = self.session.project.track_mut(id).map(|t| t.kind) else { return };
        let open = self.fold(ui, theme, "track", if kind == Kind::Audio { tr("Track") } else { tr("Bus") }, 0);
        let Some(t) = self.session.project.track_mut(id) else { return };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
            ui.painter().rect_filled(dot, 2, theme.track(t.color));
            ui.add(TextEdit::singleline(&mut t.name).font(strong(12.5)).desired_width(f32::INFINITY)).on_hover_text(tr("Track name"));
        });
        if open {
            self.track_controls(ui, theme, id);
        }
        ui.add_space(4.0);
        let zone = ui.clip_rect();
        self.rack(ui, theme, Chain::Track(id), true, zone);
        self.drop_effect(ui, theme, id, zone);
        if kind == Kind::Audio {
            self.sends(ui, theme, id, true);
        }
    }

    fn track_controls(&mut self, ui: &mut Ui, theme: &Theme, id: u64) {
        let mut auto_gain = false;
        let inputs = self.input_choices();
        let Some(t) = self.session.project.track_mut(id) else { return };
        let kind = t.kind;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let count = theme.tracks.len();
            for i in 0..count {
                if swatch(ui, theme.track(i), t.color % count == i, trf("Colour {}", &[&(i + 1)])) {
                    t.color = i;
                }
            }
        });
        let name = t.name.clone();
        let mut link = false;
        if kind == Kind::Audio {
            row(ui, theme, tr("Input"), |ui| link = mixer::input_picker(ui, theme, &mut t.input, &inputs, ui.available_width()));
            row(ui, theme, tr("Output"), |ui| self.output_picker(ui, theme, id, ui.available_width()));
        }
        if link && self.session.config.linked_app.is_empty() {
            self.open_link();
        }
        let Some(t) = self.session.project.track_mut(id) else { return };
        if kind == Kind::Audio {
            row(ui, theme, tr("Gain"), |ui| {
                let gain = Knob { range: (-12.0, 36.0), default: 0.0, log: false, centred: false, size: 22.0, name: tr("Track gain") };
                gain.show(ui, theme, &mut t.gain_db, db_text);
                ui.add(DragValue::new(&mut t.gain_db).range(-12.0..=36.0).speed(0.1).fixed_decimals(1).suffix(" dB"))
                    .on_hover_text(tr("Raises a quiet microphone in front of the effects"));
                let tip = tr("Sets the gain so that the loudest recording on this track peaks at -6 dB");
                auto_gain = ui.add_enabled(!t.clips.is_empty(), Button::new(tr("Auto"))).on_hover_text(tip).clicked();
            });
        }
        row(ui, theme, tr("Volume"), |ui| {
            fader(ui, theme, &mut t.volume_db, vec2(ui.available_width() - 44.0, 17.0), &trf("{} volume", &[&name]));
            ui.label(RichText::new(db_short(t.volume_db)).font(digits(10.5)));
        });
        row(ui, theme, tr("Pan"), |ui| {
            pan(ui, theme, &mut t.pan, 22.0, &trf("{} pan", &[&name]));
            ui.label(RichText::new(pan_text(t.pan)).font(digits(10.5)));
            ui.add_space(8.0);
            letter_toggle(ui, theme, "M", &mut t.mute, *theme.mute, tr("Mute"));
            letter_toggle(ui, theme, "S", &mut t.solo, *theme.solo, tr("Solo"));
            if kind == Kind::Audio {
                letter_toggle(ui, theme, "R", &mut t.armed, *theme.record, tr("Arm for recording"));
                letter_toggle(ui, theme, icon::HEADPHONES, &mut t.monitor, *theme.play, tr("Hear the input live"));
            }
        });
        if auto_gain {
            self.auto_gain(id);
        }
    }

    /// A title that folds away what is below it. Returns whether that is shown.
    pub fn fold(&mut self, ui: &mut Ui, theme: &Theme, key: &str, title: &str, count: usize) -> bool {
        let folded = &mut self.session.config.folded;
        let mut open = !folded.iter().any(|f| f == key);
        let big = matches!(key, "track" | "clip");
        let text = if big { title.to_string() } else { title.to_uppercase() };
        let text = if !open && count > 0 { format!("{text} ({count})") } else { text };
        let (font, ink) = if big { (strong(12.0), *theme.text) } else { (strong(9.5), *theme.text_dim) };
        let galley = ui.painter().layout_no_wrap(text, font, ink);
        let width = if big { ui.available_width() } else { galley.size().x + 18.0 };
        let (rect, r) = ui.allocate_exact_size(vec2(width, 17.0), Sense::click());
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, open, title));
        if r.clicked() {
            if open { folded.push(key.into()) } else { folded.retain(|f| f != key) }
            open = !open;
        }
        let ink = if r.hovered() { *theme.text } else { *theme.text_dim };
        let p = ui.painter();
        p.text(rect.left_center() + vec2(5.0, 0.0), Align2::CENTER_CENTER, if open { icon::DOWN } else { icon::NEXT }, super::theme::icons(7.5), ink);
        p.galley(pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0), galley, ink);
        if big {
            p.hline(rect.x_range(), rect.bottom() + 1.0, super::theme::hair(theme.text_dim.gamma_multiply(0.3)));
        }
        focus_ring(p, &r, theme);
        r.on_hover_text(if open { tr("Fold") } else { tr("Unfold") });
        open
    }

    fn inspect_clip(&mut self, ui: &mut Ui, theme: &Theme, id: u64) {
        let count = self.view.clips.len();
        if !self.fold(ui, theme, "clip", tr("Clip"), 0) {
            return;
        }
        let Some(c) = self.session.project.clip_mut(id) else { return };
        ui.add(TextEdit::singleline(&mut c.name).desired_width(f32::INFINITY)).on_hover_text(tr("Clip name"));
        row(ui, theme, tr("Start"), |ui| {
            ui.add(DragValue::new(&mut c.start).range(0.0..=86400.0).speed(0.01).custom_formatter(|v, _| clock(v)).custom_parser(parse_clock));
        });
        row(ui, theme, tr("Length"), |ui| {
            ui.label(RichText::new(clock(c.len)).font(digits(11.0)));
        });
        row(ui, theme, tr("Gain"), |ui| {
            let gain = Knob { range: (-24.0, 24.0), default: 0.0, log: false, centred: true, size: 22.0, name: tr("Clip gain") };
            gain.show(ui, theme, &mut c.gain_db, db_text);
            ui.add(DragValue::new(&mut c.gain_db).range(-40.0..=24.0).speed(0.1).fixed_decimals(1).suffix(" dB"));
        });
        let (len, fade_in, fade_out) = (c.len, c.fade_in, c.fade_out);
        let seconds = |v: &mut f64, max: f64, ui: &mut Ui| {
            ui.add(DragValue::new(v).range(0.0..=max.max(0.0)).speed(0.005).fixed_decimals(3).suffix(" s"));
        };
        row(ui, theme, tr("Fade in"), |ui| seconds(&mut c.fade_in, len - fade_out, ui));
        row(ui, theme, tr("Fade out"), |ui| seconds(&mut c.fade_out, len - fade_in, ui));
        ui.checkbox(&mut c.muted, tr("Muted"));
        if count > 1 {
            ui.label(RichText::new(trf("{} clips selected", &[&count])).color(*theme.text_dim));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Normalize")).on_hover_text(tr("Set the loudest point to 0 dB")).clicked() {
                self.normalize_clips();
            }
            if ui.button(tr("Crossfade overlaps")).clicked() {
                self.crossfade();
            }
        });
    }

    /// Effects to drag onto a track, or double-click for the selected one.
    pub fn browser(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        heading(ui, &theme, tr("Effects"));
        ui.horizontal(|ui| {
            let width = ui.available_width() - 30.0;
            search_field(ui, &theme, &mut self.find_effect, tr("Search"), width);
            if self.session.scanning {
                ui.spinner().on_hover_text(tr("Scanning..."));
            } else if tool_button(ui, &theme, Glyph::Font(icon::REFRESH), None, vec2(22.0, 20.0), tr("Scan again")).clicked() {
                self.session.scan_plugins();
            }
        });
        let words: Vec<String> = self.find_effect.to_lowercase().split_whitespace().map(String::from).collect();
        let hit = |text: String| words.iter().all(|w| text.to_lowercase().contains(w));
        let mut chosen = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add_space(4.0);
            caption(ui, &theme, "TapeRoom");
            for kind in fx::ALL.into_iter().filter(|k| hit(k.name().into())) {
                if effect_row(ui, &theme, kind.name(), "", || Pick::Builtin(kind)) {
                    chosen = Some(Pick::Builtin(kind));
                }
            }
            // The catalog is sorted by maker.
            let mut maker = None;
            for p in &self.session.catalog {
                if !hit(format!("{} {} {}", p.name, p.vendor, p.category)) {
                    continue;
                }
                if maker != Some(&p.vendor) {
                    maker = Some(&p.vendor);
                    ui.add_space(6.0);
                    caption(ui, &theme, &p.vendor);
                }
                if effect_row(ui, &theme, &p.name, &p.category.replace('|', ", "), || Pick::Vst(p.clone())) {
                    chosen = Some(Pick::Vst(p.clone()));
                }
            }
            if self.session.catalog.is_empty() && !self.session.scanning {
                ui.add_space(8.0);
                ui.label(RichText::new(tr("No VST3 plugins listed yet.")).color(*theme.text_dim));
                if ui.button(tr("Scan for plugins")).clicked() {
                    self.session.scan_plugins();
                }
            }
        });
        if let Some(pick) = chosen {
            let chain = self.view.track.map_or(Chain::Master, Chain::Track);
            self.add_effect(chain, &pick, None);
        }
    }
}

fn effect_row(ui: &mut Ui, theme: &Theme, name: &str, kind: &str, pick: impl Fn() -> Pick) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 19.0), Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if r.hovered() || r.dragged() || r.has_focus() {
        p.rect_filled(rect, 2, *theme.control);
    }
    let end = p.text(rect.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(11.5), *theme.text).right();
    p.text(pos2(end + 8.0, rect.center().y), Align2::LEFT_CENTER, kind, FontId::proportional(10.0), *theme.text_dim);
    if r.drag_started() {
        r.dnd_set_drag_payload(pick());
    }
    if r.dragged() {
        drag_tag(&r, theme, name);
    }
    let open = r.double_clicked() || r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    r.on_hover_text(tr("Drag onto a track, or double-click to add to the selected one"));
    open
}

/// The name of what is being dragged, next to the pointer.
pub fn drag_tag(r: &Response, theme: &Theme, name: &str) {
    let Some(at) = r.ctx.input(|i| i.pointer.hover_pos()) else { return };
    r.ctx.set_cursor_icon(CursorIcon::Grabbing);
    let p = r.ctx.layer_painter(LayerId::new(Order::Tooltip, r.id));
    let g = p.layout_no_wrap(name.into(), FontId::proportional(11.5), *theme.text);
    let tag = Rect::from_min_size(at + vec2(12.0, 6.0), g.size() + vec2(12.0, 6.0));
    p.rect_filled(tag, 3, *theme.control_hover);
    p.galley(tag.min + vec2(6.0, 3.0), g, Color32::WHITE);
}

fn heading(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(RichText::new(text).font(strong(12.0)).color(*theme.text));
    let line = ui.available_rect_before_wrap();
    ui.painter().hline(line.x_range(), line.top() - 1.0, super::theme::hair(theme.text_dim.gamma_multiply(0.3)));
    ui.add_space(2.0);
}

/// A label with its control in a second column.
fn row(ui: &mut Ui, theme: &Theme, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(20.0);
        let (rect, _) = ui.allocate_exact_size(vec2(58.0, 18.0), Sense::hover());
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.text(rect.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(11.0), *theme.text_dim);
        add(ui);
    });
}
