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
        let mut tab = self.session.config.effects_tab as usize;
        tabs(ui, &theme, &[tr("Track"), tr("Effects")], &mut tab);
        self.session.config.effects_tab = tab == 1;
        ui.add_space(4.0);
        if tab == 1 {
            return self.effects_tab(ui, &theme);
        }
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

    /// The built-in effects of a track, each with its controls in place.
    fn effects_tab(&mut self, ui: &mut Ui, theme: &Theme) {
        let track = self.view.track;
        if self.master_effects.is_some_and(|t| t != track) {
            self.master_effects = None;
        }
        let chain = match track {
            Some(id) if self.master_effects.is_none() => Chain::Track(id),
            _ => Chain::Master,
        };
        let tracks: Vec<(u64, String)> = self.session.project.tracks.iter().map(|t| (t.id, t.name.clone())).collect();
        let name = match chain {
            Chain::Track(id) => tracks.iter().find(|t| t.0 == id).map_or(String::new(), |t| t.1.clone()),
            Chain::Master => tr("Master").into(),
        };
        let mut add = None;
        ui.horizontal(|ui| {
            dropdown(ui, theme, &name, ui.available_width() - 30.0, tr("Show the effects of"), |ui| {
                for (id, name) in &tracks {
                    if ui.selectable_label(chain == Chain::Track(*id), name).clicked() {
                        self.view.track = Some(*id);
                        self.master_effects = None;
                    }
                }
                ui.separator();
                if ui.selectable_label(chain == Chain::Master, tr("Master")).clicked() {
                    self.master_effects = Some(self.view.track);
                }
            });
            let r = tool_button(ui, theme, Glyph::Font(icon::ADD), None, vec2(22.0, 18.0), tr("Add effect"));
            menu(&r).show(|ui| {
                for kind in fx::ALL {
                    if ui.button(kind.name()).clicked() {
                        add = Some(kind);
                        ui.close();
                    }
                }
            });
        });
        ui.add_space(2.0);
        let zone = ui.available_rect_before_wrap().intersect(ui.clip_rect());
        ScrollArea::vertical().id_salt("effects tab").auto_shrink([false, false]).show(ui, |ui| {
            // Beside the scroll bar.
            ui.set_width(ui.available_width() - 6.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.push_id(chain_key(chain), |ui| self.effect_cards(ui, theme, chain, zone, &mut add));
        });
        self.drop_effect_on(ui, theme, chain, zone);
        if let Some(kind) = add {
            self.session.add_builtin(chain, kind);
        }
    }

    fn effect_cards(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain, zone: Rect, add: &mut Option<fx::Kind>) {
        let rate = self.session.rate() as f32;
        let moving = mixer::moving(ui.ctx());
        let count = self.session.chain_mut(chain).map_or(0, |c| c.len());
        let (mut rows, mut remove, mut others, mut wish) = (vec![], None, 0, None);
        let mut find = None;
        for i in 0..count {
            let Some(slot) = self.session.chain_mut(chain).map(|c| c[i].clone()) else { return };
            let Some(kind) = fx::Kind::from_id(&slot.cid) else {
                others += 1;
                continue;
            };
            let live = self.session.builtins.get(&slot.uid).cloned();
            let keys = super::effects::key_choices(&self.session.project, slot.uid);
            let Some(slot) = self.session.chain_mut(chain).map(|c| &mut c[i]) else { return };
            for value in kind.defaults().into_iter().skip(slot.params.len()) {
                slot.params.push(value);
            }
            let fold = Id::unique("folded effect").with(slot.uid);
            let mut folded: bool = ui.data(|d| d.get_temp(fold)).unwrap_or(false);
            let back = ui.painter().add(Shape::Noop);
            let card = ui.push_id(slot.uid, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let r = ui.interact(head, ui.scope_id().with("head"), Sense::click_and_drag());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, !folded, kind.name()));
                mixer::drag_effect(&r, theme, slot);
                if r.clicked() {
                    folded = !folded;
                }
                let mut bar = super::timeline::child(ui, "bar", head.shrink2(vec2(4.0, 2.0)), head);
                bar.horizontal_centered(|ui| {
                    let tip = if slot.bypass { tr("Turn on") } else { tr("Bypass") };
                    if power(ui, theme, !slot.bypass, vec2(18.0, 17.0), tip).clicked() {
                        slot.bypass = !slot.bypass;
                    }
                });
                let ink = if slot.bypass { *theme.text_dim } else { *theme.text };
                let fade = if moving == Some(slot.uid) { 0.4 } else { 1.0 };
                let p = ui.painter();
                level(p, head.left_center() + vec2(28.0, 0.0), kind.name(), strong(10.5), ink.gamma_multiply(fade));
                let buttons = Rect::from_center_size(head.right_center() - vec2(23.0, 0.0), vec2(38.0, 18.0));
                let mut end = super::timeline::child(ui, "end", buttons, head);
                end.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let size = Vec2::splat(18.0);
                    if tool_button(ui, theme, Glyph::Fold(folded), None, size, if folded { tr("Unfold") } else { tr("Fold") }).clicked() {
                        folded = !folded;
                    }
                    if tool_button(ui, theme, Glyph::Cross, None, size, tr("Remove")).clicked() {
                        remove = Some(i);
                    }
                });
                context(&r).show(|ui| {
                    ui.menu_button(tr("Presets"), |ui| {
                        if let Some(w) = super::effects::preset_menu(ui, &self.presets, slot) {
                            wish = Some((slot.uid, w));
                        }
                    });
                    if ui.button(tr("Reset")).clicked() {
                        slot.params = kind.defaults();
                    }
                    if ui.button(tr("Remove")).clicked() {
                        remove = Some(i);
                    }
                });
                if !folded {
                    // A groove under the title: dark, with light on its lower edge.
                    let px = 1.0 / ui.ctx().pixels_per_point();
                    let y = ui.painter().round_to_pixel_center(head.bottom());
                    let across = head.x_range().shrink(1.0);
                    ui.painter().hline(across, y, super::theme::hair(*theme.outline));
                    ui.painter().hline(across, y + px, super::theme::hair(Color32::from_white_alpha(if theme.dark { 14 } else { 150 })));
                    ui.add_space(4.0);
                    Frame::new().inner_margin(Margin { left: 5, right: 5, top: 0, bottom: 8 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if slot.bypass {
                            ui.multiply_opacity(0.55);
                        }
                        if kind.has_key() {
                            let width = ui.available_width();
                            super::effects::key_picker(ui, theme, slot, &keys, width);
                        }
                        if kind == fx::Kind::Tune && ui.button(tr("Find the key of the song")).clicked() {
                            find = Some(slot.uid);
                        }
                        super::effects::editor(ui, theme, kind, &mut slot.params, live.as_deref(), rate, true);
                    });
                }
            }).response.rect;
            ui.data_mut(|d| d.insert_temp(fold, folded));
            let color = if theme.hardware { super::hardware::plate(theme) } else { mix(*theme.panel, *theme.control, 0.45) };
            let look = super::hardware::face(ui.painter(), theme, card, theme.rounding.max(4), color);
            ui.painter().set(back, look);
            rows.push((i, card));
        }
        if rows.is_empty() {
            ui.label(RichText::new(tr("No TapeRoom effect here yet. Choose one:")).color(*theme.text_dim));
            for kind in fx::ALL {
                let r = ui.add_sized(vec2(ui.available_width(), 22.0), Button::new(kind.name()));
                if r.clicked() {
                    *add = Some(kind);
                }
            }
        }
        if others > 0 {
            ui.label(RichText::new(trf("{} VST3 plugins are in the Track tab", &[&others])).size(10.5).color(*theme.text_dim));
        }
        if let Some(at) = mixer::dragged_effect_at(ui.ctx(), zone) {
            let next = rows.iter().find(|(_, r)| at.y < r.center().y);
            let place = next.map(|n| n.0).or(rows.last().map(|l| l.0 + 1)).unwrap_or(count);
            if let Some(y) = next.map(|n| n.1.top() - 3.0).or(rows.last().map(|l| l.1.bottom() + 3.0)) {
                let y = y.clamp(zone.top() + 1.0, zone.bottom() - 1.0);
                let x = rows[0].1.x_range();
                mixer::insert_mark(ui.painter(), theme, [pos2(x.min, y), pos2(x.max, y)]);
            }
            self.drop_spot = Some((chain, place));
        }
        if find.is_some() {
            self.session.find_key(None, find);
        }
        if let Some((uid, wish)) = wish {
            self.preset_wish(uid, wish);
        }
        if let (Some(i), Some(slots)) = (remove, self.session.chain_mut(chain)) {
            slots.remove(i);
        }
    }

    fn inspect_track(&mut self, ui: &mut Ui, theme: &Theme, id: u64) {
        let Some(kind) = self.session.project.track_mut(id).map(|t| t.kind) else { return };
        let open = self.fold(ui, theme, "track", if kind == Kind::Audio { tr("Track") } else { tr("Bus") }, 0);
        let Some(t) = self.session.project.track_mut(id) else { return };
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
            ui.painter().rect_filled(dot, 2, theme.track(t.color));
            ui.add(TextEdit::singleline(&mut t.name).font(strong(11.0)).desired_width(f32::INFINITY)).on_hover_text(tr("Track name"));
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
            number(ui, &db_short(t.volume_db), 10.5, *theme.text);
        });
        row(ui, theme, tr("Pan"), |ui| {
            pan(ui, theme, &mut t.pan, 22.0, &trf("{} pan", &[&name]));
            number(ui, &pan_text(t.pan), 10.5, *theme.text);
            ui.add_space(8.0);
            let (mute, solo) = (("M", &mut t.mute, *theme.mute, tr("Mute")), ("S", &mut t.solo, *theme.solo, tr("Solo")));
            if kind == Kind::Audio {
                let arm = ("R", &mut t.armed, *theme.record, tr("Arm for recording"));
                toggles(ui, theme, [mute, solo, arm, (icon::HEADPHONES, &mut t.monitor, *theme.play, tr("Hear the input live"))]);
            } else {
                toggles(ui, theme, [mute, solo]);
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
        let (font, ink) = if big { (strong(11.0), *theme.text) } else { (strong(9.0), *theme.text_dim) };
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
        level_job(p, pos2(rect.left() + 14.0, rect.center().y), (*galley.job).clone());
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
        row(ui, theme, tr("Pitch"), |ui| {
            ui.add(DragValue::new(&mut c.pitch).range(-12.0..=12.0).speed(0.05).max_decimals(2).custom_formatter(|v, _| format!("{v:+}")).suffix(" st"))
                .on_hover_text(tr("Semitones up or down. The speed stays the same."));
            for (text, by) in [("-", -1.0), ("+", 1.0)] {
                if ui.small_button(text).clicked() {
                    c.pitch = (c.pitch + by).clamp(-12.0, 12.0);
                }
            }
        });
        row(ui, theme, tr("Speed"), |ui| {
            let mut percent = c.speed * 100.0;
            let r = ui.add(DragValue::new(&mut percent).range(50.0..=200.0).speed(0.2).max_decimals(1).suffix(" %"));
            if r.on_hover_text(tr("The pitch stays the same.")).changed() {
                c.set_speed(percent / 100.0);
            }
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
            if ui.button(tr("Edit notes...")).on_hover_text(tr("Shows the notes of a sung clip, to move them one by one")).clicked() {
                self.open_notes(id);
            }
            if ui.button(tr("Make harmonies...")).clicked() {
                self.open_harmony();
            }
            if count == 1 && self.can_have_split() && ui.button(tr("Separate the voice...")).clicked() {
                self.open_split();
            }
            if ui.button(tr("Cut silence...")).clicked() {
                self.open_silence();
            }
            if ui.button(tr("Find key")).on_hover_text(tr("Listens to the clip and tells its key")).clicked() {
                self.session.find_key(Some(id), None);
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
            ui.add_space(8.0);
            if ui.button(tr("Plugin store")).clicked() {
                self.open_store();
            }
        });
        if let Some(pick) = chosen {
            let chain = self.view.track.map_or(Chain::Master, Chain::Track);
            self.add_effect(chain, &pick, None);
        }
    }
}

fn chain_key(chain: Chain) -> u64 {
    match chain {
        Chain::Master => mixer::MASTER,
        Chain::Track(id) => id,
    }
}

fn effect_row(ui: &mut Ui, theme: &Theme, name: &str, kind: &str, pick: impl Fn() -> Pick) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), if theme.compact { 15.5 } else { 17.0 }), Sense::click_and_drag());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if r.hovered() || r.dragged() || r.has_focus() {
        p.rect_filled(rect, 2, *theme.control);
    }
    let end = p.text(rect.left_center() + vec2(6.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(10.5), *theme.text).right();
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
    ui.label(RichText::new(text).font(strong(11.0)).color(*theme.text));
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
        p.text(rect.left_center(), Align2::LEFT_CENTER, label, FontId::proportional(10.5), *theme.text_dim);
        add(ui);
    });
}
