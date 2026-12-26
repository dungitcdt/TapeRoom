//! Settings, the effect browser, app audio, export, and confirmations.

use super::theme::{self, Theme};
use super::{App, Dialog, Pending};
use crate::applink::{self, LinkState};
use crate::asio;
use crate::audio::{self, Backend};
use crate::i18n::{self, tr, trf};
use crate::session::{Chain, Depth, config_dir};
use eframe::egui::*;
use std::path::Path;

fn open_in_windows(target: impl AsRef<std::ffi::OsStr>) {
    if let Err(e) = std::process::Command::new("explorer.exe").arg(target).spawn() {
        eprintln!("cannot open explorer: {e}");
    }
}

impl App {
    pub fn dialogs(&mut self, ctx: &Context) {
        if self.session.export.is_some() {
            self.export_progress(ctx);
            return;
        }
        let Some(dialog) = self.dialog else { return };
        let mut open = true;
        let title = match dialog {
            Dialog::Settings => tr("Settings"),
            Dialog::Plugins(_) => tr("Add effect"),
            Dialog::LinkApp => tr("App audio"),
            Dialog::Export => tr("Export"),
            Dialog::Confirm(_) => tr("Unsaved changes"),
        };
        let window = Window::new(title)
            .id(Id::unique("dialog").with(std::mem::discriminant(&dialog)))
            .open(&mut open)
            .collapsible(false)
            .resizable(matches!(dialog, Dialog::Plugins(_)))
            .default_size(vec2(480.0, 520.0))
            .pivot(Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center());
        window.show(ctx, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            match dialog {
                Dialog::Settings => self.settings(ui),
                Dialog::Plugins(chain) => self.plugin_browser(ui, chain),
                Dialog::LinkApp => self.link_dialog(ui),
                Dialog::Export => self.export_dialog(ui),
                Dialog::Confirm(next) => self.confirm(ui, next),
            }
        });
        if (!open || ctx.input(|i| i.key_pressed(Key::Escape))) && self.dialog == Some(dialog) {
            self.dialog = None;
        }
    }

    pub fn open_settings(&mut self) {
        self.asio_drivers = asio::drivers().into_iter().map(|d| d.name).collect();
        self.wasapi_devices = audio::wasapi_devices();
        self.dialog = Some(Dialog::Settings);
    }

    fn settings(&mut self, ui: &mut Ui) {
        ui.set_min_width(460.0);
        let mut cfg = self.session.config.audio.clone();
        ui.heading(tr("Audio device"));
        Grid::new("audio").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
            ui.label(tr("Driver type"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut cfg.backend, Backend::Asio, "ASIO");
                ui.selectable_value(&mut cfg.backend, Backend::Wasapi, "Windows (WASAPI)");
            });
            ui.end_row();
            let default = tr("Windows default");
            let pick = |ui: &mut Ui, id: &str, value: &mut String, list: &[String], allow_default: bool| {
                let shown = if value.is_empty() { if allow_default { default } else { "-" } } else { value.as_str() };
                ComboBox::from_id_salt(id).width(290.0).truncate().selected_text(shown.to_string()).show_ui(ui, |ui| {
                    if allow_default {
                        ui.selectable_value(value, String::new(), default);
                    }
                    for d in list {
                        ui.selectable_value(value, d.clone(), d);
                    }
                });
            };
            match cfg.backend {
                Backend::Asio => {
                    if cfg.asio_driver.is_empty() {
                        cfg.asio_driver = self.asio_drivers.first().cloned().unwrap_or_default();
                    }
                    ui.label(tr("ASIO driver"));
                    if self.asio_drivers.is_empty() {
                        ui.label(tr("No ASIO driver is installed."));
                    } else {
                        pick(ui, "asio", &mut cfg.asio_driver, &self.asio_drivers, false);
                    }
                    ui.end_row();
                    if let Some(a) = &self.session.audio {
                        if !a.rates.is_empty() {
                            ui.label(tr("Sample rate"));
                            ComboBox::from_id_salt("rate").selected_text(format!("{} Hz", a.rate)).show_ui(ui, |ui| {
                                for r in &a.rates {
                                    ui.selectable_value(&mut cfg.rate, *r, format!("{r} Hz"));
                                }
                            });
                            ui.end_row();
                        }
                        if a.output_names.len() > 2 {
                            ui.label(tr("Output pair"));
                            let name = |i: usize| a.output_names[i..].iter().take(2).cloned().collect::<Vec<_>>().join(" + ");
                            let now = cfg.out_first.min(a.output_names.len() - 1);
                            ComboBox::from_id_salt("pair").width(290.0).selected_text(name(now)).show_ui(ui, |ui| {
                                for i in (0..a.output_names.len()).step_by(2) {
                                    ui.selectable_value(&mut cfg.out_first, i, name(i));
                                }
                            });
                            ui.end_row();
                        }
                    }
                }
                Backend::Wasapi => {
                    ui.label(tr("Input"));
                    pick(ui, "in", &mut cfg.input, &self.wasapi_devices.0, true);
                    ui.end_row();
                    ui.label(tr("Output"));
                    pick(ui, "out", &mut cfg.output, &self.wasapi_devices.1, true);
                    ui.end_row();
                }
            }
            ui.label(tr("Buffer size"));
            let size = |b: u32| if b == 0 { tr("Automatic").to_string() } else { trf("{} samples", &[&b]) };
            ComboBox::from_id_salt("buffer").selected_text(size(cfg.buffer)).show_ui(ui, |ui| {
                for b in [0, 64, 128, 256, 512, 1024, 2048] {
                    ui.selectable_value(&mut cfg.buffer, b, size(b));
                }
            });
            ui.end_row();
        });
        match (&self.session.audio, &self.session.audio_error) {
            (Some(a), _) => {
                let ms = a.latency().iter().sum::<usize>() as f64 * 1000.0 / a.rate as f64;
                ui.label(trf("Running at {} Hz, {} samples, about {} ms from input to output.", &[&a.rate, &a.buffer, &format!("{ms:.1}")]));
            }
            (None, Some(e)) => {
                ui.colored_label(*self.theme.record, e);
            }
            _ => {}
        }
        ui.horizontal(|ui| {
            if cfg.backend == Backend::Asio && ui.button(tr("ASIO control panel")).clicked() {
                match &self.session.audio {
                    Some(a) => a.control_panel(),
                    None => self.session.messages.push(tr("The driver must be running first.").into()),
                }
            }
            if ui.button(tr("Restart audio")).clicked() {
                self.session.open_audio();
            }
        });
        if cfg != self.session.config.audio {
            if cfg.asio_driver != self.session.config.audio.asio_driver || cfg.backend != self.session.config.audio.backend {
                (cfg.rate, cfg.buffer, cfg.out_first) = (0, 0, 0);
            }
            self.session.config.audio = cfg;
            self.session.open_audio();
        }

        ui.separator();
        ui.heading(tr("Appearance"));
        Grid::new("look").num_columns(2).spacing(vec2(16.0, 8.0)).show(ui, |ui| {
            ui.label(tr("Language"));
            let languages = i18n::languages();
            let current = self.session.config.language.clone();
            let shown = languages.iter().find(|(c, _)| *c == current).map_or(current.clone(), |(_, n)| n.clone());
            ComboBox::from_id_salt("language").selected_text(shown).show_ui(ui, |ui| {
                for (code, name) in &languages {
                    if ui.selectable_label(*code == current, name).clicked() {
                        self.session.config.language = code.clone();
                        i18n::set_language(code);
                    }
                }
            });
            ui.end_row();
            ui.label(tr("Theme"));
            ComboBox::from_id_salt("theme").selected_text(&self.theme.name).show_ui(ui, |ui| {
                for t in &self.themes {
                    if ui.selectable_label(t.name == self.theme.name, &t.name).clicked() {
                        self.theme = t.clone();
                        self.session.config.theme = t.name.clone();
                        t.apply(ui.ctx());
                    }
                }
            });
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button(tr("Make a theme from this one")).on_hover_text(tr("Saves the colours to a file you can edit.")).clicked() {
                self.export_theme();
            }
            if ui.button(tr("Reload themes and languages")).clicked() {
                self.load_custom(ui.ctx());
            }
        });
    }

    fn export_theme(&mut self) {
        let dir = config_dir().join("themes");
        let mut n = 1;
        let (name, path) = loop {
            let name = format!("{} {}", tr("My theme"), n);
            let path = dir.join(format!("{name}.json"));
            if !path.exists() {
                break (name, path);
            }
            n += 1;
        };
        let theme = Theme { name, ..self.theme.clone() };
        let written = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, serde_json::to_vec_pretty(&theme).unwrap_or_default()));
        match written {
            Ok(()) => open_in_windows(&dir),
            Err(e) => self.session.messages.push(format!("{}: {e}", path.display())),
        }
    }

    /// Reads the user's theme and language files.
    pub fn load_custom(&mut self, ctx: &Context) {
        let dir = config_dir();
        let mut problems = i18n::load_user_languages(&dir.join("languages"));
        i18n::set_language(&self.session.config.language);
        let (themes, more) = theme::load_all(&dir.join("themes"));
        problems.extend(more);
        self.session.messages.extend(problems);
        self.theme = themes.iter().find(|t| t.name == self.session.config.theme).unwrap_or(&themes[0]).clone();
        self.themes = themes;
        self.theme.apply(ctx);
    }

    pub fn browse_plugins(&mut self, chain: Chain) {
        if self.session.catalog.is_empty() {
            self.session.scan_plugins();
        }
        self.search.clear();
        self.focus_search = true;
        self.dialog = Some(Dialog::Plugins(chain));
    }

    fn plugin_browser(&mut self, ui: &mut Ui, chain: Chain) {
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.search).hint_text(tr("Search by name, maker or type")).desired_width(280.0);
            let r = ui.add(field);
            if std::mem::take(&mut self.focus_search) {
                r.request_focus();
            }
            if self.session.scanning {
                ui.spinner();
                ui.label(tr("Scanning..."));
            } else if ui.button(tr("Scan again")).clicked() {
                self.session.scan_plugins();
            }
        });
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
        let found: Vec<_> = self
            .session
            .catalog
            .iter()
            .filter(|p| {
                let text = format!("{} {} {}", p.name, p.vendor, p.category).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .cloned()
            .collect();
        let mut chosen = None;
        ScrollArea::vertical().auto_shrink([false, false]).max_height(400.0).show_rows(ui, 24.0, found.len(), |ui, rows| {
            for p in &found[rows] {
                ui.horizontal(|ui| {
                    ui.set_height(24.0);
                    if ui.add_sized(vec2(260.0, 22.0), Button::new(&p.name).truncate()).clicked() {
                        chosen = Some(p.clone());
                    }
                    ui.add(Label::new(RichText::new(format!("{}  {}", p.vendor, p.category.replace('|', ", "))).weak()).truncate());
                });
            }
        });
        if found.is_empty() && !self.session.scanning {
            ui.label(tr("Nothing found. TapeRoom looks for VST3 effects in the standard VST3 folder."));
        }
        if !self.session.scan_failures.is_empty() {
            ui.collapsing(trf("{} files could not be read", &[&self.session.scan_failures.len()]), |ui| {
                for (path, e) in &self.session.scan_failures {
                    ui.label(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
                }
            });
        }
        if let Some(p) = chosen {
            self.dialog = None;
            self.session.add_plugin(chain, &p);
        }
    }

    pub fn open_link(&mut self) {
        self.apps = applink::apps();
        self.dialog = Some(Dialog::LinkApp);
    }

    fn link_dialog(&mut self, ui: &mut Ui) {
        ui.set_width(460.0);
        ui.label(tr("Choose a program, such as your browser. Its sound arrives on its own track, where you can hear it, mix it, add effects or record it."));
        ui.horizontal(|ui| {
            if ui.button(tr("Refresh list")).clicked() || self.apps.is_empty() {
                self.apps = applink::apps();
            }
            if !self.session.config.linked_app.is_empty() && ui.button(tr("Disconnect")).clicked() {
                self.session.link_app("");
            }
        });
        let mut chosen = None;
        ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
            for a in &self.apps {
                let on = self.session.config.linked_app == a.exe;
                ui.horizontal(|ui| {
                    if ui.selectable_label(on, applink::App::label(&a.exe)).clicked() {
                        chosen = Some(a.exe.clone());
                    }
                    if a.audible {
                        ui.weak(tr("uses audio"));
                    }
                });
            }
        });
        if let Some(exe) = chosen {
            self.session.link_app(&exe);
        }
        if let Some(link) = &self.session.link {
            let name = applink::App::label(&link.exe);
            match link.state() {
                LinkState::Connected => ui.colored_label(*self.theme.play, trf("Connected to {}.", &[&name])),
                LinkState::Waiting => ui.label(trf("Waiting for {} to start.", &[&name])),
                LinkState::Failed => ui.colored_label(*self.theme.record, format!("{name}: {}", link.error())),
            };
        }
        ui.separator();
        ui.strong(tr("If a video will not play, or you hear it twice"));
        ui.label(tr("ASIO takes over your sound card, so the program needs a different output to play into. In Windows sound settings, set that program's output to another device, such as your monitor, and turn that device's volume down. TapeRoom still receives the full sound."));
        if ui.button(tr("Open Windows sound settings")).clicked() {
            open_in_windows("ms-settings:apps-volume");
        }
    }

    fn export_dialog(&mut self, ui: &mut Ui) {
        ui.label(tr("Saves the whole mix as a stereo WAV file."));
        ui.horizontal(|ui| {
            ui.label(tr("Quality"));
            ui.selectable_value(&mut self.depth, Depth::Int16, "16-bit");
            ui.selectable_value(&mut self.depth, Depth::Int24, "24-bit");
            ui.selectable_value(&mut self.depth, Depth::Float32, "32-bit float");
        });
        ui.label(trf("Sample rate: {} Hz", &[&self.session.rate()]));
        if ui.button(tr("Choose file and export...")).clicked() {
            let name = self.project_name();
            let file = rfd::FileDialog::new().add_filter("WAV", &["wav"]).set_file_name(format!("{name}.wav")).save_file();
            if let Some(path) = file {
                self.dialog = None;
                self.session.start_export(path, self.depth);
            }
        }
    }

    fn export_progress(&self, ctx: &Context) {
        Modal::new(Id::unique("exporting")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(tr("Exporting..."));
            if let Some(e) = &self.session.export {
                ui.add(ProgressBar::new(e.progress()).show_percentage());
                if ui.button(tr("Cancel")).clicked() {
                    e.cancel();
                }
            }
        });
        ctx.request_repaint();
    }

    fn confirm(&mut self, ui: &mut Ui, next: Pending) {
        ui.label(tr("Save the changes to this project first?"));
        ui.horizontal(|ui| {
            if ui.button(tr("Save")).clicked() && self.save(false) {
                self.proceed(next);
            }
            if ui.button(tr("Don't save")).clicked() {
                self.proceed(next);
            }
            if ui.button(tr("Cancel")).clicked() {
                self.dialog = None;
            }
        });
    }

    pub fn project_name(&self) -> String {
        let stem = self.session.path.as_deref().and_then(Path::file_stem);
        stem.map_or(tr("Untitled").to_string(), |s| s.to_string_lossy().into_owned())
    }
}
