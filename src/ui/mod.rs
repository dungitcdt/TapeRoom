//! The interface. `App` holds what is only about the screen; the project and
//! everything that acts on it live in `Session`.

mod dialogs;
mod mixer;
pub mod theme;
mod timeline;
mod widgets;

use crate::i18n::{tr, trf};
use crate::model::{Input, Project};
use crate::session::*;
use eframe::egui::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::Theme;
use widgets::*;

/// What to do after the user decided about unsaved changes.
#[derive(Clone, Copy, PartialEq)]
enum Pending {
    New,
    Open,
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Settings,
    Plugins(Chain),
    LinkApp,
    Export,
    Confirm(Pending),
}

pub struct App {
    session: Session,
    theme: Theme,
    themes: Vec<Theme>,
    view: timeline::View,
    meters: Meters,
    dialog: Option<Dialog>,
    show_mixer: bool,
    show_video: bool,
    frame: Option<(TextureHandle, f64)>,
    asked_frame: Option<f64>,
    content_height: f32,
    loop_anchor: Option<f64>,
    toasts: Vec<(String, Instant)>,
    asio_drivers: Vec<String>,
    wasapi_devices: (Vec<String>, Vec<String>),
    apps: Vec<crate::applink::App>,
    search: String,
    focus_search: bool,
    depth: Depth,
    title: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let window = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as *mut std::ffi::c_void,
            _ => std::ptr::null_mut(),
        };
        // Segoe UI covers Vietnamese and matches the rest of Windows.
        if let Some(root) = std::env::var_os("SystemRoot")
            && let Ok(data) = std::fs::read(PathBuf::from(root).join("Fonts/segoeui.ttf"))
        {
            let mut fonts = FontDefinitions::default();
            fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(data)));
            fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "segoe".into());
            cc.egui_ctx.set_fonts(fonts);
        }
        let mut app = Self::with(&cc.egui_ctx, window);
        app.session.open_audio();
        if let Some(path) = open {
            app.session.open(path);
        }
        app
    }

    fn with(ctx: &Context, window: *mut std::ffi::c_void) -> Self {
        let wake = ctx.clone();
        let mut app = App {
            session: Session::new(window, Arc::new(move || wake.request_repaint())),
            theme: Theme::default(),
            themes: vec![],
            view: timeline::View::default(),
            meters: Meters::default(),
            dialog: None,
            show_mixer: true,
            show_video: true,
            frame: None,
            asked_frame: None,
            content_height: 0.0,
            loop_anchor: None,
            toasts: vec![],
            asio_drivers: vec![],
            wasapi_devices: Default::default(),
            apps: vec![],
            search: String::new(),
            focus_search: false,
            depth: Depth::Int24,
            title: String::new(),
        };
        app.load_custom(ctx);
        app
    }

    /// Inputs a track can use, with their names.
    fn input_choices(&self) -> Vec<(Input, String)> {
        let names = self.session.audio.as_ref().map(|a| a.input_names.clone()).unwrap_or_default();
        let mut list = vec![(Input::None, Input::None.label())];
        list.extend(names.iter().enumerate().map(|(i, n)| (Input::Mono(i), format!("{} ({})", Input::Mono(i).label(), n.trim()))));
        list.extend((0..names.len().saturating_sub(1)).step_by(2).map(|i| (Input::Stereo(i), format!("{} {}", Input::Stereo(i).label(), tr("stereo")))));
        list.push((Input::App, Input::App.label()));
        list
    }

    // ---- Commands ----

    fn request(&mut self, next: Pending) {
        if self.session.unsaved() {
            self.dialog = Some(Dialog::Confirm(next));
        } else {
            self.proceed(next);
        }
    }

    fn proceed(&mut self, next: Pending) {
        self.dialog = None;
        match next {
            Pending::New => self.session.replace_project(Project::default(), None),
            Pending::Open => {
                if let Some(path) = rfd::FileDialog::new().add_filter("TapeRoom", &["taperoom"]).pick_file() {
                    self.session.open(path);
                }
            }
            Pending::Quit => self.session.shut_down(),
        }
        let snap = self.view.snap;
        self.view = timeline::View::default();
        self.view.snap = snap;
        self.frame = None;
    }

    /// Returns true once the project is on disk.
    fn save(&mut self, ask: bool) -> bool {
        // A take in progress would otherwise be missing from the file.
        if self.session.recording.is_some() {
            self.session.messages.push(tr("Stop recording before saving.").into());
            return false;
        }
        let path = match (&self.session.path, ask) {
            (Some(p), false) => Some(p.clone()),
            _ => rfd::FileDialog::new().add_filter("TapeRoom", &["taperoom"]).set_file_name(format!("{}.taperoom", self.project_name())).save_file(),
        };
        path.is_some_and(|p| self.session.save(p))
    }

    fn import(&mut self) {
        let all: Vec<&str> = AUDIO_TYPES.iter().chain(&VIDEO_TYPES).copied().collect();
        let files = rfd::FileDialog::new()
            .add_filter(tr("Audio and video"), &all)
            .add_filter(tr("Audio"), &AUDIO_TYPES)
            .add_filter(tr("Video"), &VIDEO_TYPES)
            .pick_files();
        let at = self.session.position();
        for f in files.unwrap_or_default() {
            self.session.import(f, at);
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let ctrl = Modifiers::COMMAND;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if hit(ctrl | Modifiers::SHIFT, Key::S) {
            self.save(true);
        }
        if hit(ctrl, Key::S) {
            self.save(false);
        }
        if hit(ctrl, Key::O) {
            self.request(Pending::Open);
        }
        if hit(ctrl, Key::N) {
            self.request(Pending::New);
        }
        if hit(ctrl, Key::I) {
            self.import();
        }
        // The rest would interfere with typing.
        if ctx.egui_wants_keyboard_input() || self.dialog.is_some() {
            return;
        }
        if hit(ctrl | Modifiers::SHIFT, Key::Z) || hit(ctrl, Key::Y) {
            self.session.redo();
        }
        if hit(ctrl, Key::Z) {
            self.session.undo();
        }
        if hit(ctrl, Key::D) {
            self.view.clip.is_some().then(|| self.duplicate_clip());
        }
        let none = Modifiers::NONE;
        if hit(none, Key::Space) {
            self.session.toggle_play();
        }
        if hit(none, Key::R) {
            self.session.toggle_record();
        }
        if hit(none, Key::Home) {
            self.session.seek(0.0);
            self.view.left = 0.0;
        }
        if hit(none, Key::S) {
            self.split();
        }
        if hit(none, Key::Delete) || hit(none, Key::Backspace) {
            self.delete_clip();
        }
        if hit(none, Key::L) {
            self.session.project.looping ^= true;
        }
        if hit(none, Key::Plus) || hit(none, Key::Equals) {
            self.view.zoom_by(1.4, 0.5);
        }
        if hit(none, Key::Minus) {
            self.view.zoom_by(1.0 / 1.4, 0.5);
        }
        if hit(none, Key::F) {
            self.view.fit(self.session.project.end());
        }
    }

    // ---- Panels ----

    fn menus(&mut self, ui: &mut Ui) {
        let item = |ui: &mut Ui, enabled: bool, text: &str, keys: &str| ui.add_enabled(enabled, Button::new(text).shortcut_text(keys)).clicked();
        MenuBar::new().ui(ui, |ui| {
            ui.menu_button(tr("File"), |ui| {
                if item(ui, true, tr("New project"), "Ctrl+N") {
                    self.request(Pending::New);
                }
                if item(ui, true, tr("Open..."), "Ctrl+O") {
                    self.request(Pending::Open);
                }
                if item(ui, true, tr("Save"), "Ctrl+S") {
                    self.save(false);
                }
                if item(ui, true, tr("Save as..."), "Ctrl+Shift+S") {
                    self.save(true);
                }
                ui.separator();
                if item(ui, true, tr("Import audio or video..."), "Ctrl+I") {
                    self.import();
                }
                if item(ui, true, tr("Export..."), "") {
                    self.dialog = Some(Dialog::Export);
                }
                ui.separator();
                if item(ui, true, tr("Exit"), "") {
                    self.request(Pending::Quit);
                }
            });
            ui.menu_button(tr("Edit"), |ui| {
                if item(ui, self.session.can_undo(), tr("Undo"), "Ctrl+Z") {
                    self.session.undo();
                }
                if item(ui, self.session.can_redo(), tr("Redo"), "Ctrl+Y") {
                    self.session.redo();
                }
                ui.separator();
                if item(ui, true, tr("Split at playhead"), "S") {
                    self.split();
                }
                let clip = self.view.clip.is_some();
                if item(ui, clip, tr("Duplicate"), "Ctrl+D") {
                    self.duplicate_clip();
                }
                if item(ui, clip, tr("Delete clip"), "Delete") {
                    self.delete_clip();
                }
            });
            ui.menu_button(tr("Track"), |ui| {
                if item(ui, true, tr("Add track"), "") {
                    self.session.project.add_track();
                }
                if item(ui, true, tr("App audio..."), "") {
                    self.open_link();
                }
                if let Some(id) = self.view.track
                    && item(ui, true, tr("Add effect..."), "")
                {
                    self.browse_plugins(Chain::Track(id));
                }
            });
            ui.menu_button(tr("View"), |ui| {
                ui.checkbox(&mut self.show_mixer, tr("Mixer"));
                ui.checkbox(&mut self.show_video, tr("Video preview"));
                ui.checkbox(&mut self.view.follow, tr("Follow the playhead"));
                ui.separator();
                if item(ui, true, tr("Zoom in"), "+") {
                    self.view.zoom_by(1.4, 0.5);
                }
                if item(ui, true, tr("Zoom out"), "-") {
                    self.view.zoom_by(1.0 / 1.4, 0.5);
                }
                if item(ui, true, tr("Show everything"), "F") {
                    self.view.fit(self.session.project.end());
                }
            });
            if ui.button(tr("Settings")).clicked() {
                self.open_settings();
            }
        });
    }

    fn transport(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let playing = self.session.playing();
        let recording = self.session.recording.is_some();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if icon_button(ui, &theme, Icon::Start, None, tr("Back to start (Home)")) {
                self.session.seek(0.0);
                self.view.left = 0.0;
            }
            if icon_button(ui, &theme, Icon::Stop, None, tr("Stop (Space)")) {
                // A second press rewinds.
                if playing { self.session.stop() } else { self.session.seek(0.0) }
            }
            if icon_button(ui, &theme, Icon::Play, playing.then_some(*theme.play), tr("Play (Space)")) && !playing {
                self.session.play();
            }
            if icon_button(ui, &theme, Icon::Record, recording.then_some(*theme.record), tr("Record (R)")) {
                self.session.toggle_record();
            }
            let looping = self.session.project.looping;
            if icon_button(ui, &theme, Icon::Loop, looping.then_some(*theme.accent), tr("Loop (L)")) {
                self.session.project.looping = !looping;
            }
            let click = self.session.project.metronome;
            if icon_button(ui, &theme, Icon::Metronome, click.then_some(*theme.accent), tr("Metronome")) {
                self.session.project.metronome = !click;
            }
            ui.add_space(10.0);
            let t = self.session.position();
            let project = &mut self.session.project;
            let beats = t * project.bpm / 60.0 + 1e-6;
            let bar = project.beats_per_bar as f64;
            let place = format!("{}.{}", (beats / bar) as i64 + 1, (beats % bar) as i64 + 1);
            Frame::new().fill(*theme.background).corner_radius(theme.corner()).inner_margin(Margin::symmetric(12, 4)).show(ui, |ui| {
                ui.add_sized(vec2(104.0, 24.0), Label::new(RichText::new(clock(t)).monospace().size(19.0)));
                ui.add_sized(vec2(52.0, 24.0), Label::new(RichText::new(place).monospace().size(15.0).color(*theme.text_dim)))
                    .on_hover_text(tr("Bar and beat"));
            });
            ui.add_space(10.0);
            ui.add(DragValue::new(&mut project.bpm).range(20.0..=300.0).speed(0.2).max_decimals(2).suffix(" BPM")).on_hover_text(tr("Tempo"));
            ui.add(DragValue::new(&mut project.beats_per_bar).range(1..=16).speed(0.05).suffix("/4")).on_hover_text(tr("Beats per bar"));
            ui.checkbox(&mut project.count_in, tr("Count-in")).on_hover_text(tr("One bar of clicks before recording"));
            ui.checkbox(&mut self.view.snap, tr("Snap")).on_hover_text(tr("Edits stick to the grid. Hold Alt to move freely."));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.device_status(ui, &theme);
                self.meters.show(ui, &theme, mixer::MASTER, vec2(130.0, 14.0));
                if self.session.importing() {
                    ui.spinner().on_hover_text(tr("Loading files"));
                }
            });
        });
    }

    fn device_status(&mut self, ui: &mut Ui, theme: &Theme) {
        let r = match &self.session.audio {
            Some(a) => {
                let load = self.session.shared.load.load(std::sync::atomic::Ordering::Relaxed) / 10;
                let kind = match self.session.config.audio.backend {
                    crate::audio::Backend::Asio => "ASIO",
                    crate::audio::Backend::Wasapi => "WASAPI",
                };
                let text = format!("{kind}  {} kHz  {load}%", a.rate as f64 / 1000.0);
                ui.button(text).on_hover_text(tr("Audio device and processing load. Click for settings."))
            }
            None => ui.button(RichText::new(tr("No audio device")).color(*theme.record)),
        };
        if r.clicked() {
            self.open_settings();
        }
    }

    fn video_window(&mut self, ctx: &Context) {
        let Some(video) = &self.session.video else {
            self.frame = None;
            return;
        };
        if let Some(e) = video.take_error() {
            self.session.messages.push(e);
        }
        let start = self.session.project.video.as_ref().map_or(0.0, |v| v.start);
        let t = self.session.position() - start;
        if self.show_video && self.asked_frame != Some(t) {
            self.asked_frame = Some(t);
            video.request(t);
        }
        if let Some(f) = video.take_frame() {
            let image = ColorImage::from_rgba_unmultiplied([f.width, f.height], &f.rgba);
            match &mut self.frame {
                Some((texture, time)) => {
                    texture.set(image, TextureOptions::LINEAR);
                    *time = f.time;
                }
                None => self.frame = Some((ctx.load_texture("video", image, TextureOptions::LINEAR), f.time)),
            }
        }
        let mut open = self.show_video;
        let area = ctx.content_rect();
        Window::new(tr("Video"))
            .id(Id::unique("video window"))
            .open(&mut open)
            .collapsible(false)
            .default_size(vec2(420.0, 250.0))
            .default_pos(area.right_top() + vec2(-450.0, 130.0))
            .show(ctx, |ui| {
                let space = ui.available_size().max(vec2(160.0, 90.0));
                let (rect, _) = ui.allocate_exact_size(space, Sense::hover());
                ui.painter().rect_filled(rect, 0, Color32::BLACK);
                if let Some((texture, _)) = &self.frame {
                    let size = texture.resolution_vec2();
                    let fit = size * (space.x / size.x).min(space.y / size.y);
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    ui.painter().image(texture.id(), Rect::from_center_size(rect.center(), fit), uv, Color32::WHITE);
                }
            });
        self.show_video = open;
    }

    fn show_toasts(&mut self, ctx: &Context) {
        let now = Instant::now();
        for m in self.session.messages.drain(..) {
            self.toasts.retain(|(t, _)| *t != m);
            self.toasts.push((m, now));
        }
        // Longer messages stay for longer.
        self.toasts.retain(|(t, at)| at.elapsed() < Duration::from_millis(4000 + 60 * t.chars().count() as u64));
        if self.toasts.is_empty() {
            return;
        }
        let mut close = None;
        Area::new(Id::unique("toasts")).order(Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0)).show(ctx, |ui| {
            for (i, (text, _)) in self.toasts.iter().enumerate() {
                Frame::popup(ui.style()).stroke(Stroke::new(1.0, *self.theme.accent)).inner_margin(12).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.add(Label::new(text).wrap());
                        if ui.small_button(tr("Close")).clicked() {
                            close = Some(i);
                        }
                    });
                });
            }
        });
        if let Some(i) = close {
            self.toasts.remove(i);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.session.shut_down();
    }
}

impl App {
    fn draw(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.session.update();
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let master = self.session.master.clone();
        self.meters.read(mixer::MASTER, &master, dt);
        for id in self.session.project.tracks.iter().map(|t| t.id).collect::<Vec<_>>() {
            let strip = self.session.strip(id);
            self.meters.read(id, &strip, dt);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.request(Pending::Quit);
        }
        let exporting = self.session.export.is_some();
        if !exporting {
            self.shortcuts(&ctx);
            let at = self.session.position();
            for path in ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>()) {
                self.session.import(path, at);
            }
        }

        let bar = Frame::new().fill(*self.theme.panel).inner_margin(Margin::symmetric(10, 6));
        Panel::top("top").frame(bar).show(ui, |ui| {
            self.menus(ui);
            ui.add_space(4.0);
            self.transport(ui);
        });
        if self.show_mixer {
            Panel::bottom("mixer").resizable(true).default_size(290.0).size_range(230.0..=480.0).frame(bar).show(ui, |ui| self.mixer(ui));
        }
        CentralPanel::no_frame().show(ui, |ui| self.timeline(ui));
        self.video_window(&ctx);
        self.dialogs(&ctx);
        self.show_toasts(&ctx);

        // One undo step per finished gesture, not per frame of a drag.
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() {
            self.session.commit();
        }
        self.session.save_config();
        let mark = if self.session.unsaved() { "* " } else { "" };
        let title = trf("{} - TapeRoom", &[&format!("{mark}{}", self.project_name())]);
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        // Idle at a low rate: plugins, meters and devices still need attention.
        if self.session.playing() || !self.meters.silent() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }
}

/// Drives the whole interface without a window.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Clip;
    use crate::vst3_host::PluginInfo;
    use std::sync::{Mutex, MutexGuard};

    /// The language is shared by the whole program, so these tests take turns.
    static TURN: Mutex<()> = Mutex::new(());

    struct Screen {
        ctx: Context,
        app: App,
        time: f64,
        texts: Vec<(String, Rect)>,
        _turn: MutexGuard<'static, ()>,
    }

    impl Screen {
        fn new() -> Self {
            let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            crate::i18n::set_language("en");
            let ctx = Context::default();
            let app = App::with(&ctx, std::ptr::null_mut());
            Screen { ctx, app, time: 0.0, texts: vec![], _turn: turn }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1360.0, 820.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.draw(ui));
            out.textures_delta.clear();
            self.texts.clear();
            for s in &out.shapes {
                collect(&s.shape, &mut self.texts);
            }
        }

        fn find(&self, text: &str) -> Pos2 {
            let hit = self.texts.iter().find(|(t, _)| t == text);
            hit.unwrap_or_else(|| panic!("{text:?} is not on screen: {:?}", self.texts)).1.center()
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }

        fn click(&mut self, text: &str) {
            let pos = self.find(text);
            self.frame(vec![Event::PointerMoved(pos)]);
            self.button(pos, true);
            self.button(pos, false);
            self.frame(vec![]);
        }

        fn drag(&mut self, from: Pos2, by: Vec2) {
            self.frame(vec![Event::PointerMoved(from)]);
            self.button(from, true);
            for i in 1..=10 {
                self.frame(vec![Event::PointerMoved(from + by * (i as f32 / 10.0))]);
            }
            self.button(from + by, false);
            self.frame(vec![]);
        }

        fn key(&mut self, key: Key, modifiers: Modifiers) {
            for pressed in [true, false] {
                self.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
            }
        }

        fn clips(&self, track: usize) -> &[Clip] {
            &self.app.session.project.tracks[track].clips
        }
    }

    fn collect(shape: &Shape, texts: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Text(t) => texts.push((t.galley.text().to_string(), t.visual_bounding_rect())),
            Shape::Vec(v) => v.iter().for_each(|s| collect(s, texts)),
            _ => {}
        }
    }

    fn with_two_tracks() -> Screen {
        let mut s = Screen::new();
        let mut p = Project::default();
        p.tracks.clear();
        p.add_track();
        p.add_track();
        let id = p.new_id();
        p.tracks[0].clips.push(Clip {
            id,
            name: "take".into(),
            source: "missing.wav".into(),
            start: 1.0,
            offset: 0.0,
            len: 4.0,
            fade_in: 0.0,
            fade_out: 0.0,
            gain_db: 0.0,
        });
        s.app.session.replace_project(p, None);
        s.app.view.zoom = 60.0;
        s.frame(vec![]);
        s.frame(vec![]);
        s
    }

    #[test]
    fn every_screen_draws_in_every_theme_and_language() {
        let mut s = with_two_tracks();
        s.app.session.catalog = vec![PluginInfo { path: "a.vst3".into(), cid: String::new(), name: "Tuner".into(), vendor: "Maker".into(), category: "Fx|Pitch".into() }];
        for (language, theme) in [("en", 0), ("vi", 1), ("en", 2)] {
            crate::i18n::set_language(language);
            s.app.theme = s.app.themes[theme].clone();
            s.app.theme.apply(&s.ctx);
            for dialog in [Dialog::Settings, Dialog::Plugins(Chain::Master), Dialog::LinkApp, Dialog::Export, Dialog::Confirm(Pending::New)] {
                s.app.dialog = Some(dialog);
                (0..3).for_each(|_| s.frame(vec![]));
                match dialog {
                    Dialog::Settings => s.find(if language == "vi" { "Thiết bị âm thanh" } else { "Audio device" }),
                    Dialog::Plugins(_) => s.find("Tuner"),
                    _ => Pos2::ZERO,
                };
            }
        }
        crate::i18n::set_language("en");
    }

    #[test]
    fn mixer_keeps_its_height() {
        let mut s = with_two_tracks();
        let before = s.find("Master");
        (0..60).for_each(|_| s.frame(vec![]));
        assert_eq!(s.find("Master"), before);
    }

    #[test]
    fn clips_can_be_moved_split_deleted_and_restored() {
        let mut s = with_two_tracks();
        // Two seconds later and one track down, as a single undo step.
        let at = s.find("take");
        s.drag(at, vec2(120.0, 97.0));
        assert!(s.clips(0).is_empty());
        assert_eq!(s.clips(1)[0].start, 3.0);
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.clips(0)[0].start, 1.0);
        s.key(Key::Y, Modifiers::COMMAND);
        assert_eq!(s.clips(1)[0].start, 3.0);

        s.app.session.seek(5.0);
        s.key(Key::S, Modifiers::NONE);
        assert_eq!(s.clips(1).iter().map(|c| (c.start, c.len)).collect::<Vec<_>>(), [(3.0, 2.0), (5.0, 2.0)]);
        s.app.view.clip = Some(s.clips(1)[0].id);
        s.key(Key::Delete, Modifiers::NONE);
        assert_eq!(s.clips(1).len(), 1);
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.clips(1).len(), 2);
    }

    #[test]
    fn unsaved_work_is_not_thrown_away() {
        let mut s = with_two_tracks();
        s.click("Add track");
        assert_eq!(s.app.session.project.tracks.len(), 3);
        s.click("File");
        s.click("New project");
        assert!(s.app.dialog == Some(Dialog::Confirm(Pending::New)));
        s.frame(vec![]);
        s.click("Cancel");
        assert_eq!(s.app.session.project.tracks.len(), 3);
    }
}
