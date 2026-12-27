//! Updates, and what is new in each version.

use super::theme::{Theme, strong};
use super::{App, Pending};
use crate::i18n::{tr, trf};
use crate::install::VERSION;
use crate::update::{EVERY, State};
use eframe::egui::*;
use std::time::{SystemTime, UNIX_EPOCH};

/// The latest version first.
fn news() -> [(&'static str, Vec<&'static str>); 3] {
    [
        ("1.2.0", vec![
            tr("Harmonies are made from a lead vocal, in the key of the song"),
            tr("One click masters the mix, at the loudness you want or close to another song"),
            tr("A plugin store. Its first plugin, voice separation, is coming soon"),
            tr("Muted clips show their sound again after a project is opened"),
        ]),
        ("1.1.0", vec![
            tr("TapeRoom installs like any other program and keeps itself up to date"),
            tr("Clips can be merged into one, for chosen clips or a whole track"),
            tr("Cutting silence can fade both ends of every part"),
            tr("The playhead follows the pointer, and a button beside the magnet makes it snap to the grid"),
            tr("Each project opens at the place and zoom you left it, and the video window where you put it"),
            tr("Stopping can return to where playing began"),
            tr("A track is sent to a bus from its menu, and an effect removed with a right-click"),
            tr("The program no longer closes by accident while it plays or records"),
            tr("A warning when another program cannot play because ASIO holds the sound card"),
        ]),
        ("1.0.0", vec![tr("The first release")]),
    ]
}

impl App {
    /// Shows what is new after an update, and looks for the next one.
    pub fn greet(&mut self, first_time: bool) {
        let config = &mut self.session.config;
        let updated = !first_time && config.version_seen != VERSION;
        config.version_seen = VERSION.into();
        if updated && self.dialog.is_none() {
            self.open_settings();
            self.page = super::settings::Page::Updates;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let config = &mut self.session.config;
        if config.look_for_updates && now.abs_diff(config.last_look) > EVERY {
            config.last_look = now;
            self.updater.look(false, self.session.repaint.clone());
        }
    }

    /// The version that can be had, if there is one.
    pub fn newer_version(&self) -> Option<String> {
        match self.updater.state() {
            State::Found(f) | State::Fetching(f, _) | State::Ready(f, _) => Some(f.version),
            _ => None,
        }
    }

    /// Starts the setup file that was fetched and ends the program.
    pub fn install_update(&mut self) {
        let State::Ready(_, setup) = self.updater.state() else { return };
        match crate::update::start(&setup, self.session.path.as_deref()) {
            Ok(()) => self.session.shut_down(),
            Err(e) => self.session.messages.push(format!("{e:#}")),
        }
    }

    pub fn updates_page(&mut self, ui: &mut Ui, theme: &Theme) {
        let wake = self.session.repaint.clone();
        let state = self.updater.state();
        ui.horizontal(|ui| {
            let look = |ui: &mut Ui, app: &App| {
                if ui.button(tr("Look for updates")).clicked() {
                    app.updater.look(true, wake.clone());
                }
            };
            match &state {
                State::Idle => {
                    ui.label(trf("You have version {}.", &[&VERSION]));
                    look(ui, self);
                }
                State::Looking => {
                    ui.spinner();
                    ui.label(tr("Looking for updates..."));
                }
                State::Latest => {
                    ui.label(trf("Version {} is the latest.", &[&VERSION]));
                    look(ui, self);
                }
                State::Found(f) => {
                    ui.label(trf("TapeRoom {} is available.", &[&f.version]));
                    if ui.button(tr("Download")).clicked() {
                        self.updater.fetch(f.clone(), wake.clone());
                    }
                }
                State::Fetching(_, part) => {
                    ui.add(ProgressBar::new(*part).desired_width(260.0).show_percentage());
                }
                State::Ready(f, _) => {
                    ui.label(trf("TapeRoom {} is ready.", &[&f.version]));
                    if ui.button(tr("Install and restart")).clicked() {
                        self.request(Pending::Update);
                    }
                }
                State::Failed(e) => {
                    ui.label(tr("The update did not work.")).on_hover_text(e);
                    look(ui, self);
                }
            }
        });
        if let State::Failed(e) = &state {
            ui.label(RichText::new(e).color(*theme.text_dim));
        }
        ui.checkbox(&mut self.session.config.look_for_updates, tr("Look for updates once a day")).on_hover_text(tr("Asks GitHub for the number of the latest version. Nothing about you or your projects is sent."));
        ui.add_space(6.0);
        if let State::Found(f) | State::Fetching(f, _) | State::Ready(f, _) = &state {
            heading(ui, theme, &f.version);
            for line in f.notes.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let plain = line.replace("**", "").replace('`', "");
                match (plain.strip_prefix("- "), plain.strip_prefix('#')) {
                    (Some(item), _) => point(ui, theme, item),
                    (_, Some(title)) => {
                        ui.label(RichText::new(title.trim_start_matches('#').trim()).font(strong(12.0)));
                    }
                    _ => {
                        ui.label(plain);
                    }
                }
            }
            ui.add_space(6.0);
        }
        for (version, points) in news() {
            heading(ui, theme, version);
            points.iter().for_each(|p| point(ui, theme, p));
            ui.add_space(6.0);
        }
    }
}

fn heading(ui: &mut Ui, theme: &Theme, version: &str) {
    ui.label(RichText::new(trf("What's new in {}", &[&version])).font(strong(14.0)).color(*theme.text));
}

fn point(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 2.0, *theme.accent);
        ui.add(Label::new(text).wrap());
    });
}
