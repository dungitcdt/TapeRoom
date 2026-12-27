//! The plugin store.

use super::dialogs::open_in_windows;
use super::theme::{Theme, strong};
use super::{App, Dialog};
use crate::i18n::{tr, trf};
use crate::update::numbers;
use eframe::egui::*;

impl App {
    pub fn open_store(&mut self) {
        self.store.look(self.session.repaint.clone());
        self.dialog = Some(Dialog::Store);
    }

    /// Separating a voice is worth a button: it is installed or can be bought.
    pub fn can_have_split(&self) -> bool {
        crate::stems::addon().is_some() || self.store.state().offer.on_sale()
    }

    pub fn store_dialog(&mut self, ui: &mut Ui, theme: &Theme) {
        ui.set_width(430.0);
        let state = self.store.state();
        let wake = self.session.repaint.clone();
        let offer = &state.offer;
        let dim = |text: String| RichText::new(text).color(*theme.text_dim);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Voice separation")).font(strong(14.0)));
            if let Some(here) = &state.here {
                ui.label(dim(here.version.clone()));
            } else if offer.on_sale() {
                ui.label(dim(offer.price.clone()));
            }
        });
        ui.label(tr("Takes the voice out of any song. It runs on your own computer, and nothing is uploaded."));
        ui.label(dim(tr("Needs 3 GB of free memory and 480 MB on the disk. A song takes several minutes.").into()));

        // Its files are in use while it works.
        let free = state.work.is_none() && self.session.split.is_none();
        let locked = state.here.as_ref().is_some_and(|h| h.licence == "none");
        let ready = state.here.is_some() && !locked;
        ui.add_enabled_ui(free, |ui| {
            if ready {
                ui.label(tr("Installed. Select one clip of a song, then choose to separate the voice."));
            } else if offer.on_sale() {
                ui.label(tr("Buying gives you a key. Enter it here to install the plugin."));
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut self.licence_key).hint_text(tr("Licence key")).desired_width(270.0));
                    let given = !self.licence_key.trim().is_empty();
                    if ui.add_enabled(given, Button::new(tr("Activate"))).on_hover_text(tr("Sends the key to the shop, Polar. Nothing about you or your projects is sent.")).clicked() {
                        self.store.activate(self.licence_key.clone(), wake.clone());
                    }
                });
            } else if state.here.is_none() {
                ui.label(tr("Coming soon."));
            }
            ui.horizontal(|ui| {
                if !ready && offer.on_sale() && ui.button(RichText::new(trf("Buy for {}", &[&offer.price])).font(strong(12.0))).clicked() {
                    open_in_windows(&offer.buy);
                }
                if let Some(here) = &state.here {
                    let newer = offer.on_sale() && numbers(&offer.version) > numbers(&here.version);
                    if newer && ui.button(trf("Update to {}", &[&offer.version])).clicked() {
                        self.store.install(wake.clone());
                    }
                    if here.licence == "ok" && ui.button(tr("Take the key off")).on_hover_text(tr("Frees the key for another computer.")).clicked() {
                        self.store.release(wake.clone());
                    }
                    if ui.button(tr("Remove")).clicked() {
                        self.store.remove(wake.clone());
                    }
                }
            });
        });
        match (&state.work, &state.failed) {
            (Some(Some(part)), _) => {
                ui.add(ProgressBar::new(*part).show_percentage());
            }
            (None, Some(e)) => {
                ui.add(Label::new(RichText::new(e).color(*theme.record)).wrap());
            }
            _ => {}
        }
        ui.horizontal(|ui| {
            if ui.button(tr("Close")).clicked() {
                self.dialog = None;
            }
            // Beside the button, so the window keeps its height.
            if state.work == Some(None) {
                ui.spinner();
            }
        });
    }
}
