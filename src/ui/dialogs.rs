//! Settings, the effect browser, app audio, export, and confirmations.

use super::settings::Page;
use super::theme::{self, Theme};
use super::widgets::tool_window;
use super::{App, Dialog, Pending, Naming};
use crate::applink::{self, LinkState};
use crate::asio;
use crate::audio::{self, Backend};
use crate::i18n::{self, tr, trf};
use crate::session::{Chain, Depth, Format, config_dir};
use eframe::egui::*;
use std::path::Path;

pub fn open_in_windows(target: impl AsRef<std::ffi::OsStr>) {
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
        if dialog == Dialog::Settings {
            self.settings(ctx);
            return;
        }
        let mut open = true;
        let title = match dialog {
            Dialog::Settings => tr("Settings"),
            Dialog::Plugins(_) => tr("Add effect"),
            Dialog::LinkApp => tr("App audio"),
            Dialog::Export => tr("Export"),
            Dialog::Silence => tr("Cut silence"),
            Dialog::Harmony => tr("Harmonies"),
            Dialog::Split => tr("Separate the voice"),
            Dialog::Store => tr("Plugin store"),
            Dialog::Master => tr("Master the mix"),
            Dialog::Recover => tr("Unsaved work was found"),
            Dialog::Confirm(_) => tr("Unsaved changes"),
            Dialog::Name(Naming::Preset(_)) => tr("Save preset"),
            Dialog::Name(Naming::Chain(_)) => tr("Save effect chain"),
            Dialog::Name(Naming::Template) => tr("Save as template"),
        };
        let theme = self.theme.clone();
        let id = Id::unique("dialog").with(std::mem::discriminant(&dialog));
        let window = Window::new("").resizable(matches!(dialog, Dialog::Plugins(_))).default_size(vec2(480.0, 520.0)).pivot(Align2::CENTER_CENTER).default_pos(ctx.content_rect().center());
        tool_window(ctx, &theme, window, id, title, &mut open, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            match dialog {
                Dialog::Settings => {}
                Dialog::Plugins(chain) => self.plugin_browser(ui, chain),
                Dialog::LinkApp => {
                    ui.set_width(460.0);
                    self.link_page(ui);
                },
                Dialog::Export => self.export_dialog(ui),
                Dialog::Silence => self.silence_dialog(ui),
                Dialog::Harmony => self.harmony_dialog(ui),
                Dialog::Split => self.split_dialog(ui, &theme),
                Dialog::Store => self.store_dialog(ui, &theme),
                Dialog::Master => self.master_dialog(ui, &theme),
                Dialog::Recover => self.recover_dialog(ui),
                Dialog::Confirm(next) => self.confirm(ui, next),
                Dialog::Name(what) => self.name_dialog(ui, what),
            }
        });
        if (!open || ctx.input(|i| i.key_pressed(Key::Escape))) && self.dialog == Some(dialog) {
            self.dialog = None;
        }
    }

    pub fn open_settings(&mut self) {
        self.asio_drivers = asio::drivers().into_iter().map(|d| d.name).collect();
        self.wasapi_devices = audio::wasapi_devices();
        self.page = Page::Overview;
        self.dialog = Some(Dialog::Settings);
    }

    pub fn audio_page(&mut self, ui: &mut Ui) {
        let mut cfg = self.session.config.audio.clone();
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

    }

    pub fn export_theme(&mut self) {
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
            let r = super::widgets::search_field(ui, &self.theme, &mut self.search, tr("Search by name, maker or type"), 280.0);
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
            self.add_effect(chain, &super::mixer::Pick::Vst(p.clone()), None);
        }
    }

    pub fn open_link(&mut self) {
        self.apps = applink::apps();
        self.dialog = Some(Dialog::LinkApp);
    }

    pub fn link_page(&mut self, ui: &mut Ui) {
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
                LinkState::Blocked => {
                    let (what, help) = link.advice();
                    ui.colored_label(*self.theme.record, what);
                    ui.label(help)
                }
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
        ui.label(tr("Saves the whole mix as a stereo file."));
        let video = self.session.project.video.is_some();
        let timed = self.session.project.lyrics.iter().any(|l| l.time.is_some());
        let o = &mut self.export;
        if !video && o.format == Format::Mp4 {
            o.format = Format::Wav(Depth::Int24);
        }
        let wide = |ui: &mut Ui| ui.set_min_height(24.0);
        ui.horizontal(|ui| {
            wide(ui);
            ui.label(tr("Format"));
            for (name, format) in [("WAV", Format::Wav(Depth::Int24)), ("FLAC", Format::Flac(Depth::Int24)), ("MP3", Format::Mp3(320)), (tr("Video"), Format::Mp4)] {
                if format == Format::Mp4 && !video {
                    continue;
                }
                let on = o.format.extension() == format.extension();
                if ui.selectable_label(on, name).clicked() && !on {
                    o.format = format;
                    o.stems &= format != Format::Mp4;
                }
            }
        });
        ui.horizontal(|ui| {
            wide(ui);
            ui.label(tr("Quality"));
            let f = &mut o.format;
            match f {
                Format::Mp4 => {
                    ui.label(if o.lyrics && timed { tr("The pictures are encoded again (H.264), the sound becomes the mix (AAC)") } else { tr("The pictures stay as they are, the sound becomes the mix (AAC)") });
                }
                Format::Wav(_) => {
                    ui.selectable_value(f, Format::Wav(Depth::Int16), "16-bit");
                    ui.selectable_value(f, Format::Wav(Depth::Int24), "24-bit");
                    ui.selectable_value(f, Format::Wav(Depth::Float32), "32-bit float");
                }
                Format::Flac(_) => {
                    ui.selectable_value(f, Format::Flac(Depth::Int16), "16-bit");
                    ui.selectable_value(f, Format::Flac(Depth::Int24), "24-bit");
                }
                Format::Mp3(_) => {
                    for kbps in [128, 192, 256, 320] {
                        ui.selectable_value(f, Format::Mp3(kbps), format!("{kbps} kbps"));
                    }
                }
            }
        });
        if o.format == Format::Mp4 {
            let mut on = o.lyrics && timed;
            if ui.add_enabled(timed, Checkbox::new(&mut on, tr("Write the lyrics on the pictures"))).on_disabled_hover_text(tr("The lyrics need their times first. Press F6.")).changed() {
                o.lyrics = on;
            }
        }
        ui.add_enabled(o.format != Format::Mp4, Checkbox::new(&mut o.stems, tr("Every track in a file of its own"))).on_hover_text(tr("With the effects of the track, but without those of the master"));
        ui.add_enabled_ui(!o.stems, |ui| {
            ui.horizontal(|ui| {
                wide(ui);
                ui.label(tr("Loudness"));
                let text = |l: Option<f32>| match l {
                    None => tr("As mixed").to_string(),
                    Some(v) if v == -14.0 => format!("-14 LUFS ({})", "YouTube, Spotify"),
                    Some(v) if v == -16.0 => format!("-16 LUFS ({})", "Apple Music, podcast"),
                    Some(v) => format!("{v} LUFS"),
                };
                ComboBox::from_id_salt("loudness").width(210.0).selected_text(text(o.loudness)).show_ui(ui, |ui| {
                    for l in [None, Some(-23.0), Some(-16.0), Some(-14.0), Some(-11.0), Some(-9.0)] {
                        ui.selectable_value(&mut o.loudness, l, text(l));
                    }
                });
            }).response.on_hover_text(tr("Brings the finished mix to this loudness. A limiter keeps its peaks below -1 dB."));
        });
        ui.label(trf("Sample rate: {} Hz"
, &[&self.session.rate()]));
        if ui.button(tr("Choose file and export...")).clicked() {
            let (end, name) = (o.format.extension(), self.project_name());
            let file = rfd::FileDialog::new().add_filter(end.to_uppercase(), &[end]).set_file_name(format!("{name}.{end}")).save_file();
            if let Some(path) = file {
                self.dialog = None;
                self.session.start_export(path, self.export);
            }
        }
    }

    pub fn ask_name(&mut self, what: Naming) {
        self.naming = if what == Naming::Template { self.project_name() } else { String::new() };
        self.dialog = Some(Dialog::Name(what));
        self.focus_search = true;
    }

    fn name_dialog(&mut self, ui: &mut Ui, what: Naming) {
        ui.set_width(340.0);
        if what == Naming::Template {
            ui.label(tr("Keeps the tracks, effects and mixer, without the recordings. You find it on the start screen."));
        }
        let r = ui.add(TextEdit::singleline(&mut self.naming).hint_text(tr("Name")).desired_width(f32::INFINITY));
        if std::mem::take(&mut self.focus_search) {
            r.request_focus();
        }
        let name = self.naming.trim().to_string();
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let save = ui.add_enabled(!name.is_empty(), Button::new(tr("Save"))).clicked();
        if name.is_empty() || !save && !enter {
            return;
        }
        self.dialog = None;
        match what {
            Naming::Preset(uid) => {
                if let Some(slot) = self.session.slot_now(uid) {
                    self.presets.keep(false, &name, vec![slot]);
                }
            }
            Naming::Chain(chain) => {
                let uids: Vec<u64> = self.session.chain_mut(chain).map(|c| c.iter().map(|s| s.uid).collect()).unwrap_or_default();
                let slots = uids.into_iter().filter_map(|u| self.session.slot_now(u)).collect();
                self.presets.keep(true, &name, slots);
            }
            Naming::Template => {
                if let Err(e) = crate::presets::save_template(&name, self.session.snapshot()) {
                    self.session.messages.push(format!("{e:#}"));
                }
            }
        }
    }

    fn recover_dialog(
&mut self, ui: &mut Ui) {
        ui.set_width(460.0);
        ui.label(tr("TapeRoom did not end properly last time. This work was not saved:"));
        let (mut open, mut discard) = (None, None);
        for (i, left) in self.leftovers.iter().enumerate() {
            let name = left.copy.path.as_deref().and_then(Path::file_stem).map_or(tr("Untitled").into(), |n| n.to_string_lossy().into_owned());
            ui.horizontal(|ui| {
                ui.set_min_height(28.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.strong(name);
                    let age = left.when.elapsed().unwrap_or_default();
                    ui.weak(format!("{}, {}", super::start::age_text(age), trf("{} tracks", &[&left.copy.project.tracks.len()])));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(tr("Discard")).clicked() {
                        discard = Some(i);
                    }
                    if ui.button(RichText::new(tr("Recover")).strong()).clicked() {
                        open = Some(i);
                    }
                });
            });
        }
        if let Some(i) = discard {
            self.leftovers.remove(i).remove();
            if self.leftovers.is_empty() {
                self.dialog = None;
            }
        }
        if let Some(i) = open {
            let left = self.leftovers.remove(i);
            self.session.restore(&left);
            self.project_changed();
            self.dialog = None;
        }
    }

    fn export_progress
(&self, ctx: &Context) {
        Modal::new(Id::unique("exporting")).show(ctx, |ui| {
            ui.set_width(320.0);
            let mastering = self.session.export.as_ref().is_some_and(|e| e.is_mastering());
            ui.heading(if mastering { tr("Listening to the mix...") } else { tr("Exporting...") });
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
