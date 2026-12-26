//! The mixer: one strip per track plus the master.

use super::App;
use super::theme::Theme;
use super::widgets::*;
use crate::i18n::{tr, trf};
use crate::session::Chain;
use eframe::egui::*;

const STRIP: f32 = 124.0;
/// Meter key of the master strip. Track ids start above it.
pub const MASTER: u64 = 0;

impl App {
    pub fn mixer(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        // Drawn in a child so that contents a few pixels too tall cannot push the
        // panel taller on every frame.
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area));
        ui.set_clip_rect(area.intersect(ui.clip_rect()));
        let height = area.height();
        ui.horizontal_top(|ui| {
            self.strip(ui, &theme, Chain::Master, height);
            ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for id in self.session.project.tracks.iter().map(|t| t.id).collect::<Vec<_>>() {
                        self.strip(ui, &theme, Chain::Track(id), height - 10.0);
                    }
                });
            });
        });
    }

    fn strip(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain, height: f32) {
        let (key, name, color) = match chain {
            Chain::Master => (MASTER, tr("Master").to_string(), *theme.accent),
            Chain::Track(id) => {
                let Some(t) = self.session.project.track_mut(id) else { return };
                (id, t.name.clone(), theme.track(t.color))
            }
        };
        let frame = Frame::new().fill(*theme.lane).corner_radius(theme.corner()).inner_margin(7);
        frame.show(ui, |ui| {
            ui.push_id(key, |ui| {
                ui.set_width(STRIP - 14.0);
                ui.set_height(height - 14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.painter().rect_filled(ui.available_rect_before_wrap().with_max_y(ui.cursor().top() + 3.0), 1, color);
                    ui.add_space(6.0);
                    ui.add(Label::new(RichText::new(&name).strong()).truncate());
                    let list = (height * 0.32).max(48.0);
                    ScrollArea::vertical().max_height(list).min_scrolled_height(list).auto_shrink([false, false]).show(ui, |ui| {
                        self.chain(ui, theme, chain);
                    });
                    if let Chain::Track(id) = chain
                        && let Some(t) = self.session.project.track_mut(id)
                    {
                        pan(ui, theme, &mut t.pan, STRIP - 14.0, &trf("{} pan", &[&name]));
                        ui.horizontal(|ui| {
                            letter_toggle(ui, theme, "M", &mut t.mute, *theme.mute, tr("Mute"));
                            letter_toggle(ui, theme, "S", &mut t.solo, *theme.solo, tr("Solo"));
                            letter_toggle(ui, theme, "R", &mut t.armed, *theme.record, tr("Arm for recording"));
                        });
                    }
                    let project = &mut self.session.project;
                    let db = match chain {
                        Chain::Master => &mut project.master_db,
                        Chain::Track(id) => &mut project.track_mut(id).unwrap().volume_db,
                    };
                    let room = (ui.available_height() - 20.0).max(40.0);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        fader(ui, theme, db, vec2(30.0, room), &trf("{} volume", &[&name]));
                        ui.add_space(8.0);
                        self.meters.show(ui, theme, key, vec2(18.0, room));
                    });
                    ui.vertical_centered(|ui| ui.label(RichText::new(db_text(*db)).size(12.0).color(*theme.text_dim)));
                });
            });
        });
    }

    fn chain(&mut self, ui: &mut Ui, theme: &Theme, chain: Chain) {
        let slots = self.session.chain_mut(chain).cloned().unwrap_or_default();
        let (mut open, mut remove, mut toggle, mut up, mut resize) = (None, None, None, None, None);
        for (i, slot) in slots.iter().enumerate() {
            let error = self.session.plugins.get(&slot.uid).and_then(|p| p.live.as_ref().err());
            let ink = if error.is_some() {
                *theme.record
            } else if slot.bypass {
                *theme.text_dim
            } else {
                *theme.text
            };
            let mut text = RichText::new(&slot.name).size(12.0).color(ink);
            if slot.bypass {
                text = text.strikethrough();
            }
            let r = ui.add_sized(vec2(ui.available_width(), 20.0), Button::new(text).truncate());
            let r = r.on_hover_text(match error {
                Some(e) => e.clone(),
                None => format!("{}\n{}", slot.name, tr("Click to open. Right-click for more.")),
            });
            if r.clicked() {
                open = Some(slot.uid);
            }
            r.context_menu(|ui| {
                if ui.button(if slot.bypass { tr("Turn on") } else { tr("Bypass") }).clicked() {
                    toggle = Some(i);
                }
                let mut original = self.session.config.original_size.contains(&slot.cid);
                let tip = tr("Choose this if the plugin looks blurry on a high-resolution screen.");
                if ui.checkbox(&mut original, tr("Original window size (sharpest)")).on_hover_text(tip).clicked() {
                    resize = Some(slot.uid);
                }
                if i > 0 && ui.button(tr("Move up")).clicked() {
                    up = Some(i);
                }
                if ui.button(tr("Remove")).clicked() {
                    remove = Some(i);
                }
            });
        }
        if ui.add_sized(vec2(ui.available_width(), 20.0), Button::new(RichText::new(tr("+ Effect")).size(12.0))).clicked() {
            self.browse_plugins(chain);
        }
        if let Some(uid) = open {
            self.session.open_editor(uid);
        }
        if let Some(uid) = resize {
            self.session.toggle_original_size(uid);
        }
        if let Some(slots) = self.session.chain_mut(chain) {
            if let Some(i) = toggle {
                slots[i].bypass = !slots[i].bypass;
            }
            if let Some(i) = up {
                slots.swap(i, i - 1);
            }
            if let Some(i) = remove {
                slots.remove(i);
            }
        }
    }
}
