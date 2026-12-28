//! The window of the setup file: installs TapeRoom, or takes it away.

use super::theme::{self, Theme, strong};
use crate::i18n::{self, tr, trf};
use crate::install::{Job, Place, VERSION, start};
use crate::session::{Config, config_dir, read_json};
use eframe::egui::*;

enum Step {
    Ask,
    Done,
    Failed(String),
}

pub struct Setup {
    theme: Theme,
    place: Place,
    remove: bool,
    /// Another version is there already.
    before: bool,
    desktop: bool,
    step: Step,
}

/// Opens the window. `failed` is what went wrong with an update.
pub fn run(job: Job, place: Place, failed: Option<String>) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default().with_title("TapeRoom").with_icon(super::window_icon()).with_inner_size([480.0, 320.0]).with_resizable(false).with_maximize_button(false),
        centered: true,
        ..Default::default()
    };
    theme::follow_windows_text_smoothing();
    eframe::run_native("TapeRoom Setup", options, Box::new(|cc| Ok(Box::new(Setup::new(&cc.egui_ctx, job, place, failed)))))
}

impl Setup {
    pub fn new(ctx: &Context, job: Job, place: Place, failed: Option<String>) -> Self {
        let config: Config = read_json("config.json");
        i18n::load_user_languages(&config_dir().join("languages"));
        i18n::set_language(&config.language);
        theme::install_fonts(ctx, crate::fonts::INTER, &config.language);
        let theme = Theme::default();
        theme.apply(ctx);
        let before = place.installed();
        Setup { theme, remove: job == Job::Remove, before, desktop: !before || place.on_desktop(), place, step: failed.map_or(Step::Ask, Step::Failed) }
    }

    pub fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if theme::set_scale(ctx.pixels_per_point()) {
            self.theme.apply(&ctx);
        }
        let theme = self.theme.clone();
        let mut close = false;
        CentralPanel::default().frame(Frame::new().fill(*theme.panel).inner_margin(26)).show(ui, |ui| {
            super::settings::brand(ui, &theme);
            ui.add_space(14.0);
            let dim = |t: String| RichText::new(t).color(*theme.text_dim);
            match (&self.step, self.remove) {
                (Step::Ask, false) => {
                    ui.label(if self.before { trf("TapeRoom is already here. This replaces it with version {}.", &[&VERSION]) } else { trf("This installs TapeRoom {} for you. No administrator rights are needed.", &[&VERSION]) });
                    ui.label(dim(self.place.dir.display().to_string()));
                    ui.add_space(8.0);
                    ui.checkbox(&mut self.desktop, tr("Shortcut on the desktop"));
                }
                (Step::Ask, true) => {
                    ui.label(tr("Remove TapeRoom from this computer?"));
                    ui.label(dim(tr("Your projects, recordings and settings stay.").into()));
                }
                (Step::Done, false) => {
                    ui.label(tr("TapeRoom is installed. You find it in the Start menu."));
                }
                (Step::Done, true) => {
                    ui.label(tr("TapeRoom was removed."));
                }
                (Step::Failed(e), _) => {
                    ui.label(RichText::new(tr("That did not work.")).font(strong(13.0)));
                    ui.label(dim(e.clone()));
                }
            }
            ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let wide = |t: &str| Button::new(RichText::new(t).font(strong(12.5))).min_size(vec2(96.0, 28.0));
                        let done = matches!(self.step, Step::Done);
                        if !done || self.remove {
                            close = ui.add(wide(if done { tr("Close") } else { tr("Cancel") })).clicked();
                        } else {
                            close = ui.add(wide(tr("Close"))).clicked();
                            if ui.add(wide(tr("Open TapeRoom"))).clicked() {
                                match start(&self.place, None) {
                                    Ok(()) => close = true,
                                    Err(e) => self.step = Step::Failed(format!("{e:#}")),
                                }
                            }
                        }
                        let text = match (&self.step, self.remove) {
                            (Step::Done, _) => return,
                            (Step::Failed(_), _) => tr("Try again"),
                            (_, true) => tr("Remove"),
                            (_, false) => tr("Install"),
                        };
                        if ui.add(wide(text)).clicked() {
                            self.act();
                        }
                    });
                });
            });
        });
        if close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn act(&mut self) {
        // The program that takes itself away is running, of course.
        let result = if !self.place.is_here() && self.place.running() {
            Err(tr("TapeRoom is open. Close it first.").to_string())
        } else if self.remove {
            self.place.uninstall().map_err(|e| format!("{e:#}"))
        } else {
            std::env::current_exe().map_err(Into::into).and_then(|exe| self.place.install(&exe, Some(self.desktop))).map_err(|e| format!("{e:#}"))
        };
        self.step = result.map_or_else(Step::Failed, |()| Step::Done);
    }
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}
