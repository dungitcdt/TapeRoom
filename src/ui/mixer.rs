//! The mixer: a narrow strip per track and bus, with the master on the right.
//! Its effect rack and sends are shared with the inspector.

use super::theme::{Theme, digits, strong};
use super::timeline::child;
use super::widgets::*;
use super::App;
use crate::engine::MAX_SENDS;
use crate::fx;
use crate::i18n::{tr, trf};
use crate::model::{Input, Kind, MIN_DB, SendTo};
use crate::session::Chain;
use crate::vst3_host::PluginInfo;
use eframe::egui::*;

fn strip_width(theme: &Theme) -> f32 {
    if theme.compact { 84.0 } else { 96.0 }
}
/// Meter key of the master strip. Track ids start above it.
pub const MASTER: u64 = 0;

/// An effect being dragged to a place in a chain.
#[derive(Clone)]
pub enum Pick {
    Builtin(fx::Kind),
    Vst(PluginInfo),
    /// One that is in the project already.
    Move(u64),
}

/// Id of the effect that is being moved.
pub fn moving(ctx: &Context) -> Option<u64> {
    DragAndDrop::payload::<Pick>(ctx).and_then(|p| if let Pick::Move(uid) = *p { Some(uid) } else { None })
}

/// Where the pointer is, if it holds an effect over `zone`.
pub fn dragged_effect_at(ctx: &Context, zone: Rect) -> Option<Pos2> {
    let held = DragAndDrop::has_payload_of_type::<Pick>(ctx);
    ctx.input(|i| i.pointer.interact_pos()).filter(|at| held && zone.contains(*at))
}

/// Lets an effect in a list be dragged to another place.
pub fn drag_effect(r: &Response, theme: &Theme, slot: &crate::model::PluginSlot) {
    if r.drag_started() {
        r.dnd_set_drag_payload(Pick::Move(slot.uid));
    }
    if r.dragged() && moving(&r.ctx) == Some(slot.uid) {
        super::side::drag_tag(r, theme, &slot.name);
    }
}

/// The line that shows where a dragged effect will go.
pub fn insert_mark(p: &Painter, theme: &Theme, ends: [Pos2; 2]) {
    p.line_segment(ends, Stroke::new(super::theme::px(3.0), *theme.accent));
    for end in ends {
        p.circle_filled(end, 2.5, *theme.accent);
    }
}

impl App {
    pub fn mixer(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        // Drawn in children of fixed size so that contents a few pixels too tall
        // cannot push the panel taller on every frame.
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        // The scroll bar takes room from every strip, the master too, so faders line up.
        let bar_id = ui.scope_id().with("scroll bar height");
        let bar: f32 = ui.data(|d| d.get_temp(bar_id)).unwrap_or(0.0);
        let height = area.height() - bar;
        let master = area.with_min_x(area.right() - strip_width(&theme) - 14.0);
        let mut m = child(ui, "master", master, master);
        self.strip(&mut m, &theme, Chain::Master, master.with_max_y(master.top() + height));
        let rest = area.with_max_x(master.left() - 4.0);
        let mut ui = child(ui, "strips", rest, rest);
        let list = |kind: Kind, app: &App| app.session.project.tracks.iter().filter(|t| t.kind == kind).map(|t| t.id).collect::<Vec<_>>();
        let (tracks, buses) = (list(Kind::Audio, self), list(Kind::Bus, self));
        let out = ScrollArea::horizontal().auto_shrink([false, false]).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal_top(|ui| {
                for id in tracks.iter().chain(&buses) {
                    if buses.first() == Some(id) {
                        ui.add_space(8.0);
                    }
                    let (rect, _) = ui.allocate_exact_size(vec2(strip_width(&theme), height), Sense::hover());
                    if ui.is_rect_visible(rect) {
                        self.strip(ui, &theme, Chain::Track(*id), rect);
                    }
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    let tip = tr("A bus collects several tracks, or the sends of a shared reverb.");
                    if ui.button(tr("Add bus")).on_hover_text(tip).clicked() {
                        self.view.track = Some(self.session.project.add_bus().id);
                    }
                });
            });
        });
        let taken = rest.height() - out.inner_rect.height();
        if taken != bar {
            ui.data_mut(|d| d.insert_temp(bar_id, taken));
            ui.ctx().request_repaint();
        }
    }

    fn strip(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain, rect: Rect) {
        let (key, name, color, kind) = match chain {
            Chain::Master => (MASTER, tr("Master").to_string(), *theme.accent, Kind::Bus),
            Chain::Track(id) => {
                let Some(t) = self.session.project.track_mut(id) else { return };
                (id, t.name.clone(), theme.track(t.color), t.kind)
            }
        };
        let clip = rect.intersect(ui.clip_rect());
        let selected = chain != Chain::Master && self.view.track == Some(key);
        let bg = ui.interact(clip, ui.scope_id().with(("strip", key)), Sense::click());
        if bg.clicked() && chain != Chain::Master {
            self.view.track = Some(key);
        }
        let label = rect.with_min_y(rect.bottom() - 19.0);
        let p = ui.painter().with_clip_rect(clip);
        let (top, bottom) = (mix(*theme.header, color, if selected { 0.30 } else { 0.16 }), mix(*theme.header, color, if selected { 0.18 } else { 0.06 }));
        if theme.glass.is_some() {
            theme.fill(&p, rect, 0, bottom, true);
            gradient(&p, rect, color.gamma_multiply(if selected { 0.32 } else { 0.18 }), Color32::TRANSPARENT);
        } else {
            gradient(&p, rect, top, bottom);
        }
        p.rect_filled(rect.with_max_y(rect.top() + 2.0), 0, color);
        p.rect_filled(label, 0, if selected { mix(color, Color32::WHITE, 0.25) } else { color });
        let text = p.with_clip_rect(label.shrink2(vec2(3.0, 0.0)).intersect(clip));
        let galley = p.layout_no_wrap(name.clone(), strong(11.0), ink_on(color));
        // Long names keep their beginning.
        let x = (label.center().x - galley.size().x / 2.0).max(label.left() + 4.0);
        text.galley(pos2(x, label.center().y - galley.size().y / 2.0), galley, Color32::WHITE);

        let inner = Rect::from_min_max(rect.min + vec2(5.0, 6.0), pos2(rect.right() - 5.0, label.top() - 4.0));
        let mut ui = child(ui, ("strip", key), inner, clip);
        let ui = &mut ui;
        ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
        let controls = if chain == Chain::Master { 22.0 + 60.0 } else { 22.0 + 21.0 + 32.0 + 20.0 };
        let free = inner.height() - controls;
        let tall = (free * if theme.compact { 0.42 } else { 0.5 }).max(118.0).min(free);
        let racks = free - tall - 6.0;
        if racks > 24.0 {
            let area = Rect::from_min_size(ui.cursor().min, vec2(inner.width(), racks));
            ui.allocate_rect(area, Sense::hover());
            let mut r = child(ui, "racks", area, area);
            ScrollArea::vertical().auto_shrink([false, false]).show(&mut r, |ui| {
                self.rack(ui, theme, chain, false, clip);
                if let (Chain::Track(id), Kind::Audio) = (chain, kind) {
                    self.sends(ui, theme, id, false);
                }
            });
        }
        if chain == Chain::Master {
            self.loudness(ui, theme, inner.width());
        }
        if let Chain::Track(id) = chain {
            if kind == Kind::Audio {
                self.output_picker(ui, theme, id, inner.width());
            } else {
                ui.add_sized(vec2(inner.width(), 17.0), Label::new(RichText::new(tr("Bus")).size(10.5).color(*theme.text_dim)));
            }
            let Some(t) = self.session.project.track_mut(id) else { return };
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.add_space(inner.width() / 2.0 - 29.0);
                pan(ui, theme, &mut t.pan, 26.0, &trf("{} pan", &[&name]));
                ui.label(RichText::new(pan_text(t.pan)).font(digits(10.0)).color(*theme.text_dim));
            });
            ui.horizontal(|ui| {
                let count = if kind == Kind::Audio { 3.0 } else { 2.0 };
                ui.add_space(((inner.width() - count * 18.0 - (count - 1.0) * 3.0) / 2.0 - 3.0).max(0.0));
                letter_toggle(ui, theme, "M", &mut t.mute, *theme.mute, tr("Mute"));
                letter_toggle(ui, theme, "S", &mut t.solo, *theme.solo, tr("Solo"));
                if kind == Kind::Audio {
                    letter_toggle(ui, theme, "R", &mut t.armed, *theme.record, tr("Arm for recording"));
                }
            });
        }
        let project = &mut self.session.project;
        let db = match chain {
            Chain::Master => &mut project.master_db,
            Chain::Track(id) => &mut project.track_mut(id).unwrap().volume_db,
        };
        let room = (ui.available_height() - 20.0).max(40.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space((inner.width() - 14.0 - 28.0 - 14.0 - 6.0) / 2.0);
            db_scale(ui, theme, vec2(14.0, room));
            fader(ui, theme, db, vec2(28.0, room), &trf("{} volume", &[&name]));
            self.meters.show(ui, theme, key, vec2(12.0, room), true);
        });
        // Fader level on the left, highest recent peak on the right.
        let (r, _) = ui.allocate_exact_size(vec2(inner.width(), 15.0), Sense::hover());
        let hold = self.meters.hold(key);
        let p = ui.painter();
        p.rect_filled(r, 2, *theme.lcd);
        p.text(r.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, db_short(*db), digits(10.0), *theme.lcd_text);
        let ink = if hold > 0.0 { *theme.meter_high } else { theme.lcd_text.gamma_multiply(0.7) };
        p.text(r.right_center() - vec2(5.0, 0.0), Align2::RIGHT_CENTER, db_short(hold), digits(10.0), ink);

        if chain != Chain::Master {
            bg.context_menu(|ui| self.track_menu(ui, key));
        }
        if let Chain::Track(id) = chain {
            self.strip_name(ui, theme, id, label, clip);
        }
        self.drop_effect_on(ui, theme, chain, clip);
    }

    /// Loudness since the music was started, in LUFS. A click starts over.
    fn loudness(&mut self, ui: &mut Ui, theme: &Theme, width: f32) {
        let (rect, r) = ui.allocate_exact_size(vec2(width, 56.0), Sense::click());
        let p = ui.painter();
        p.rect_filled(rect, 3, *theme.lcd);
        let dim = theme.lcd_text.gamma_multiply(0.62);
        let heard = &self.session.heard;
        let text = |v: f32| if v <= crate::loudness::SILENT { "-".into() } else { format!("{v:.1}") };
        p.text(rect.left_top() + vec2(5.0, 9.0), Align2::LEFT_CENTER, "LUFS", FontId::proportional(8.5), dim);
        let all = text(heard.integrated());
        p.text(rect.right_top() + vec2(-5.0, 13.0), Align2::RIGHT_CENTER, &all, digits(15.0), *theme.lcd_text);
        for (i, (name, v)) in [(tr("Short"), heard.short()), (tr("Now"), heard.momentary())].into_iter().enumerate() {
            let y = rect.top() + 32.0 + i as f32 * 14.0;
            p.text(pos2(rect.left() + 5.0, y), Align2::LEFT_CENTER, name, FontId::proportional(9.0), dim);
            p.text(pos2(rect.right() - 5.0, y), Align2::RIGHT_CENTER, text(v), digits(10.0), *theme.lcd_text);
        }
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("LUFS {all}")));
        if r.on_hover_text(tr("Loudness of the whole mix since you pressed play, of the last 3 seconds, and now. Streaming services play music at about -14 LUFS. Click to start over.")).clicked() {
            self.session.heard.clear();
        }
    }

    /// The name at the foot of a strip. A double-click changes it.
    fn strip_name(&mut self, ui: &mut Ui, theme: &Theme, id: u64, label: Rect, clip: Rect) {
        let salt = ui.scope_id().with(("strip name", id));
        if let Some((_, text)) = self.view.rename.as_mut().filter(|(r, _)| *r == id) {
            ui.painter().with_clip_rect(clip).rect_filled(label, 0, *theme.lcd);
            let mut field = super::timeline::child(ui, ("rename", id), label.shrink2(vec2(4.0, 2.0)), clip);
            let edit = TextEdit::singleline(text).id(salt).font(strong(11.0)).frame(Frame::NONE).margin(Margin::ZERO).desired_width(label.width() - 8.0);
            let mut out = edit.show(&mut field);
            let started = salt.with("started");
            if !ui.data(|d| d.get_temp(started).unwrap_or(false)) {
                ui.data_mut(|d| d.insert_temp(started, true));
                out.response.request_focus();
                out.response.scroll_to_me(None);
                let all = text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(text.chars().count()));
                out.state.cursor.set_char_range(Some(all));
                out.state.store(ui.ctx(), out.response.id);
            } else if !out.response.has_focus() {
                ui.data_mut(|d| d.remove::<bool>(started));
                let name = text.trim().to_string();
                self.view.rename = None;
                let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
                if !cancelled && !name.is_empty() && let Some(t) = self.session.project.track_mut(id) {
                    t.name = name;
                }
            }
            return;
        }
        let r = ui.interact(label.intersect(clip), salt.with("label"), Sense::click());
        if r.clicked() {
            self.view.track = Some(id);
        }
        if r.double_clicked() && let Some(t) = self.session.project.track_mut(id) {
            self.view.rename = Some((id, t.name.clone()));
        }
        let r = r.on_hover_text(tr("Double-click to rename"));
        r.context_menu(|ui| self.track_menu(ui, id));
    }

    // ---- Effects ----

    /// The insert effects of a track or the master.
    /// The effects of a chain. Anything dropped in `zone` goes into it.
    pub fn rack(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain, folds: bool, zone: Rect) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let width = ui.available_width();
        let count = self.session.chain_mut(chain).map_or(0, |c| c.len());
        let mut open = true;
        ui.horizontal(|ui| {
            if folds {
                open = self.fold(ui, theme, "effects", tr("Effects"), count);
            } else {
                caption(ui, theme, tr("Effects"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = tool_button(ui, theme, Glyph::Font(icon::ADD), None, vec2(16.0, 14.0), tr("Add effect"));
                Popup::menu(&r).show(|ui| self.effect_menu(ui, chain));
            });
        });
        if !open {
            ui.add_space(3.0);
            return;
        }
        let slots = self.session.chain_mut(chain).cloned().unwrap_or_default();
        let (mut open, mut remove, mut toggle, mut resize, mut swap) = (None, None, None, None, None);
        let mut wish = None;
        let top = ui.cursor().top();
        let moving = moving(ui.ctx());
        let mut rows = vec![];
        for (i, slot) in slots.iter().enumerate() {
            let error = self.session.plugins.get(&slot.uid).and_then(|p| p.live.as_ref().err());
            let (rect, _) = ui.allocate_exact_size(vec2(width, if theme.compact { 15.5 } else { 17.0 }), Sense::hover());
            let r = ui.interact(rect, ui.scope_id().with(("slot", slot.uid)), Sense::click_and_drag());
            rows.push(rect);
            drag_effect(&r, theme, slot);
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &slot.name));
            let power = rect.with_max_x(rect.left() + 16.0);
            let pr = ui.interact(power, ui.scope_id().with(("power", slot.uid)), Sense::click());
            pr.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, !slot.bypass, tr("Bypass")));
            let p = ui.painter();
            let lit = !slot.bypass && error.is_none();
            let fill = if r.hovered() { *theme.control_hover } else { *theme.control };
            p.rect_filled(rect, 2, if lit { mix(fill, *theme.accent, 0.16) } else { fill });
            let fade = if moving == Some(slot.uid) { 0.4 } else { 1.0 };
            let dot = if error.is_some() { *theme.record } else if lit { *theme.accent } else { *theme.text_dim };
            p.text(power.center(), Align2::CENTER_CENTER, icon::POWER, super::theme::icons(8.5), dot);
            let ink = if error.is_some() { *theme.record } else if lit { *theme.text } else { *theme.text_dim };
            let text = rect.with_min_x(power.right() + 1.0).with_max_x(rect.right() - 3.0);
            p.with_clip_rect(text.intersect(ui.clip_rect())).text(text.left_center(), Align2::LEFT_CENTER, &slot.name, FontId::proportional(10.5), ink.gamma_multiply(fade));
            if pr.clicked() {
                toggle = Some(i);
            }
            pr.on_hover_text(if slot.bypass { tr("Turn on") } else { tr("Bypass") });
            if r.clicked() {
                open = Some(slot.uid);
            }
            let r = r.on_hover_text(match error {
                Some(e) => e.clone(),
                None => format!("{}\n{}", slot.name, tr("Click to open, drag to move. Right-click for more.")),
            });
            r.context_menu(|ui| {
                if ui.button(if slot.bypass { tr("Turn on") } else { tr("Bypass") }).clicked() {
                    toggle = Some(i);
                }
                if fx::Kind::from_id(&slot.cid).is_none() {
                    let mut original = self.session.config.original_size.contains(&slot.cid);
                    let tip = tr("Choose this if the plugin looks blurry on a high-resolution screen.");
                    if ui.checkbox(&mut original, tr("Original window size (sharpest)")).on_hover_text(tip).clicked() {
                        resize = Some(slot.uid);
                    }
                }
                ui.menu_button(tr("Presets"), |ui| {
                    if let Some(w) = super::effects::preset_menu(ui, &self.presets, slot) {
                        wish = Some((slot.uid, w));
                    }
                });
                if i > 0 && ui.button(tr("Move up")).clicked() {
                    swap = Some((i, i - 1));
                }
                if i + 1 < slots.len() && ui.button(tr("Move down")).clicked() {
                    swap = Some((i, i + 1));
                }
                if ui.button(tr("Remove")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(at) = dragged_effect_at(ui.ctx(), zone) {
            let clip = ui.clip_rect();
            let place = if at.y > clip.bottom() { rows.len() } else { rows.iter().filter(|r| r.center().y < at.y).count() };
            let y = rows.get(place).map(|r| r.top()).or(rows.last().map(|r| r.bottom() + 2.0)).unwrap_or(top) - 1.0;
            let y = y.clamp(clip.top() + 1.0, (clip.bottom() - 1.0).max(clip.top() + 1.0));
            let left = ui.max_rect().left();
            insert_mark(ui.painter(), theme, [pos2(left, y), pos2(left + width, y)]);
            self.drop_spot = Some((chain, place));
            if rows.is_empty() {
                ui.add_space(3.0);
            }
        }
        if let Some((uid, wish)) = wish {
            self.preset_wish(uid, wish);
        }
        if let Some(uid) = open {
            self.open_effect(uid);
        }
        if let Some(uid) = resize {
            self.session.toggle_original_size(uid);
        }
        if let Some(slots) = self.session.chain_mut(chain) {
            if let Some(i) = toggle {
                slots[i].bypass = !slots[i].bypass;
            }
            if let Some((a, b)) = swap {
                slots.swap(a, b);
            }
            if let Some(i) = remove {
                slots.remove(i);
            }
        }
        ui.add_space(3.0);
    }

    pub fn effect_menu(&mut self, ui: &mut Ui, chain: Chain) {
        for kind in fx::ALL {
            if ui.button(kind.name()).clicked() {
                self.add_effect(chain, &Pick::Builtin(kind), None);
                ui.close();
            }
        }
        ui.separator();
        if ui.button(tr("VST3 plugins...")).clicked() {
            self.browse_plugins(chain);
            ui.close();
        }
        ui.menu_button(tr("My chains"), |ui| {
            let (mut used, mut gone) = (None, None);
            for (i, p) in self.presets.chains.iter().enumerate() {
                match super::effects::saved_row(ui, &p.name) {
                    Some(true) => used = Some(p.slots.clone()),
                    Some(false) => gone = Some(i),
                    None => {}
                }
            }
            if !self.presets.chains.is_empty() {
                ui.separator();
            }
            let any = self.session.chain_mut(chain).is_some_and(|c| !c.is_empty());
            if ui.add_enabled(any, Button::new(tr("Save this chain..."))).clicked() {
                self.ask_name(super::Naming::Chain(chain));
            }
            if let Some(slots) = used {
                self.session.add_chain(chain, &slots);
            }
            if let Some(i) = gone {
                self.presets.chains.remove(i);
                self.presets.save();
            }
        });
    }

    /// Puts an effect at a place in a chain, or at its end.
    pub fn add_effect(&mut self, chain: Chain, pick: &Pick, at: Option<usize>) {
        let uid = match pick {
            Pick::Builtin(kind) => self.session.add_builtin(chain, *kind),
            Pick::Vst(info) => self.session.add_plugin(chain, info),
            Pick::Move(uid) => *uid,
        };
        if let Some(at) = at {
            self.session.move_effect(uid, chain, at);
        }
        if matches!(pick, Pick::Builtin(_)) {
            self.open_effect(uid);
        }
    }

    pub fn open_effect(&mut self, uid: u64) {
        let builtin = self.session.project.slots().any(|s| s.uid == uid && fx::Kind::from_id(&s.cid).is_some());
        if !builtin {
            self.session.open_editor(uid);
        } else if self.open_fx.contains(&uid) {
            self.open_fx.retain(|u| *u != uid);
        } else {
            self.open_fx.push(uid);
        }
    }

    pub fn drop_effect(&mut self, ui: &mut Ui, theme: &Theme, track: u64, rect: Rect) {
        self.drop_effect_on(ui, theme, Chain::Track(track), rect);
    }

    /// Accepts an effect dragged here, at the place marked by the list of effects.
    pub fn drop_effect_on(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain, rect: Rect) {
        let spot = self.drop_spot.take().filter(|(c, _)| *c == chain).map(|(_, at)| at);
        if !DragAndDrop::has_payload_of_type::<Pick>(ui.ctx()) || !ui.rect_contains_pointer(rect) {
            return;
        }
        ui.painter().rect_stroke(rect, 0, Stroke::new(super::theme::px(2.0), *theme.accent), StrokeKind::Inside);
        if ui.input(|i| i.pointer.any_released())
            && let Some(pick) = DragAndDrop::take_payload::<Pick>(ui.ctx())
        {
            self.add_effect(chain, &pick, Some(spot.unwrap_or(usize::MAX)));
        }
    }

    // ---- Routing ----

    pub fn sends(&mut self, ui: &mut Ui, theme: &Theme, id: u64, folds: bool) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let buses: Vec<(u64, String)> = self.session.project.buses().map(|b| (b.id, b.name.clone())).collect();
        let mut new_bus = false;
        let Some(track) = self.session.project.track_mut(id) else { return };
        let count = track.sends.len();
        let mut open = true;
        ui.horizontal(|ui| {
            if folds {
                open = self.fold(ui, theme, "sends", tr("Sends"), count);
            } else {
                caption(ui, theme, tr("Sends"));
            }
            let Some(track) = self.session.project.track_mut(id) else { return };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = tool_button(ui, theme, Glyph::Font(icon::ADD), None, vec2(16.0, 14.0), tr("Add send"));
                Popup::menu(&r).show(|ui| {
                    for (bus, name) in &buses {
                        let used = track.sends.iter().any(|s| s.to == *bus) || track.sends.len() >= MAX_SENDS;
                        if ui.add_enabled(!used, Button::new(name)).clicked() {
                            track.sends.push(SendTo { to: *bus, db: -12.0 });
                        }
                    }
                    if ui.button(tr("New bus")).clicked() {
                        new_bus = true;
                    }
                });
            });
        });
        let Some(track) = self.session.project.track_mut(id) else { return };
        let mut remove = None;
        for (i, send) in track.sends.iter_mut().enumerate().filter(|_| open) {
            let Some((_, name)) = buses.iter().find(|(b, _)| *b == send.to) else { continue };
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 17.0), Sense::hover());
            let r = ui.interact(rect, ui.scope_id().with(("send", i)), Sense::click_and_drag());
            r.widget_info(|| WidgetInfo::slider(true, send.db as f64, name));
            if r.dragged() {
                let speed = if ui.input(|i| i.modifiers.shift) { 0.05 } else { 0.4 };
                send.db = (send.db + r.drag_delta().x * speed).clamp(MIN_DB, MAX_DB);
            }
            if r.double_clicked() {
                send.db = 0.0;
            }
            let p = ui.painter();
            p.rect_filled(rect, 2, if r.hovered() { *theme.control_hover } else { *theme.control });
            let level = rect.with_max_x(rect.left() + rect.width() * (send.db - MIN_DB) / (MAX_DB - MIN_DB));
            p.rect_filled(level, 2, theme.accent.gamma_multiply(0.35));
            let text = p.with_clip_rect(rect.with_max_x(rect.right() - 26.0).intersect(ui.clip_rect()));
            text.text(rect.left_center() + vec2(5.0, 0.0), Align2::LEFT_CENTER, name, FontId::proportional(10.5), *theme.text);
            p.text(rect.right_center() - vec2(4.0, 0.0), Align2::RIGHT_CENTER, db_short(send.db), digits(9.5), *theme.text);
            let r = r.on_hover_text(tr("Drag sideways to set the level. Right-click to remove."));
            r.context_menu(|ui| {
                if ui.button(tr("Remove")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            track.sends.remove(i);
        }
        if new_bus {
            let to = self.session.project.add_bus().id;
            if let Some(t) = self.session.project.track_mut(id).filter(|t| t.sends.len() < MAX_SENDS) {
                t.sends.push(SendTo { to, db: -12.0 });
            }
        }
        ui.add_space(3.0);
    }

    pub fn output_picker(&mut self, ui: &mut Ui, theme: &Theme, id: u64, width: f32) {
        let buses: Vec<(u64, String)> = self.session.project.buses().map(|b| (b.id, b.name.clone())).collect();
        let Some(track) = self.session.project.track_mut(id) else { return };
        let now = buses.iter().find(|(b, _)| Some(*b) == track.output).map_or(tr("Master"), |(_, n)| n);
        dropdown(ui, theme, now, width, tr("Output"), |ui| {
            ui.selectable_value(&mut track.output, None, tr("Master"));
            for (bus, name) in &buses {
                ui.selectable_value(&mut track.output, Some(*bus), name);
            }
        });
    }
}

/// Chooses what a track records. Returns true when app audio was picked.
pub fn input_picker(ui: &mut Ui, theme: &Theme, input: &mut Input, choices: &[(Input, String)], width: f32) -> bool {
    let picked = dropdown(ui, theme, &input.label(), width, tr("Input"), |ui| {
        let mut link = false;
        for (choice, label) in choices {
            link |= ui.selectable_value(input, *choice, label).clicked() && *choice == Input::App;
        }
        link
    });
    picked == Some(true)
}
