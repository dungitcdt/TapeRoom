//! The interface. `App` holds what is only about the screen; the project and
//! everything that acts on it live in `Session`.

mod automation;
mod backdrop;
mod dialogs;
mod effects;
mod groups;
mod hardware;
mod lyrics;
mod mixer;
mod news;
mod notes;
mod polish;
mod settings;
pub mod setup;
mod side;
mod silence;
mod start;
mod store;
pub mod theme;
mod timeline;
mod titlebar;
mod wallpaper;
mod widgets;

use crate::i18n::{tr, trf};
use crate::model::{Clip, Input, Project};
use crate::session::*;
use eframe::egui::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use theme::{Theme, digits};
use timeline::Tool;
use widgets::*;
pub use wallpaper::Wallpaper;

/// What to do after the user decided about unsaved changes.
#[derive(Clone, Copy, PartialEq)]
enum Pending {
    New,
    Open,
    Start,
    Quit,
    /// Installs the version that was fetched.
    Update,
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Settings,
    Plugins(Chain),
    LinkApp,
    Export,
    Silence,
    Harmony,
    Split,
    Store,
    Master,
    /// Work was left behind by a crash.
    Recover,
    Confirm(Pending),
    Name(Naming),
}

/// What is about to be saved under a name.
#[derive(Clone, Copy, PartialEq)]
pub enum Naming {
    Preset(u64),
    Chain(Chain),
    Template,
}

pub struct App {
    session: Session,
    theme: Theme,
    themes: Vec<Theme>,
    view: timeline::View,
    meters: Meters,
    dialog: Option<Dialog>,
    page: settings::Page,
    show_mixer: bool,
    show_inspector: bool,
    show_browser: bool,
    show_video: bool,
    /// The room in the program and where the video window was in it, one frame ago.
    video_was: Option<(Rect, Rect)>,
    words: lyrics::State,
    quiet: silence::State,
    polish: polish::State,
    notes: notes::State,
    /// Built-in effects whose windows are open.
    open_fx: Vec<u64>,
    /// Copied clips with the index of their track.
    clipboard: Vec<(usize, Clip)>,
    find_effect: String,
    /// Place in a chain where the dragged effect would go, until it is dropped.
    drop_spot: Option<(Chain, usize)>,
    frame: Option<(TextureHandle, f64)>,
    asked_frame: Option<f64>,
    content_height: f32,
    loop_anchor: Option<f64>,
    toasts: Vec<(String, Instant)>,
    asio_drivers: Vec<String>,
    wasapi_devices: (Vec<String>, Vec<String>),
    apps: Vec<crate::applink::App>,
    /// Fonts to choose from, read when first needed.
    fonts: Vec<String>,
    search: String,
    focus_search: bool,
    export: ExportOptions,
    leftovers: Vec<crate::recovery::Leftover>,
    /// The start screen is shown in place of the project.
    start: bool,
    recent: Vec<start::Recent>,
    /// Templates made by the user.
    own: Vec<(String, PathBuf)>,
    presets: crate::presets::Presets,
    naming: String,
    backdrop: backdrop::Backdrop,
    canvas: wallpaper::Canvas,
    /// The two accent colours of the theme as a texture.
    /// For a dark or a light theme, large panels and bars.
    lights: Option<(bool, [TextureHandle; 2])>,
    /// Grain and knobs, once a theme has asked for them.
    art: Option<[TextureHandle; 3]>,
    /// The Effects tab shows the master as long as this track stays selected.
    master_effects: Option<Option<u64>>,
    title: String,
    updater: crate::update::Updater,
    store: crate::store::Store,
    licence_key: String,
    shop: store::Shop,
}

/// The icon in the taskbar.
pub fn window_icon() -> IconData {
    IconData { rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")).to_vec(), width: 64, height: 64 }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        let window = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as *mut std::ffi::c_void,
            _ => std::ptr::null_mut(),
        };
        let first_time = !crate::session::config_dir().join("config.json").exists();
        let mut app = Self::with(&cc.egui_ctx, window);
        titlebar::install(window, &cc.egui_ctx);
        crate::plugin_window::watch_space(app.session.repaint.clone());
        app.session.open_audio();
        if !open.is_some_and(|path| app.open_path(path)) {
            app.show_start();
        }
        app.offer_recovery();
        app.greet(first_time);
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
            page: settings::Page::Overview,
            show_mixer: true,
            show_inspector: true,
            show_browser: true,
            open_fx: vec![],
            clipboard: vec![],
            find_effect: String::new(),
            drop_spot: None,
            show_video: true,
            video_was: None,
            words: Default::default(),
            quiet: Default::default(),
            polish: Default::default(),
            notes: Default::default(),
            frame: None,
            asked_frame: None,
            content_height: 0.0,
            loop_anchor: None,
            toasts: vec![],
            asio_drivers: vec![],
            wasapi_devices: Default::default(),
            apps: vec![],
            fonts: vec![],
            search: String::new(),
            focus_search: false,
            export: ExportOptions { format: Format::Wav(Depth::Int24), stems: false, loudness: None, lyrics: false },
            leftovers: vec![],
            title: String::new(),
            updater: Default::default(),
            store: Default::default(),
            licence_key: String::new(),
            shop: Default::default(),
            start: false,
            recent: vec![],
            own: vec![],
            presets: crate::presets::Presets::load(),
            naming: String::new(),
            backdrop: Default::default(),
            canvas: Default::default(),
            lights: None,
            art: None,
            master_effects: None,
        };
        app.install_font(ctx);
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

    /// Shows what a crashed session left behind, if anything.
    fn offer_recovery(&mut self) {
        self.leftovers = crate::recovery::leftovers();
        if !self.leftovers.is_empty() {
            self.dialog = Some(Dialog::Recover);
        }
    }

    // ---- Commands ----


    fn request(&mut self, next: Pending) {
        if matches!(next, Pending::Quit | Pending::Update) && let Some(why) = self.session.busy() {
            self.session.messages.push(why.into());
            return;
        }
        if self.session.unsaved() {
            self.dialog = Some(Dialog::Confirm(next));
        } else {
            self.proceed(next);
        }
    }

    fn proceed(&mut self, next: Pending) {
        self.dialog = None;
        match next {
            Pending::New => self.begin(Project::default()),
            Pending::Open => {
                if let Some(path) = rfd::FileDialog::new().add_filter("TapeRoom", &["taperoom"]).pick_file() {
                    self.open_path(path);
                }
            }
            Pending::Start => {
                self.begin(Project::default());
                self.show_start();
            }
            Pending::Quit => self.session.shut_down(),
            Pending::Update => self.install_update(),
        }
    }

    /// Starts a new project with this content.
    fn begin(&mut self, project: Project) {
        self.session.replace_project(project, None);
        self.project_changed();
    }

    /// Returns false if the file cannot be read; the present project then stays.
    fn open_path(&mut self, path: PathBuf) -> bool {
        let ok = self.session.open(path);
        if ok {
            self.project_changed();
        }
        ok
    }

    fn project_changed(&mut self) {
        self.start = false;
        self.backdrop = Default::default();
        self.view = self.view.for_new_project();
        if let Some(look) = self.session.kept_look() {
            self.view.zoom = look.zoom.clamp(0.5, 20_000.0);
            self.view.left = look.left.max(0.0);
            self.view.top = look.top;
            // The height is known after the first frame; it must not cut this off before.
            self.content_height = f32::INFINITY;
        }
        self.words.next = 0;
        self.notes.clip = None;
        self.open_fx.clear();
        self.clipboard.clear();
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
        let all: Vec<&str> = AUDIO_TYPES.iter().chain(&VIDEO_TYPES).chain(&LYRICS_TYPES).copied().collect();
        let files = rfd::FileDialog::new()
            .add_filter(tr("Audio and video"), &all)
            .add_filter(tr("Audio"), &AUDIO_TYPES)
            .add_filter(tr("Video"), &VIDEO_TYPES)
            .add_filter(tr("Lyrics"), &LYRICS_TYPES)
            .pick_files();
        let at = self.session.position();
        for f in files.unwrap_or_default() {
            self.session.import(f, at);
        }
    }

    fn shortcuts(&mut self, ctx: &Context) {
        let ctrl = Modifiers::COMMAND;
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if self.start {
            if hit(ctrl, Key::O) {
                self.request(Pending::Open);
            }
            if hit(ctrl, Key::N) {
                self.request(Pending::New);
            }
            return;
        }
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
        for (key, shown) in [(Key::F3, &mut self.show_mixer), (Key::F4, &mut self.show_inspector), (Key::F5, &mut self.show_browser), (Key::F6, &mut self.words.open)] {
            *shown ^= hit(Modifiers::NONE, key);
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
            self.duplicate_clips();
        }
        if hit(ctrl, Key::M) {
            self.mute_clips();
        }
        if hit(ctrl, Key::A) {
            self.view.clips = self.session.project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
        }
        // Windows turns these keys into events of their own.
        let has = |f: fn(&Event) -> bool| ctx.input(|i| i.events.iter().any(f));
        let cut = has(|e| matches!(e, Event::Cut));
        if cut || has(|e| matches!(e, Event::Copy)) {
            self.copy_clips(ctx);
        }
        if cut {
            self.delete_selected();
        }
        if has(|e| matches!(e, Event::Paste(_))) {
            self.paste_clips();
        }
        let none = Modifiers::NONE;
        if self.words.open && self.words.page == lyrics::TIMING && hit(none, Key::Enter) {
            self.time_line();
        }
        if hit(none, Key::Space) {
            self.toggle_play();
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
            if self.notes.clip.is_some() && !self.notes.chosen.is_empty() {
                self.reset_notes();
            } else {
                self.delete_selected();
            }
        }
        // Switching effects while singing, without looking for the mouse.
        let keys = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (i, key) in keys.into_iter().enumerate() {
            if hit(Modifiers::ALT, key) {
                self.switch_effect(Some(i));
            }
        }
        if hit(Modifiers::ALT, Key::Num0) {
            self.switch_effect(None);
        }
        for (key, tool) in [(Key::Num1
, Tool::Select), (Key::Num2, Tool::Split), (Key::Num3, Tool::Erase), (Key::Num4, Tool::Mute)] {
            if hit(none, key) {
                self.view.tool = tool;
            }
        }
        if hit(none, Key::M) {
            self.add_marker();
        }
        if hit(none, Key::A) && let Some(id) = self.view.track {
            self.toggle_lanes(id);
        }
        if hit(none, Key::X) {
            self.crossfade();
        }
        if hit(none, Key::Comma) {
            self.go_to_marker(false);
        }
        if hit(none, Key::Period) {
            self.go_to_marker(true);
        }
        if hit(none, Key::L) {
            self.session.project.looping ^= true;
        }
        if hit(none, Key::P) {
            self.session.project.punch ^= true;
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

    fn toggle_play(&mut self) {
        if self.session.playing() { self.halt() } else { self.session.play() }
    }

    fn halt(&mut self) {
        self.session.halt();
        if self.session.config.return_on_stop {
            self.view.turn_back(self.session.position());
        }
    }

    /// Switches one effect of the selected track on or off, or all of them.
    fn switch_effect(&mut self, which: Option<usize>) {
        let Some(track) = self.view.track.and_then(|id| self.session.project.track_mut(id)) else { return };
        let any = track.plugins.iter().any(|s| !s.bypass);
        let slots = track.plugins.iter_mut().enumerate();
        for (_, slot) in slots.filter(|(i, _)| which.is_none_or(|w| w == *i)) {
            slot.bypass = if which.is_none() { any } else { !slot.bypass };
        }
    }

    // ---- Panels ----


    /// Returns where the menus end.
    fn menus(&mut self, ui: &mut Ui) -> f32 {
        let item = |ui: &mut Ui, enabled: bool, text: &str, keys: &str| ui.add_enabled(enabled, Button::new(text).shortcut_text(keys)).clicked();
        MenuBar::new().config(containers::menu::MenuConfig::new().style(menu_style)).ui(ui, |ui| {
            // Room between the text and the edge of its highlight.
            ui.spacing_mut().button_padding.x = MENU_PAD;
            ui.spacing_mut().item_spacing.x = 1.0;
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
                if item(ui, true, tr("Save as template..."), "") {
                    self.ask_name(Naming::Template);
                }
                ui.separator();
                if item(ui, true, tr("Import audio or video..."), "Ctrl+I") {
                    self.import();
                }
                if item(ui, true, tr("Export..."), "") {
                    self.dialog = Some(Dialog::Export);
                }
                ui.separator();
                if item(ui, true, tr("Close"), "") {
                    self.request(Pending::Start);
                }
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
                if self.view.clips.is_empty() {
                    if item(ui, true, tr("Split at playhead"), "S") {
                        self.split();
                    }
                } else {
                    self.clip_menu(ui);
                }
                if item(ui, !self.clipboard.is_empty(), tr("Paste"), "Ctrl+V") {
                    self.paste_clips();
                }
            });
            ui.menu_button(tr("Track"), |ui| {
                if item(ui, true, tr("Add track"), "") {
                    self.add_track();
                }
                if item(ui, true, tr("Add bus"), "") {
                    self.view.track = Some(self.session.project.add_bus().id);
                }
                if item(ui, true, tr("App audio..."), "") {
                    self.open_link();
                }
                if item(ui, true, tr("Add marker (M)"), "M") {
                    self.add_marker();
                }
                if item(ui, true, tr("Master the mix..."), "") {
                    self.dialog = Some(Dialog::Master);
                }
                if item(ui, true, tr("Plugin store..."), "") {
                    self.open_store();
                }
                if item(ui, true, tr("Change the tempo at the playhead"), "") {
                    self.session.project.add_tempo(self.session.position());
                }
                if let Some(id) = self.view.track {
                    ui.separator();
                    self.track_menu(ui, id, Place::Strip);
                }
            });
            ui.menu_button(tr("View"), |ui| {
                check_item(ui, &mut self.show_mixer, format!("{}  ({})", tr("Mixer"), "F3"));
                check_item(ui, &mut self.show_inspector, format!("{}  ({})", tr("Inspector"), "F4"));
                check_item(ui, &mut self.show_browser, format!("{}  ({})", tr("Effect browser"), "F5"));
                check_item(ui, &mut self.words.open, format!("{}  ({})", tr("Lyrics"), "F6"));
                check_item(ui, &mut self.show_video, tr("Video preview"));
                check_item(ui, &mut self.view.follow, tr("Follow the playhead"));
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
            let r = ui.button(tr("Settings"));
            if r.clicked() {
                self.open_settings();
            }
            r.rect.right()
        })
        .inner
    }

    /// Tools on the left, transport in the middle, levels on the right.
    fn toolbar(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if theme.compact { 28.0 } else { 36.0 }), Sense::hover());
        let size = if theme.compact { vec2(23.0, 20.0) } else { vec2(26.0, 23.0) };
        let mut left = timeline::child(ui, "tools", rect, rect);
        // Room for the edge of the first and the last group.
        let edge = if theme.hardware { 4.0 } else { 0.0 };
        left.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(edge);
            let tools = [
                (Tool::Select, Glyph::Pointer, tr("Select and move (1)")),
                (Tool::Split, Glyph::Font(icon::CUT), tr("Split (2)")),
                (Tool::Erase, Glyph::Font(icon::ERASE), tr("Erase (3)")),
                (Tool::Mute, Glyph::Font(icon::MUTE), tr("Mute clips (4)")),
            ];
            let group = hardware::Hollow::begin(ui);
            for (tool, glyph, tip) in tools {
                let on = (self.view.tool == tool).then_some(*theme.accent);
                if tool_button(ui, &theme, glyph, on, size, tip).clicked() {
                    self.view.tool = tool;
                }
            }
            group.end(ui, &theme, size.y);
            divider(ui, &theme);
            let group = hardware::Hollow::begin(ui);
            let on = self.view.snap.then_some(*theme.accent);
            if tool_button(ui, &theme, Glyph::Magnet, on, size, tr("Snap to grid. Hold Alt to move freely.")).clicked() {
                self.view.snap = !self.view.snap;
            }
            let snap = &mut self.session.config.snap_playhead;
            if tool_button(ui, &theme, Glyph::SnapPlayhead, snap.then_some(*theme.accent), size, tr("Snap the playhead to the grid too")).clicked() {
                *snap = !*snap;
            }
            let name = |i: usize| match timeline::GRIDS[i].0 {
                "Auto" => tr("Auto"),
                "Bar" => tr("Bar"),
                other => other,
            };
            dropdown(ui, &theme, name(self.view.grid), 62.0, tr("Grid"), |ui| {
                for i in 0..timeline::GRIDS.len() {
                    ui.selectable_value(&mut self.view.grid, i, name(i));
                }
            });
            group.end(ui, &theme, size.y);
            divider(ui, &theme);
            let group = hardware::Hollow::begin(ui);
            ui.add_enabled_ui(self.session.can_undo(), |ui| {
                if tool_button(ui, &theme, Glyph::Font(icon::UNDO), None, size, tr("Undo")).clicked() {
                    self.session.undo();
                }
            });
            ui.add_enabled_ui(self.session.can_redo(), |ui| {
                if tool_button(ui, &theme, Glyph::Font(icon::REDO), None, size, tr("Redo")).clicked() {
                    self.session.redo();
                }
            });
            group.end(ui, &theme, size.y);
        });
        let used = left.min_rect().right() + 14.0;

        // Centred on the window by its width of the last frame.
        let key = Id::unique("transport width");
        let width: f32 = ui.data(|d| d.get_temp(key)).unwrap_or(560.0);
        let from = (rect.center().x - width / 2.0).max(used).round();
        let area = rect.with_min_x(from);
        let mut mid = timeline::child(ui, "transport", area, area);
        mid.horizontal_centered(|ui| self.transport(ui, &theme));
        let end = mid.min_rect().right();
        // Rounding makes the width differ a little with the place. Following that would shake it.
        if (end - from - width).abs() > 1.0 {
            ui.data_mut(|d| d.insert_temp(key, (end - from).round()));
        }

        let area = rect.with_min_x((end + 14.0).min(rect.right()));
        let mut right = timeline::child(ui, "levels", area, area);
        right.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(edge);
            let panels = [
                (&mut self.show_browser, icon::RIGHT_PANEL, tr("Effect browser"), "F5"),
                (&mut self.show_mixer, icon::BOTTOM_PANEL, tr("Mixer"), "F3"),
                (&mut self.show_inspector, icon::LEFT_PANEL, tr("Inspector"), "F4"),
            ];
            let group = hardware::Hollow::begin(ui);
            for (shown, glyph, name, key) in panels {
                let on = shown.then_some(mix(*theme.accent, *theme.toolbar, 0.25));
                if tool_button(ui, &theme, Glyph::Font(glyph), on, size, &format!("{name} ({key})")).clicked() {
                    *shown = !*shown;
                }
            }
            group.end(ui, &theme, size.y);
            ui.add_space(10.0);
            let hold = self.meters.hold(mixer::MASTER);
            let color = if hold > 0.0 { *theme.meter_high } else { *theme.text_dim };
            ui.add_sized(vec2(30.0, 14.0), Label::new(RichText::new(db_short(hold)).font(digits(10.5)).color(color)));
            let width = (ui.available_width() - 4.0).min(150.0);
            if width > 50.0 {
                self.meters.show(ui, &theme, mixer::MASTER, vec2(width, 9.0), false);
            }
            if self.session.importing() {
                ui.spinner().on_hover_text(tr("Loading files"));
            }
        });
    }

    fn transport(&mut self, ui: &mut Ui, theme: &Theme) {
        let playing = self.session.playing();
        let recording = self.session.recording.is_some();
        let size = if theme.compact { vec2(23.0, 20.0) } else { vec2(26.0, 22.0) };
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(if theme.hardware { 4.0 } else { 0.0 });
        let group = hardware::Hollow::begin(ui);
        if tool_button(ui, theme, Glyph::Font(icon::START), None, size, tr("Back to start (Home)")).clicked() {
            self.session.seek(0.0);
            self.view.left = 0.0;
        }
        if tool_button(ui, theme, Glyph::Stop, None, size, tr("Stop (Space)")).clicked() {
            // A second press rewinds.
            if playing { self.halt() } else { self.session.seek(0.0) }
        }
        if tool_button(ui, theme, Glyph::Play, playing.then_some(*theme.play), size, tr("Play (Space)")).clicked() && !playing {
            self.session.play();
        }
        if tool_button(ui, theme, Glyph::Record, recording.then_some(*theme.record), size, tr("Record (R)")).clicked() {
            self.session.toggle_record();
        }
        let project = &mut self.session.project;
        let lit = |on: bool| on.then_some(*theme.accent);
        if tool_button(ui, theme, Glyph::Font(icon::LOOP), lit(project.looping), size, tr("Loop (L)")).clicked() {
            project.looping = !project.looping;
        }
        let back = &mut self.session.config.return_on_stop;
        if tool_button(ui, theme, Glyph::Return, lit(*back), size, tr("Stopping returns to where playback started")).clicked() {
            *back = !*back;
        }
        group.end(ui, theme, size.y);
        let apart = if theme.hardware { 9.0 } else { 6.0 };
        ui.add_space(apart);
        self.display(ui, theme);
        ui.add_space(apart);
        let group = hardware::Hollow::begin(ui);
        let project = &mut self.session.project;
        if tool_button(ui, theme, Glyph::Metronome, lit(project.metronome), size, tr("Metronome")).clicked() {
            project.metronome = !project.metronome;
        }
        if tool_button(ui, theme, Glyph::CountIn, lit(project.count_in), size, tr("One bar of clicks before recording")).clicked() {
            project.count_in = !project.count_in;
        }
        let r = tool_button(ui, theme, Glyph::PreRoll, lit(project.pre_roll > 0), size, tr("Play some bars before the recording starts"));
        menu(&r).show(|ui| {
            ui.selectable_value(&mut project.pre_roll, 0, tr("No lead-in"));
            ui.selectable_value(&mut project.pre_roll, 1, tr("1 bar"));
            for bars in [2, 4, 8] {
                ui.selectable_value(&mut project.pre_roll, bars, trf("{} bars", &[&bars]));
            }
        });
        if tool_button(ui, theme, Glyph::Punch, project.punch.then_some(*theme.record), size, tr("Record only between the ends of the loop (P)")).clicked() {
            project.punch = !project.punch;
        }
        group.end(ui, theme, size.y);
    }

    /// Position, tempo and metre in one readout.
    fn display(&mut self, ui: &mut Ui, theme: &Theme) {
        let t = self.session.position();
        let project = &mut self.session.project;
        let tempo = project.tempo_map();
        let beats = tempo.beat(t) + 1e-6;
        let bar = project.beats_per_bar as f64;
        let place = format!("{:03}.{}.{:02}", (beats / bar) as i64 + 1, (beats % bar) as i64 + 1, (beats.fract() * 100.0) as i64);
        // The compact look leaves out the names; the values speak for themselves.
        let tight = theme.compact;
        let (rect, _) = ui.allocate_exact_size(vec2(316.0, if tight { 23.0 } else { 31.0 }), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(rect, 3, *theme.lcd);
        p.rect_stroke(rect, 3, theme::hair(mix(*theme.outline, *theme.lcd, 0.4)), StrokeKind::Inside);
        let dim = theme.lcd_text.gamma_multiply(0.62);
        let cells = [(0.0, 100.0, tr("Time")), (100.0, 96.0, tr("Bar and beat")), (196.0, 68.0, tr("Tempo")), (264.0, 52.0, tr("Metre"))];
        for (i, (x, w, name)) in cells.into_iter().enumerate() {
            let cell = Rect::from_min_size(rect.min + vec2(x, 0.0), vec2(w, rect.height()));
            if i > 0 {
                p.vline(cell.left(), rect.shrink(6.0).y_range(), theme::hair(theme.lcd_text.gamma_multiply(0.18)));
            }
            if !tight {
                p.text(cell.center_bottom() - vec2(0.0, 2.0), Align2::CENTER_BOTTOM, name, FontId::proportional(8.5), dim);
            }
            let value = Rect::from_min_size(cell.min + vec2(2.0, if tight { 1.0 } else { 3.0 }), vec2(w - 4.0, if tight { 21.0 } else { 18.0 }));
            match i {
                0 => steady_text(&p, value.center(), &clock(t), digits(16.5), *theme.lcd_text),
                1 => steady_text(&p, value.center(), &place, digits(16.5), *theme.lcd_text),
                _ => {
                    let mut ui = timeline::child(ui, ("lcd", i), value, value);
                    ui.style_mut().override_font_id = Some(digits(14.0));
                    ui.visuals_mut().override_text_color = Some(*theme.lcd_text);
                    ui.spacing_mut().button_padding = Vec2::ZERO;
                    ui.spacing_mut().interact_size = value.size();
                    let v = &mut ui.visuals_mut().widgets;
                    for w in [&mut v.inactive, &mut v.hovered, &mut v.active] {
                        w.weak_bg_fill = Color32::TRANSPARENT;
                        w.bg_fill = *theme.lcd;
                        w.fg_stroke.color = *theme.lcd_text;
                    }
                    v.hovered.weak_bg_fill = theme.lcd_text.gamma_multiply(0.12);
                    let r = if i == 2 {
                        let mut bpm = tempo.bpm(t);
                        let r = ui.add_sized(value.size(), DragValue::new(&mut bpm).range(20.0..=300.0).speed(0.2).fixed_decimals(1));
                        if r.changed() {
                            project.set_tempo(t, bpm);
                        }
                        r
                    } else {
                        ui.add_sized(value.size(), DragValue::new(&mut project.beats_per_bar).range(1..=16).speed(0.05).suffix("/4"))
                    };
                    r.on_hover_text(if i == 2 { tr("Tempo in beats per minute. Drag or click to type.") } else { tr("Beats per bar") });
                }
            }
        }
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let dim = |s: String| RichText::new(s).size(10.5).color(*theme.text_dim);
        ui.horizontal(|ui| {
            ui.set_height(if theme.compact { 16.0 } else { 18.0 });
            self.device_status(ui, &theme);
            if let Some(a) = &self.session.audio {
                let ms = a.latency().iter().sum::<usize>() as f64 * 1000.0 / a.rate as f64;
                // The value moves a little all the time; what follows it should not.
                ui.allocate_ui_with_layout(vec2(100.0, 18.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(100.0);
                    ui.label(dim(trf("Latency {} ms", &[&format!("{ms:.1}")])));
                });
                let load = self.session.shared.load.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0;
                ui.label(dim("CPU".into()));
                let (bar, r) = ui.allocate_exact_size(vec2(44.0, 6.0), Sense::hover());
                ui.painter().rect_filled(bar, 1, *theme.lcd);
                let color = if load > 0.8 { *theme.meter_high } else { *theme.meter_low };
                ui.painter().rect_filled(bar.with_max_x(bar.left() + bar.width() * load.min(1.0)), 1, color);
                r.on_hover_text(format!("{:.0}%", load * 100.0));
            }
            if let Some(job) = &self.session.split {
                ui.add_space(8.0);
                let text = format!("{} {:.0}%", polish::step_text(job.now().0), job.now().1 * 100.0);
                if ui.add(Label::new(dim(text)).sense(Sense::click())).clicked() {
                    self.dialog = Some(Dialog::Split);
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                ui.spacing_mut().interact_size.y = 17.0;
                let size = vec2(20.0, 17.0);
                if tool_button(ui, &theme, Glyph::Font(icon::FIT), None, size, tr("Show everything")).clicked() {
                    self.view.fit(self.session.project.end());
                }
                if tool_button(ui, &theme, Glyph::Font(icon::ZOOM_IN), None, size, tr("Zoom in")).clicked() {
                    self.view.zoom_by(1.4, 0.5);
                }
                let mut zoom = self.view.zoom.log2();
                ui.spacing_mut().slider_width = 90.0;
                if slider(ui, &theme, &mut zoom, -1.0..=14.0, 0.0, None).on_hover_text(tr("Zoom")).changed() {
                    self.view.zoom_by(zoom.exp2() / self.view.zoom, 0.5);
                }
                if tool_button(ui, &theme, Glyph::Font(icon::ZOOM_OUT), None, size, tr("Zoom out")).clicked() {
                    self.view.zoom_by(1.0 / 1.4, 0.5);
                }
                ui.add_space(10.0);
                let clips = self.view.clips.len();
                if clips > 1 {
                    ui.label(dim(trf("{} clips selected", &[&clips])));
                    ui.add_space(10.0);
                }
                ui.label(dim(trf("Length {}", &[&clock(self.session.project.end())])));
            });
        });
    }

    fn device_status(&mut self, ui: &mut Ui, theme: &Theme) {
        let text = match &self.session.audio {
            Some(a) => {
                let kind = match self.session.config.audio.backend {
                    crate::audio::Backend::Asio => "ASIO",
                    crate::audio::Backend::Wasapi => "WASAPI",
                };
                RichText::new(format!("{kind}  {} kHz", a.rate as f64 / 1000.0)).color(*theme.text_dim)
            }
            None => RichText::new(tr("No audio device")).color(*theme.record),
        };
        let button = Button::new(text.size(10.5)).frame_when_inactive(false).small();
        if ui.add(button).on_hover_text(tr("Audio device. Click for settings.")).clicked() {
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
        if !open {
            return;
        }
        let theme = self.theme.clone();
        let kept = self.session.config.video_place;
        let size = kept.map_or(vec2(300.0, 200.0), |[_, _, w, h]| vec2(w, h));
        let mut window = Window::new("").default_size(size).default_pos(area.right_bottom() - vec2(560.0, 590.0));
        // The last step of a drag comes with letting go.
        let held = ctx.input(|i| i.pointer.any_down() || i.pointer.any_released());
        // A small program window pushes it aside and shrinks it. That is undone once there is room.
        if let Some([x, y, ..]) = kept.filter(|_| !held) {
            let room = area.size() - vec2(20.0, titlebar::height(&theme) + 20.0);
            window = window.current_pos(pos2(x, y)).min_size(size.min(room).max(vec2(100.0, 60.0)));
        }
        let id = Id::unique("video window");
        tool_window(ctx, &theme, window, id, tr("Video"), &mut open, |ui| {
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
        if let Some(rect) = ctx.memory(|m| m.area_rect(id)) {
            // Only what was done by hand is kept.
            if held && self.video_was.is_some_and(|(a, r)| a == area && r != rect) {
                self.session.config.video_place = Some([rect.left(), rect.top(), rect.width(), rect.height()]);
            }
            self.video_was = Some((area, rect));
        }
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
                Frame::popup(ui.style()).stroke(theme::hair(*self.theme.accent)).inner_margin(12).show(ui, |ui| {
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
        self.session.hold = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        self.session.update();
        if self.view.track.is_none_or(|id| self.session.project.track_mut(id).is_none()) {
            self.view.track = self.session.project.tracks.first().map(|t| t.id);
        }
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
            if crate::plugin_window::space_pressed() && !self.start && self.dialog.is_none() {
                self.toggle_play();
            }
            let at = self.session.position();
            for path in ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect::<Vec<_>>()) {
                if self.start && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("taperoom")) {
                    self.open_path(path);
                } else {
                    self.start = false;
                    self.session.import(path, at);
                }
            }
        }

        if theme::set_scale(ctx.pixels_per_point()) {
            self.theme.apply(&ctx);
        }
        self.looks(&ctx);
        let theme = self.theme.clone();
        backed(ui, &theme, *theme.toolbar, |ui| Panel::top("title").show_separator_line(false).frame(Frame::NONE).show(ui, |ui| self.title_bar(ui)).response.rect);
        if self.start {
            CentralPanel::no_frame().show(ui, |ui| self.start_screen(ui));
        } else {
            self.panels(ui, &ctx, &theme);
        }
        self.dialogs(&ctx);
        self.show_toasts(&ctx);

        // One undo step per finished gesture, not per frame of a drag.
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.egui_wants_keyboard_input() && !self.session.writing() {
            self.session.commit();
        }
        // Once the view has come to rest, not in every frame of a movement.
        if ctx.input(|i| !i.pointer.any_down() && i.zoom_delta() == 1.0 && i.smooth_scroll_delta() == Vec2::ZERO) {
            self.session.keep_look(crate::session::Look { zoom: self.view.zoom, left: self.view.left, top: self.view.top });
        }
        self.session.save_config();
        let mark = if self.session.unsaved() { "* " } else { "" };
        let title = if self.start { "TapeRoom".into() } else { trf("{} - TapeRoom", &[&format!("{mark}{}", self.project_name())]) };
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

/// Paints a surface behind a panel whose size is known only afterwards.
fn backed(ui: &mut Ui, theme: &Theme, color: Color32, draw: impl FnOnce(&mut Ui) -> Rect) {
    let back = ui.painter().add(Shape::Noop);
    let rect = draw(ui);
    ui.painter().set(back, theme.surface(rect, 0, color, true));
}

impl App {
    /// Prepares what the theme needs besides its colours.
    fn looks(&mut self, ctx: &Context) {
        if self.theme.compact != self.session.config.compact {
            self.theme.compact = self.session.config.compact;
            self.theme.apply(ctx);
        }
        let dark = self.theme.dark;
        if self.lights.as_ref().is_none_or(|l| l.0 != dark) {
            let load = |name, wall| ctx.load_texture(name, theme::light_picture(dark, wall), TextureOptions::LINEAR);
            self.lights = Some((dark, [load("wall light", true), load("bar light", false)]));
        }
        self.theme.lights = self.lights.as_ref().map(|(_, [wall, bar])| theme::Lights { wall: wall.id(), bar: bar.id() });
        self.theme.art = self.theme.hardware.then(|| {
            let [grain, fade, cap] = self.art.get_or_insert_with(|| hardware::load(ctx));
            hardware::Art { grain: grain.id(), fade: fade.id(), cap: cap.id() }
        });
        let busy = self.session.playing() || self.session.recording.is_some();
        self.theme.glass = self.canvas.update(ctx, &self.theme, &mut self.session.config.wallpaper, busy);
    }

    /// Everything around and including the timeline.
    fn panels(&mut self, ui: &mut Ui, ctx: &Context, theme: &Theme) {
        let line = |ui: &Ui, theme: &Theme, y: f32| {
            ui.painter().hline(ui.max_rect().expand(20.0).x_range(), y, theme::hair(*theme.outline));
        };
        let bar = |x: i8, y: i8| Frame::new().inner_margin(Margin::symmetric(x, y));
        let tight = theme.compact;
        backed(ui, theme, *theme.toolbar, |ui| {
            let panel = Panel::top("top").show_separator_line(false).frame(bar(8, if tight { 1 } else { 2 }));
            panel.show(ui, |ui| {
                self.toolbar(ui);
                line(ui, theme, ui.min_rect().bottom() + 1.5);
            }).response.rect
        });
        backed(ui, theme, *theme.toolbar, |ui| {
            let panel = Panel::bottom("status").show_separator_line(false).frame(bar(6, if tight { 0 } else { 2 }));
            panel.show(ui, |ui| {
                line(ui, theme, ui.min_rect().top() - 1.5);
                self.status_bar(ui);
            }).response.rect
        });
        let panel = Frame::new().inner_margin(Margin::same(if tight { 6 } else { 9 }));
        if self.show_mixer {
            let size = if tight { 312.0 } else { 340.0 };
            // Each look remembers its own height.
            let mixer = Panel::bottom(if tight { "compact mixer" } else { "mixer" }).resizable(true).default_size(size).size_range(230.0..=600.0).frame(bar(4, 4));
            backed(ui, theme, *theme.panel, |ui| mixer.show(ui, |ui| self.mixer(ui)).response.rect);
        }
        if self.show_inspector {
            let side = Panel::left("inspector").resizable(true).default_size(222.0).size_range(212.0..=340.0).frame(panel);
            backed(ui, theme, *theme.panel, |ui| side.show(ui, |ui| {
                theme::dense(ui);
                self.inspector(ui)
            }).response.rect);
        }
        if self.show_browser {
            let side = Panel::right("browser").resizable(true).default_size(212.0).size_range(160.0..=420.0).frame(panel);
            backed(ui, theme, *theme.panel, |ui| side.show(ui, |ui| {
                theme::dense(ui);
                self.browser(ui)
            }).response.rect);
        }
        let sunk = CentralPanel::no_frame().show(ui, |ui| self.timeline(ui)).response.rect;
        // No shadow falls from the right and from below, where the scroll bars are.
        theme.sink(&ui.painter().with_clip_rect(sunk), sunk.with_max_x(sunk.right() + timeline::SCROLL_BAR).with_max_y(sunk.bottom() + timeline::SCROLL_BAR));
        self.video_window(ctx);
        self.lyrics_window(ctx);
        self.notes_window(ctx);
        self.effect_windows(ctx);
    }
}

/// Drives the whole interface without a window.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::vst3_host::PluginInfo;
    use std::sync::{Mutex, MutexGuard};

    /// The language is shared by the whole program, so these tests take turns.
    static TURN: Mutex<()> = Mutex::new(());

    struct Screen {
        ctx: Context,
        app: App,
        time: f64,
        size: Vec2,
        texts: Vec<(String, Rect)>,
        cursor: CursorIcon,
        _turn: MutexGuard<'static, ()>,
    }

    impl Screen {
        fn new() -> Self {
            let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
            crate::i18n::set_language("en");
            let ctx = Context::default();
            let mut app = App::with(&ctx, std::ptr::null_mut());
            // Tests share a settings file.
            let config = &mut app.session.config;
            (config.compact, config.effects_tab, config.wallpaper) = Default::default();
            Screen { ctx, app, time: 0.0, size: vec2(1360.0, 820.0), texts: vec![], cursor: CursorIcon::Default, _turn: turn }
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let app = &mut self.app;
            let mut out = self.ctx.run_ui(input, |ui| app.draw(ui));
            out.textures_delta.clear();
            self.cursor = out.platform_output.cursor_icon;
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
            muted: false,
            pitch: 0.0,
            speed: 1.0,
            notes: vec![],
        });
        s.app.session.replace_project(p, None);
        s.app.view.zoom = 60.0;
        s.frame(vec![]);
        s.frame(vec![]);
        s
    }

    #[test]
    fn lyrics_get_their_times_while_the_song_plays() {
        let mut s = with_two_tracks();
        s.app.session.project.lyrics = crate::lyrics::read("First\n\nSecond\nThird".as_bytes());
        s.key(Key::F6, Modifiers::NONE);
        s.click("Timing");
        s.app.session.seek(1.0);
        s.key(Key::Enter, Modifiers::NONE);
        s.app.session.seek(2.5);
        s.click("Sung now (Enter)");
        let times = |s: &Screen| s.app.session.project.lyrics.iter().map(|l| l.time).collect::<Vec<_>>();
        assert_eq!(times(&s), [Some(1.0), None, Some(2.5), None]);
        // A click on a line goes on from there.
        let row = s.texts.iter().rfind(|(t, _)| t == "First").unwrap().1.center();
        s.frame(vec![Event::PointerMoved(row)]);
        s.button(row, true);
        s.button(row, false);
        s.frame(vec![]);
        assert_eq!(s.app.session.position(), 1.0);
        s.key(Key::Enter, Modifiers::NONE);
        assert_eq!(times(&s), [Some(1.0), None, Some(2.5), None]);
        // In the lane it can be dragged, but not past the next line.
        s.key(Key::F6, Modifiers::NONE);
        s.frame(vec![]);
        let from = s.find("First");
        s.drag(from, vec2(30.0, 0.0));
        assert!((times(&s)[0].unwrap() - 1.5).abs() < 0.02, "{:?}", times(&s));
        let from = s.find("First");
        s.drag(from, vec2(200.0, 0.0));
        assert!((times(&s)[0].unwrap() - 2.45).abs() < 0.001, "{:?}", times(&s));
        // Large enough to sing from, wherever the song is.
        s.key(Key::F6, Modifiers::NONE);
        s.click("Sing");
        s.app.session.seek(2.6);
        s.frame(vec![]);
        let large = s.texts.iter().filter(|(t, r)| t == "Second" && r.height() > 40.0).count();
        assert_eq!(large, 1, "{:?}", s.texts);
    }

    #[test]
    fn a_wrong_note_is_moved_in_its_window() {
        let mut s = with_two_tracks();
        let song = crate::notes::tests::sing(48000, &[(0.0, 0.3), (57.0, 0.8), (0.0, 0.2), (59.3, 0.8), (0.0, 1.9)], 0.0);
        s.app.session.sources.insert("missing.wav".into(), Source::Ready(Arc::new(song)));
        let clip = s.clips(0)[0].clone();
        let pos = s.find("take");
        s.frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false, true, false] {
            s.button(pos, pressed);
        }
        let wait = |s: &mut Screen, done: &dyn Fn(&Screen) -> bool| {
            for _ in 0..500 {
                s.app.session.update();
                s.frame(vec![]);
                if done(s) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("never done: {:?}", s.texts);
        };
        assert_eq!(s.app.notes.clip, Some(clip.id));
        wait(&mut s, &|s| s.texts.iter().any(|(t, _)| t == "Correct"));
        // In the key of C the second note belongs on the B below.
        s.click("Correct");
        let notes = s.clips(0)[0].notes.clone();
        let far: Vec<f32> = notes.iter().map(|n| n.pitch()).collect();
        assert!(notes.len() == 2 && far.iter().zip([57.0, 59.0]).all(|(a, b)| (a - b).abs() < 1e-3), "{notes:?}");
        s.click("As sung");
        assert!(s.clips(0)[0].notes.is_empty());
        // The bar below moves through the clip, also while it plays.
        let bar = s.app.notes_bar();
        let begin = s.app.notes_place(0.0);
        s.frame(vec![Event::PointerMoved(bar.left_top() + vec2(1.0, -40.0))]);
        s.frame(vec![Event::Zoom(2.0)]);
        (0..3).for_each(|_| s.frame(vec![]));
        s.app.session.shared.playing.store(true, std::sync::atomic::Ordering::Relaxed);
        s.drag(bar.left_center() + vec2(12.0, 0.0), vec2(bar.width(), 0.0));
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(s.app.notes_place(0.0) < begin - 20.0, "{begin} {}", s.app.notes_place(0.0));
        s.app.session.shared.playing.store(false, std::sync::atomic::Ordering::Relaxed);
        s.drag(s.app.notes_bar().right_center() - vec2(12.0, 0.0), vec2(-bar.width(), 0.0));
        assert_eq!(s.app.notes_place(0.0), begin);
        // By hand, up to the next key.
        let row = {
            let of = |n: &str| s.texts.iter().find(|(t, _)| t == n).unwrap().1.center();
            (of("A3").y - of("B3").y) / 2.0
        };
        let at = { let r = s.texts.iter().find(|(t, _)| t == "A3").unwrap().1.center(); let w = s.app.notes_place(0.7); pos2(w, r.y) };
        s.drag(at, vec2(0.0, -row * 1.2));
        let notes = s.clips(0)[0].notes.clone();
        assert!(notes.len() == 1 && (notes[0].pitch() - 58.0).abs() < 1e-3, "{notes:?}");
        // Delete resets the note and leaves the clip alone.
        s.key(Key::Delete, Modifiers::NONE);
        assert!(s.clips(0).len() == 1 && s.clips(0)[0].notes.is_empty());
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.clips(0)[0].notes, notes);
    }

    #[test]
    fn harmonies_sing_along_in_the_key() {
        let mut s = with_two_tracks();
        // C E G E, sung in C major.
        let sound = crate::notes::tests::sing(48000, &[(60.0, 1.0), (64.0, 1.0), (67.0, 1.0), (64.0, 1.0)], 0.0);
        s.app.session.sources.insert("missing.wav".into(), Source::Ready(Arc::new(sound)));
        let id = s.clips(0)[0].id;
        s.app.view.clips = vec![id];
        let tune = s.app.session.add_builtin(Chain::Track(s.app.session.project.tracks[0].id), crate::fx::Kind::Tune);
        // The key is taken from the Vocal Tune.
        s.app.session.project.slots_mut().find(|p| p.uid == tune).unwrap().params[..2].copy_from_slice(&[0.0, 1.0]);
        s.app.open_harmony();
        for _ in 0..500 {
            s.frame(vec![]);
            if s.app.session.voice(std::path::Path::new("missing.wav")).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (0..3).for_each(|_| s.frame(vec![]));
        s.click("Make the voices");
        assert!(s.app.dialog.is_none());
        let p = &s.app.session.project;
        let names: Vec<_> = p.tracks.iter().map(|t| t.name.clone()).collect();
        assert_eq!(names.len(), 4, "{names:?}");
        assert!(names[1].starts_with("Third above") && names[2].starts_with("Third below"), "{names:?}");
        let sung = |t: usize| p.tracks[t].clips[0].notes.iter().map(|n| n.pitch().round()).collect::<Vec<_>>();
        assert_eq!((sung(1), sung(2)), (vec![64.0, 67.0, 71.0, 67.0], vec![57.0, 60.0, 64.0, 60.0]));
        assert!(p.tracks[0].clips[0].notes.is_empty() && p.tracks[1].plugins.len() == 1 && p.tracks[1].pan * p.tracks[2].pan < 0.0);
        (0..3).for_each(|_| s.frame(vec![]));
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.app.session.project.tracks.len(), 2);
    }

    #[test]
    fn silence_is_cut_out_of_a_clip() {
        let mut s = with_two_tracks();
        let sung = |t: f64| (0.5..1.5).contains(&t) || (2.5..3.5).contains(&t);
        let sound = (0..4 * 48000).map(|i| i as f64 / 48000.0).map(|t| if sung(t) { (t * 2000.0).sin() as f32 * 0.5 } else { 0.0005 }).collect();
        let source = crate::media::AudioSource::new(vec![sound], 48000);
        s.app.session.sources.insert("missing.wav".into(), Source::Ready(Arc::new(source)));
        let id = s.clips(0)[0].id;
        s.app.view.clips = vec![id];
        s.app.session.project.tracks[0].clips[0].fade_out = 0.3;
        s.app.open_silence();
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("2 parts stay, 1.4 seconds are taken out");
        s.click("Cut");
        let got: Vec<_> = s.clips(0).iter().map(|c| (c.start, c.offset, c.len)).collect();
        for (a, b) in got.iter().zip([(1.42, 0.42, 1.28), (3.42, 2.42, 1.28)]) {
            assert!((a.0 - b.0).abs() < 0.011 && (a.1 - b.1).abs() < 0.011 && (a.2 - b.2).abs() < 0.021, "{got:?}");
        }
        assert_eq!((got.len(), s.app.view.clips.len()), (2, 2));
        assert!(s.app.dialog.is_none() && s.clips(0).iter().all(|c| c.fade_in > 0.0 && c.fade_out > 0.0 && c.fade_out < 0.01));
        (0..3).for_each(|_| s.frame(vec![]));
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!((s.clips(0).len(), s.clips(0)[0].id, s.clips(0)[0].fade_out), (1, id, 0.3));
        // With fades of the wanted length.
        s.app.view.clips = vec![id];
        s.app.open_silence();
        s.app.quiet.fade = 0.25;
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("Fade both ends");
        s.click("Cut");
        let fades: Vec<_> = s.clips(0).iter().map(|c| (c.fade_in, c.fade_out)).collect();
        assert_eq!(fades, [(0.25, 0.25); 2]);
    }

    #[test]
    fn every_screen_draws_in_every_theme_and_language() {
        let mut s = with_two_tracks();
        s.app.session.catalog = vec![PluginInfo { path: "a.vst3".into(), cid: String::new(), name: "Tuner".into(), vendor: "Maker".into(), category: "Fx|Pitch".into() }];
        for (language, theme) in [("en", 0), ("vi", 1), ("en", 2)] {
            crate::i18n::set_language(language);
            s.app.theme = s.app.themes[theme].clone();
            s.app.theme.apply(&s.ctx);
            for page in settings::Page::ALL {
                s.app.dialog = Some(Dialog::Settings);
                s.app.page = page;
                (0..2).for_each(|_| s.frame(vec![]));
            }
            s.app.page = settings::Page::Overview;
            for dialog in [Dialog::Settings, Dialog::Plugins(Chain::Master), Dialog::LinkApp, Dialog::Export, Dialog::Silence, Dialog::Harmony, Dialog::Split, Dialog::Store, Dialog::Master, Dialog::Recover, Dialog::Confirm(Pending::New)] {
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
    fn a_track_is_sent_to_a_bus_from_its_menu() {
        let mut s = with_two_tracks();
        s.click("Add bus");
        let bus = s.app.session.project.buses().next().unwrap();
        let (bus, name) = (bus.id, bus.name.clone());
        let sends = |s: &Screen| s.app.session.project.tracks[0].sends.iter().map(|t| t.to).collect::<Vec<_>>();
        // The names of the track in the header and of the bus in the menu, which is drawn last.
        let choose = |s: &mut Screen, item: &str| {
            s.app.view.track = None;
            let track = s.app.session.project.tracks[0].name.clone();
            let at = s.texts.iter().filter(|(t, _)| *t == track).min_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1.center();
            s.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                s.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
            }
            (0..3).for_each(|_| s.frame(vec![]));
            let at = s.find("Send");
            s.frame(vec![Event::PointerMoved(at)]);
            (0..30).for_each(|_| s.frame(vec![]));
            let at = s.texts.iter().rfind(|(t, _)| t == item).unwrap().1.center();
            s.frame(vec![Event::PointerMoved(at)]);
            s.button(at, true);
            s.button(at, false);
            s.key(Key::Escape, Modifiers::NONE);
            (0..30).for_each(|_| s.frame(vec![]));
        };
        choose(&mut s, &name);
        assert_eq!(sends(&s), [bus]);
        choose(&mut s, &name);
        assert!(sends(&s).is_empty());
        choose(&mut s, "New bus");
        let new = s.app.session.project.buses().last().unwrap().id;
        assert!(new != bus && sends(&s) == [new]);
    }

    #[test]
    fn effects_and_buses_can_be_added_and_undone() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        for kind in crate::fx::ALL {
            s.app.add_effect(Chain::Track(id), &mixer::Pick::Builtin(kind), None);
            s.frame(vec![]);
        }
        (0..3).for_each(|_| s.frame(vec![]));
        assert_eq!(s.app.open_fx.len(), crate::fx::ALL.len());
        s.click("Add bus");
        let bus = s.app.session.project.buses().next().unwrap().id;
        s.app.session.project.tracks[0].sends.push(crate::model::SendTo { to: bus, db: -6.0 });
        s.app.view.track = Some(id);
        (0..3).for_each(|_| s.frame(vec![]));
        assert_eq!(s.app.session.project.tracks[0].plugins.len(), crate::fx::ALL.len());
        for _ in 0..crate::fx::ALL.len() + 3 {
            s.key(Key::Z, Modifiers::COMMAND);
        }
        s.frame(vec![]);
        assert!(s.app.session.project.tracks[0].plugins.is_empty() && s.app.open_fx.is_empty());
    }

    #[test]
    fn tools_and_groups_of_clips() {
        let mut s = with_two_tracks();
        let at = s.find("take");
        // Split under the pointer, then select both halves with a box.
        s.key(Key::Num2, Modifiers::NONE);
        s.click("take");
        assert_eq!(s.clips(0).len(), 2);
        s.key(Key::Num1, Modifiers::NONE);
        let lane = s.app.view.width;
        s.drag(at + vec2(lane * 0.5, 40.0), vec2(-lane * 0.5 - 40.0, -30.0));
        assert_eq!(s.app.view.clips.len(), 2);
        // Both move together and keep their distance.
        let gap = s.clips(0)[1].start - s.clips(0)[0].start;
        s.drag(at + vec2(60.0, 0.0), vec2(120.0, 0.0));
        assert_eq!(s.clips(0)[0].start, 3.0);
        assert_eq!(s.clips(0)[1].start - s.clips(0)[0].start, gap);
        // Copy to the second track.
        s.frame(vec![Event::Copy]);
        s.app.view.track = Some(s.app.session.project.tracks[1].id);
        s.app.session.seek(0.0);
        s.frame(vec![Event::Paste("take".into())]);
        s.frame(vec![]);
        assert_eq!(s.clips(1).iter().map(|c| c.start).collect::<Vec<_>>(), [0.0, gap]);
        s.key(Key::Num4, Modifiers::NONE);
        // Otherwise the name in the inspector would be found first.
        s.app.view.clips.clear();
        s.frame(vec![]);
        s.click("take");
        assert_eq!(s.app.session.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.muted).count(), 1);
        s.key(Key::M, Modifiers::NONE);
        s.key(Key::M, Modifiers::NONE);
        assert_eq!(s.app.session.project.markers.len(), 1);
    }

    #[test]
    fn settings_pages_open_by_clicking() {
        let mut s = with_two_tracks();
        s.click("Settings");
        // The box is measured in its first frames.
        (0..20).for_each(|_| s.frame(vec![]));
        for (page, content) in [("Shortcuts", "Play or stop"), ("Audio device", "Driver type"), ("Language", "English"), ("About", "Le Tien Dung"), ("Overview", "Not connected")] {
            s.click(page);
            s.frame(vec![]);
            s.find(content);
        }
        s.key(Key::Escape, Modifiers::NONE);
        assert!(s.app.dialog.is_none());
    }

    #[test]
    fn title_bar_changes_looks_and_language() {
        let mut s = with_two_tracks();
        let first = s.app.theme.name.clone();
        s.click(icon::SUN);
        assert!(!s.app.theme.dark);
        s.click(icon::MOON);
        assert_eq!(s.app.theme.name, first);
        s.click("EN");
        (0..10).for_each(|_| s.frame(vec![]));
        s.click("Tiếng Việt");
        s.frame(vec![]);
        s.find("Tệp");
        s.app.set_language(&s.ctx.clone(), "en".into());
        // Settings are saved with each frame; the next test starts from them.
        s.frame(vec![]);
    }

    #[test]
    fn every_language_can_be_read() {
        let mut s = with_two_tracks();
        let ctx = s.ctx.clone();
        for (code, name) in crate::i18n::languages() {
            s.app.set_language(&ctx, code.clone());
            s.frame(vec![]);
            s.app.dialog = Some(Dialog::Settings);
            (0..3).for_each(|_| s.frame(vec![]));
            s.app.dialog = None;
            for text in crate::i18n::texts().into_iter().chain([name.as_str()]) {
                for font in [FontId::proportional(12.0), theme::strong(12.0)] {
                    let lacks: String = text.chars().filter(|c| *c != '\n' && !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
                    assert!(lacks.is_empty(), "{code}: {lacks:?} in {text:?}");
                }
            }
            // The menus still fit beside the name of the project.
            let last = s.texts.iter().find(|(t, _)| t == tr("Settings")).unwrap().1;
            assert!(last.right() < 460.0, "{code}: {last:?}");
        }
        s.app.set_language(&ctx, "en".into());
        s.frame(vec![]);
    }

    #[test]
    fn other_fonts_can_be_used() {
        let mut s = with_two_tracks();
        for font in ["Arial", "Cambria", "Bahnschrift", theme::SEGOE] {
            s.app.session.config.font = font.into();
            s.app.install_font(&s.ctx.clone());
            assert_eq!(s.app.session.config.font, font);
            (0..2).for_each(|_| s.frame(vec![]));
            s.find("File");
        }
        s.app.session.config.font = crate::fonts::INTER.into();
        s.app.install_font(&s.ctx.clone());
        s.app.page = settings::Page::Themes;
        s.app.dialog = Some(Dialog::Settings);
        (0..20).for_each(|_| s.frame(vec![]));
        s.click(crate::fonts::INTER);
        (0..10).for_each(|_| s.frame(vec![]));
        s.click("Arial");
        assert_eq!(s.app.session.config.font, "Arial");
        (0..10).for_each(|_| s.frame(vec![]));
        s.click("Default font");
        assert_eq!(s.app.session.config.font, crate::fonts::INTER);
        s.app.session.config.font = "No such font".into();
        s.app.install_font(&s.ctx.clone());
        assert_eq!(s.app.session.config.font, crate::fonts::INTER);
        s.frame(vec![]);
    }

    #[test]
    fn the_old_default_font_gives_way_once() {
        use crate::session::Config;
        let read = |text: &str| serde_json::from_str::<Config>(text).unwrap().renew();
        assert_eq!(Config::default().font, crate::fonts::INTER);
        assert_eq!(read(r#"{"font":"Segoe UI"}"#).font, crate::fonts::INTER);
        assert_eq!(read(r#"{"font":"Arial"}"#).font, "Arial");
        // Chosen since then, it stays.
        let mut c = read(r#"{"font":"Segoe UI"}"#);
        c.font = theme::SEGOE.into();
        assert_eq!(read(&serde_json::to_string(&c).unwrap()).font, theme::SEGOE);
    }

    #[test]
    fn scroll_bars_move_the_view() {
        let mut s = with_two_tracks();
        for _ in 0..12 {
            s.app.session.project.add_track();
        }
        s.app.session.project.tracks[0].clips[0].start = 600.0;
        (0..3).for_each(|_| s.frame(vec![]));
        let bar = |s: &Screen, wide: bool| s.app.view.bars[usize::from(!wide)];
        let across = bar(&s, true);
        s.drag(across.left_center() + vec2(12.0, 0.0), vec2(300.0, 0.0));
        let left = s.app.view.left;
        assert!(left > 60.0, "{left}");
        let down = bar(&s, false);
        s.drag(down.center_top() + vec2(0.0, 12.0), vec2(0.0, 2000.0));
        assert!(s.app.view.top > 100.0);
        assert_eq!(s.app.view.left, left);
        s.drag(bar(&s, true).left_center() + vec2(2.0, 0.0), vec2(-2000.0, 0.0));
        assert_eq!(s.app.view.left, 0.0);
    }

    #[test]
    fn an_effect_is_removed_on_the_track() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        for kind in [crate::fx::Kind::Eq, crate::fx::Kind::Reverb] {
            s.app.session.add_builtin(Chain::Track(id), kind);
        }
        // Then the header of the track is the only place that shows them.
        (s.app.show_inspector, s.app.show_mixer, s.app.show_browser) = (false, false, false);
        (0..3).for_each(|_| s.frame(vec![]));
        let names = |s: &Screen| s.app.session.project.tracks[0].plugins.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        let all = names(&s);
        let at = s.find(&all[0]);
        s.frame(vec![Event::PointerMoved(at)]);
        for pressed in [true, false] {
            s.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
        }
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(!s.texts.iter().any(|(t, _)| t == "Rename"), "this is the menu of the effect, not of the track");
        s.click("Remove");
        assert_eq!(names(&s), all[1..]);
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(names(&s), all);
    }

    #[test]
    fn effects_can_be_switched_on_the_track() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        for kind in crate::fx::ALL.into_iter().cycle().take(9) {
            s.app.session.add_builtin(Chain::Track(id), kind);
        }
        s.app.show_inspector = false;
        (0..3).for_each(|_| s.frame(vec![]));
        let name = s.app.session.project.tracks[0].plugins[0].name.clone();
        assert!(s.texts.iter().any(|(t, _)| t.starts_with('+') && t.len() == 2), "{:?}", s.texts);
        let switch = s.find(&name);
        let left = s.texts.iter().find(|(t, _)| *t == name).unwrap().1.left();
        let at = pos2(left - 8.0, switch.y);
        for off in [true, false] {
            s.frame(vec![Event::PointerMoved(at)]);
            s.button(at, true);
            s.button(at, false);
            s.frame(vec![]);
            assert_eq!(s.app.session.project.tracks[0].plugins[0].bypass, off);
        }
    }

    #[test]
    fn effects_are_dragged_to_a_marked_place() {
        use crate::fx::Kind::*;
        let mut s = with_two_tracks();
        let ids: Vec<u64> = s.app.session.project.tracks.iter().map(|t| t.id).collect();
        for kind in [Eq, Compressor, Gate] {
            s.app.session.add_builtin(Chain::Track(ids[0]), kind);
        }
        s.app.show_browser = false;
        (0..3).for_each(|_| s.frame(vec![]));
        let order = |s: &Screen, i: usize| s.app.session.project.tracks[i].plugins.iter().map(|p| p.name.chars().next().unwrap()).collect::<String>();
        // Where the name is shown: 0 inspector, 1 track, 2 mixer.
        let place = |s: &Screen, name: &str, list: usize| {
            let mut all: Vec<Rect> = s.texts.iter().filter(|(t, _)| t == name).map(|(_, r)| *r).collect();
            all.sort_by(|a, b| (a.top() > 450.0, a.left() as i32).partial_cmp(&(b.top() > 450.0, b.left() as i32)).unwrap());
            // The track has no room for the last of three.
            assert!(all.len() == 3 || list != 1, "{name} {all:?}");
            all[list.min(all.len() - 1)]
        };
        let drag = |s: &mut Screen, from: Pos2, to: Pos2| {
            s.frame(vec![Event::PointerMoved(from)]);
            s.button(from, true);
            s.frame(vec![Event::PointerMoved(from + vec2(0.0, 9.0))]);
            s.frame(vec![Event::PointerMoved(to)]);
            s.frame(vec![]);
            s.button(to, false);
            (0..3).for_each(|_| s.frame(vec![]));
        };
        assert_eq!(order(&s, 0), "ECG");
        for list in [0, 2] {
            // Up in front of the first, then back behind the last.
            let (from, to) = (place(&s, "Gate", list), place(&s, "Equalizer", list));
            drag(&mut s, from.center(), to.center_top() - vec2(0.0, 3.0));
            assert_eq!(order(&s, 0), "GEC", "{list}");
            let (from, to) = (place(&s, "Gate", list), place(&s, "Compressor", list));
            drag(&mut s, from.center(), to.center_bottom() + vec2(0.0, 3.0));
            assert_eq!(order(&s, 0), "ECG", "{list}");
        }
        // Sideways on the track.
        let (from, to) = (place(&s, "Equalizer", 1), place(&s, "Compressor", 1));
        drag(&mut s, from.center(), to.right_center() + vec2(-2.0, 0.0));
        assert_eq!(order(&s, 0), "CEG");
        assert!(s.app.session.can_undo() && s.app.open_fx.is_empty());
        // Onto the other track, which has none yet.
        let from = place(&s, "Equalizer", 1);
        let name = s.texts.iter().filter(|(t, _)| t == "Track 2").min_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1;
        let to = pos2(s.app.view.bars[0].center().x, name.center().y);
        drag(&mut s, from.center(), to);
        assert_eq!((order(&s, 0), order(&s, 1)), ("CG".into(), "E".into()));
    }

    #[test]
    fn auto_gain_lifts_a_quiet_track() {
        let mut s = with_two_tracks();
        let path = std::env::temp_dir().join(format!("taperoom-quiet-{}.wav", std::process::id()));
        let spec = hound::WavSpec { channels: 1, sample_rate: 48000, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        (0..48000).for_each(|i| w.write_sample((i as f32 * 0.05).sin() * 0.1).unwrap());
        w.finalize().unwrap();
        s.app.session.import(path.clone(), 0.0);
        for _ in 0..400 {
            s.frame(vec![]);
            if !s.app.session.importing() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let t = s.app.session.project.tracks.iter().find(|t| t.clips.iter().any(|c| c.source == path)).unwrap().id;
        s.app.auto_gain(t);
        let _ = std::fs::remove_file(&path);
        // From -20 dB to -6 dB.
        let gain = s.app.session.project.track_mut(t).unwrap().gain_db;
        assert!((gain - 14.0).abs() < 0.1, "{gain}");
    }

    #[test]
    fn transport_stands_still() {
        let mut s = with_two_tracks();
        for scale in [1.0, 1.25, 1.5, 1.75] {
            for width in [1360.0, 1361.0, 1707.0, 1706.67, 1501.3] {
                s.size = vec2(width, 820.0);
                s.ctx.set_pixels_per_point(scale);
                (0..4).for_each(|_| s.frame(vec![]));
                let at = s.find("Tempo");
                for i in 0..40 {
                    s.app.session.seek(i as f64 * 1.37);
                    s.frame(vec![]);
                    assert_eq!(s.find("Tempo"), at, "scale {scale}, width {width}, frame {i}");
                }
            }
        }
    }

    #[test]
    fn a_track_is_renamed_only_on_a_double_click() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        s.app.session.project.tracks[0].name = "Lead one".into();
        (0..2).for_each(|_| s.frame(vec![]));
        // The header is the leftmost place on the timeline that shows the name.
        let at = s.texts.iter().filter(|(t, _)| *t == "Lead one").min_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1.center();
        s.frame(vec![Event::PointerMoved(at)]);
        s.button(at, true);
        s.button(at, false);
        (0..60).for_each(|_| s.frame(vec![]));
        assert!(s.app.view.rename.is_none());
        assert_eq!(s.app.view.track, Some(id));
        for _ in 0..2 {
            s.button(at, true);
            s.button(at, false);
        }
        (0..2).for_each(|_| s.frame(vec![]));
        assert!(s.app.view.rename.as_ref().unwrap().is(Place::Header, id));
        s.frame(vec![Event::Text("Choir".into())]);
        s.key(Key::Enter, Modifiers::NONE);
        (0..2).for_each(|_| s.frame(vec![]));
        assert!(s.app.view.rename.is_none());
        assert_eq!(s.app.session.project.tracks[0].name, "Choir");
    }

    #[test]
    fn a_bus_can_be_renamed() {
        let mut s = with_two_tracks();
        s.click("Add bus");
        // Long enough for the next clicks not to count as the same series.
        (0..40).for_each(|_| s.frame(vec![]));
        let id = s.app.session.project.buses().next().unwrap().id;
        let name = |s: &Screen| s.app.session.project.buses().next().unwrap().name.clone();
        let old = name(&s);
        for (end, expected) in [(Key::Escape, old.as_str()), (Key::Enter, "Room")] {
            // The strip is drawn below everything else that shows the name.
            let at = s.texts.iter().filter(|(t, _)| *t == old).max_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1.center();
            s.frame(vec![Event::PointerMoved(at)]);
            for _ in 0..2 {
                s.button(at, true);
                s.button(at, false);
            }
            (0..2).for_each(|_| s.frame(vec![]));
            assert_eq!(s.app.view.rename.as_ref().unwrap().id, id);
            s.frame(vec![Event::Text("Room".into())]);
            s.key(end, Modifiers::NONE);
            (0..60).for_each(|_| s.frame(vec![]));
            assert!(s.app.view.rename.is_none());
            assert_eq!(name(&s), expected);
        }
    }

    #[test]
    fn effects_tab_edits_in_place() {
        let mut s = with_two_tracks();
        s.app.show_mixer = false;
        s.app.show_browser = false;
        let id = s.app.view.track.unwrap();
        s.app.session.config.effects_tab = true;
        (0..3).for_each(|_| s.frame(vec![]));
        let slots = |s: &mut Screen| s.app.session.chain_mut(Chain::Track(id)).unwrap().clone();
        // The empty tab offers every effect.
        s.click("Compressor");
        s.click("Compressor");
        assert_eq!(slots(&mut s).len(), 1);
        assert!(s.app.open_fx.is_empty(), "no window opens");
        (0..40).for_each(|_| s.frame(vec![]));
        let shown = |s: &Screen, t: &str| s.texts.iter().any(|(x, _)| x == t);
        assert!(!shown(&s, "Threshold"));
        s.click("Compressor");
        assert!(shown(&s, "Threshold"));
        // Turn a knob, which sits under its name.
        let before = slots(&mut s)[0].params.clone();
        let knob = s.find("Threshold") + vec2(0.0, 28.0);
        s.drag(knob, vec2(0.0, -30.0));
        assert!(slots(&mut s)[0].params[0] > before[0]);
        // Every kind fits the narrow panel.
        for kind in crate::fx::ALL {
            s.app.session.chain_mut(Chain::Track(id)).unwrap().clear();
            s.app.session.add_builtin(Chain::Track(id), kind);
            (0..3).for_each(|_| s.frame(vec![]));
            let right = s.app.view.bars[0].left();
            let wide = s.texts.iter().filter(|(_, r)| r.left() < 200.0 && r.top() > 100.0).find(|(_, r)| r.right() > right);
            assert!(wide.is_none(), "{kind:?}: {wide:?}");
            assert!(shown(&s, kind.name()));
        }
    }

    #[test]
    fn menus_are_in_the_middle_of_the_title_bar() {
        let mut s = with_two_tracks();
        let mut heights = vec![];
        for compact in [false, true] {
            s.app.session.config.compact = compact;
            (0..3).for_each(|_| s.frame(vec![]));
            let height = titlebar::height(&s.app.theme);
            for name in ["File", "Settings"] {
                let off = s.find(name).y - height / 2.0;
                assert!(off.abs() <= 1.0, "{name} is {off} off, compact: {compact}");
            }
            heights.push(height);
        }
        assert!(heights[1] < heights[0]);
    }

    #[test]
    fn gradient_themes_and_the_compact_look_draw() {
        let mut s = with_two_tracks();
        let tall = s.app.view.bars[0].top();
        for name in ["Aurora", "Sunset", "Dawn"] {
            s.app.theme = theme::built_in().into_iter().find(|t| t.name == name).unwrap();
            for _ in 0..200 {
                s.frame(vec![]);
                if s.app.theme.glass.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(s.app.theme.glass.is_some() && s.app.theme.lights.is_some(), "{name}");
        }
        s.app.session.config.compact = true;
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(s.app.view.bars[0].top() > tall, "more room for tracks");
        s.app.theme = Theme::default();
        (0..2).for_each(|_| s.frame(vec![]));
        assert!(s.app.theme.glass.is_none() && s.app.theme.compact);
        // The page of settings opens without a picture.
        s.app.dialog = Some(Dialog::Settings);
        s.app.page = settings::Page::Wallpaper;
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("Add a folder");
    }

    #[test]
    fn effects_look_like_devices_where_the_theme_says_so() {
        let mut s = with_two_tracks();
        s.app.theme = theme::built_in().into_iter().find(|t| t.hardware).unwrap();
        let id = s.app.session.project.tracks[0].id;
        for kind in crate::fx::ALL {
            s.app.session.chain_mut(Chain::Track(id)).unwrap().clear();
            s.app.session.add_builtin(Chain::Track(id), kind);
            let uid = s.app.session.chain_mut(Chain::Track(id)).unwrap()[0].uid;
            s.app.open_fx = vec![uid];
            (0..4).for_each(|_| s.frame(vec![]));
            // The name in the first line, above every control.
            let name = kind.name();
            let band = s.texts.iter().rfind(|(t, _)| *t == name).unwrap_or_else(|| panic!("{name} has no name")).1;
            let last = kind.params().last().unwrap().name;
            assert!(s.texts.iter().any(|(t, r)| t == last && r.top() > band.bottom()), "{name}: {last}");
        }
        assert!(s.app.theme.art.is_some());
        s.app.theme = Theme::default();
        (0..2).for_each(|_| s.frame(vec![]));
        assert!(s.app.theme.art.is_none());
    }

    #[test]
    fn only_the_free_part_of_a_track_number_offers_to_drag() {
        let mut s = with_two_tracks();
        let at = |s: &mut Screen, pos: Pos2| {
            (0..2).for_each(|_| s.frame(vec![Event::PointerMoved(pos)]));
            s.cursor
        };
        let head = |s: &Screen, text: &str| s.texts.iter().find(|(t, r)| t == text && r.left() > 222.0 && r.top() > 100.0).unwrap().1.center();
        for text in ["M", "S", "R", "A", "In 1"] {
            let pos = head(&s, text);
            assert_eq!(at(&mut s, pos), CursorIcon::Default, "{text}");
        }
        let number = head(&s, "1");
        assert_eq!(at(&mut s, number), CursorIcon::Grab);
        let below = head(&s, "A") - vec2(0.0, 20.0);
        assert_eq!(at(&mut s, below), CursorIcon::Grab);
    }

    #[test]
    fn inspector_sections_fold() {
        let all = format!("EFFECTS ({})", crate::fx::ALL.len());
        let mut s = with_two_tracks();
        s.app.show_mixer = false;
        s.app.show_browser = false;
        let id = s.app.session.project.tracks[0].id;
        for kind in crate::fx::ALL {
            s.app.session.add_builtin(Chain::Track(id), kind);
        }
        (0..3).for_each(|_| s.frame(vec![]));
        let shown = |s: &Screen, t: &str| s.texts.iter().any(|(x, r)| x == t && r.left() < 200.0);
        assert!(shown(&s, "Reverb") && shown(&s, "Volume"));
        s.click("EFFECTS");
        assert!(!shown(&s, "Reverb") && shown(&s, &all));
        // "Track" is also a menu; the title is further down.
        let at = s.texts.iter().filter(|(t, _)| t == "Track").max_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap().1.center();
        s.frame(vec![Event::PointerMoved(at)]);
        s.button(at, true);
        s.button(at, false);
        s.frame(vec![]);
        assert!(!shown(&s, "Volume"));
        s.app.session.config.folded.clear();
        s.frame(vec![]);
        assert!(shown(&s, "Reverb") && shown(&s, "Volume"));
    }

    #[test]
    fn dragging_past_the_edge_scrolls() {
        let mut s = with_two_tracks();
        s.app.view.snap = false;
        let bars = s.app.view.bars[0];
        let ruler = pos2(bars.left() + 300.0, s.find("Tempo").y + 55.0);
        s.frame(vec![Event::PointerMoved(ruler)]);
        s.button(ruler, true);
        s.frame(vec![Event::PointerMoved(ruler + vec2(20.0, 0.0))]);
        s.frame(vec![Event::PointerMoved(pos2(bars.right() + 60.0, ruler.y))]);
        (0..60).for_each(|_| s.frame(vec![]));
        let (left, at) = (s.app.view.left, s.app.session.position());
        assert!(left > 3.0, "{left}");
        let edge = left + s.app.view.width as f64 / s.app.view.zoom;
        assert!((at - edge).abs() < 0.5, "{at} {edge}");
        // And back to the beginning.
        s.frame(vec![Event::PointerMoved(pos2(bars.left() - 100.0, ruler.y))]);
        (0..120).for_each(|_| s.frame(vec![]));
        assert_eq!((s.app.view.left, s.app.session.position()), (0.0, 0.0));
        s.button(ruler, false);

        // A clip moves on with the view and does not jump.
        let clip = s.find("take");
        s.frame(vec![Event::PointerMoved(clip)]);
        s.button(clip, true);
        s.frame(vec![Event::PointerMoved(clip + vec2(30.0, 0.0))]);
        s.frame(vec![Event::PointerMoved(pos2(bars.right() + 40.0, clip.y))]);
        (0..30).for_each(|_| s.frame(vec![]));
        let start = s.clips(0)[0].start;
        let expected = s.app.view.left + 1.0 + (bars.right() + 40.0 - clip.x) as f64 / s.app.view.zoom;
        assert!(s.app.view.left > 1.0 && (start - expected).abs() < 0.3, "{start} {expected}");
        s.button(clip, false);
    }

    #[test]
    fn strip_names_stay_above_the_scroll_bar() {
        let mut s = Screen::new();
        s.app.begin(crate::templates::Template::StudioBand.project());
        (0..5).for_each(|_| s.frame(vec![]));
        let lowest = |s: &Screen, name: &str| s.texts.iter().filter(|(t, _)| t == name).map(|(_, r)| r.center().y).fold(0.0, f32::max);
        let (kick, master) = (lowest(&s, "Kick"), lowest(&s, "Master"));
        let last = s.app.session.project.tracks[1].id;
        assert!((kick - master).abs() < 0.6, "{kick} {master}");
        // Few tracks need no bar, and the names go down again.
        s.app.session.project.tracks.retain(|t| t.id == last);
        (0..5).for_each(|_| s.frame(vec![]));
        assert!(lowest(&s, "Snare") > kick + 3.0);
        s.app.begin(Project::default());
    }

    #[test]
    fn live_template_lifts_a_quiet_microphone() {
        let mut s = Screen::new();
        let mut peak = |loud: f32| {
            let mut p = crate::templates::Template::Live.project();
            p.tracks[0].mute = true;
            assert_eq!(p.tracks[1].plugins.len(), 4);
            s.app.begin(p);
            s.frame(vec![]);
            s.app.session.mix_peak((0..96_000).map(|i| ((i % 240) as f32 / 120.0 - 1.0) * loud * (i as f32 / 2400.0).min(1.0)).collect())
        };
        let (quiet, normal, loud) = (peak(0.05), peak(0.3), peak(0.9));
        println!("live peaks {quiet} {normal} {loud}");
        assert!(quiet > 0.6 && normal >= quiet - 0.01 && loud < 0.9, "{quiet} {normal} {loud}");
        s.app.begin(Project::default());
    }

    #[test]
    fn a_search_can_be_cleared() {
        let mut s = with_two_tracks();
        s.click("Search");
        s.frame(vec![Event::Text("reverb".into())]);
        (0..2).for_each(|_| s.frame(vec![]));
        let listed = |s: &Screen, name: &str| s.texts.iter().any(|(t, r)| t == name && r.left() > 900.0);
        assert!(listed(&s, "Reverb") && !listed(&s, "Gate"));
        s.click(icon::CLOSE);
        (0..2).for_each(|_| s.frame(vec![]));
        assert_eq!(s.app.find_effect, "");
        assert!(listed(&s, "Gate"));
        // The field still has the keyboard.
        s.frame(vec![Event::Text("gate".into())]);
        assert_eq!(s.app.find_effect, "gate");
    }

    #[test]
    fn studio_templates_mix_without_clipping() {
        // Two seconds of a buzzing tone in bursts, about as loud as a good take.
        let voice: Vec<f32> = (0..96_000)
            .map(|i| if i / 12_000 % 2 == 0 { ((i % 240) as f32 / 120.0 - 1.0) * 0.35 } else { 0.0 })
            .collect();
        let mut s = Screen::new();
        for t in crate::templates::STUDIO {
            s.app.begin(t.project());
            s.frame(vec![]);
            let peak = s.app.session.mix_peak(voice.clone());
            println!("{t:?} peak {peak}");
            // The limiter holds the sum at -1 dB.
            assert!(peak > 0.3 && peak < 0.9, "{t:?} {peak}");
            // One singer alone does not reach it.
            let mut alone = t.project();
            alone.master_plugins.pop();
            alone.tracks.iter_mut().for_each(|x| x.mute = x.kind == crate::model::Kind::Audio && x.name != "Lead vocal");
            s.app.begin(alone);
            s.frame(vec![]);
            let peak = s.app.session.mix_peak(voice.clone());
            println!("{t:?} lead peak {peak}");
            assert!(peak > 0.3 && peak < 0.95, "{t:?} {peak}");
        }
        s.app.begin(Project::default());
    }

    #[test]
    fn start_screen_opens_templates_and_recent_projects() {
        let mut s = with_two_tracks();
        let file = std::env::temp_dir().join(format!("taperoom-recent-{}.taperoom", std::process::id()));
        assert!(s.app.session.save(file.clone()));
        s.app.proceed(Pending::Start);
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(!s.texts.iter().any(|(t, _)| t == "Tempo" || t == "File"));
        s.click("Band");
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(!s.app.start && !s.app.session.unsaved());
        assert!(s.app.session.project.tracks.iter().any(|t| t.name == "Kick"));
        s.find("Tempo");
        s.app.proceed(Pending::Start);
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("Just now");
        s.click(file.file_stem().unwrap().to_str().unwrap());
        (0..3).for_each(|_| s.frame(vec![]));
        assert_eq!(s.app.session.path.as_deref(), Some(file.as_path()));
        assert_eq!(s.clips(0).len(), 1);
        // A file that is gone stays on the start screen and can be removed.
        std::fs::remove_file(&file).unwrap();
        s.app.proceed(Pending::Start);
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("File not found");
        s.click(file.file_stem().unwrap().to_str().unwrap());
        assert!(s.app.start);
        s.app.session.config.recent.clear();
        s.frame(vec![]);
    }

    #[test]
    fn each_project_keeps_its_place() {
        let mut s = with_two_tracks();
        let file = |n: u32| std::env::temp_dir().join(format!("taperoom-zoom-{n}-{}.taperoom", std::process::id()));
        assert!(s.app.session.save(file(1)));
        s.key(Key::Plus, Modifiers::NONE);
        let near = s.app.view.zoom;
        assert!(near > 60.0);
        s.app.view.left = 1.5;
        s.app.view.top = 20.0;
        // Low enough for the tracks not to fit.
        s.size.y = 420.0;
        (0..3).for_each(|_| s.frame(vec![]));
        assert_eq!(s.app.view.top, 20.0);
        // Looking closer is no change to the project.
        assert!(!s.app.session.unsaved() && !s.app.session.can_undo());
        // A copy under a new name begins with the same zoom and then has its own.
        assert!(s.app.session.save(file(2)));
        s.frame(vec![]);
        (0..4).for_each(|_| s.key(Key::Minus, Modifiers::NONE));
        let far = s.app.view.zoom;
        assert!(far < 60.0);
        s.app.proceed(Pending::New);
        s.frame(vec![]);
        assert_eq!((s.app.view.zoom, s.app.view.left, s.app.view.top), (60.0, 0.0, 0.0));
        assert!(s.app.open_path(file(1)));
        (0..3).for_each(|_| s.frame(vec![]));
        assert_eq!((s.app.view.zoom, s.app.view.left, s.app.view.top), (near, 1.5, 20.0));
        assert!(s.app.open_path(file(2)));
        s.frame(vec![]);
        assert_eq!(s.app.view.zoom, far);
        // It is on disk for the next start.
        let config: crate::session::Config = crate::session::read_json("config.json");
        assert!((config.places[0].1.zoom - far).abs() < 1e-9 && (config.places[1].1.zoom - near).abs() < 1e-9);
        (1..=2).for_each(|n| std::fs::remove_file(file(n)).unwrap());
        (s.app.session.config.recent, s.app.session.config.places) = Default::default();
        s.frame(vec![]);
    }

    #[test]
    fn stopping_returns_to_the_start_if_wanted() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut s = with_two_tracks();
        let shared = s.app.session.shared.clone();
        let rate = s.app.session.rate() as f64;
        let run = |s: &mut Screen, from: f64, to: f64| {
            s.app.session.seek(from);
            // As if a device were there to play.
            s.app.session.started_at(from);
            shared.playing.store(true, Relaxed);
            shared.pos.store((to * rate) as i64, Relaxed);
            s.frame(vec![]);
        };
        run(&mut s, 2.0, 90.0);
        s.key(Key::Space, Modifiers::NONE);
        shared.playing.store(false, Relaxed);
        assert!((s.app.session.position() - 90.0).abs() < 0.01, "off at first");
        s.app.session.config.return_on_stop = true;
        run(&mut s, 2.0, 90.0);
        assert!(s.app.view.left > 60.0);
        s.key(Key::Space, Modifiers::NONE);
        shared.playing.store(false, Relaxed);
        assert!((s.app.session.position() - 2.0).abs() < 0.01);
        assert!(s.app.view.left < 2.0, "the start is seen again");
        // Going elsewhere while it plays makes that the start.
        run(&mut s, 2.0, 5.0);
        s.app.session.seek(8.0);
        shared.pos.store((9.0 * rate) as i64, Relaxed);
        s.key(Key::Space, Modifiers::NONE);
        shared.playing.store(false, Relaxed);
        assert!((s.app.session.position() - 8.0).abs() < 0.01);
        s.app.session.config.return_on_stop = false;
        s.frame(vec![]);
    }

    #[test]
    fn the_playhead_follows_the_pointer() {
        let mut s = with_two_tracks();
        // Zoomed out so far that only bars have lines, 52 pixels apart.
        s.app.view.zoom = 26.0;
        (0..2).for_each(|_| s.frame(vec![]));
        let bar = s.app.view.bars[0];
        let y = s.find("0:00").y;
        let at = |x: f32| pos2(bar.left() + x, y);
        s.frame(vec![Event::PointerMoved(at(100.0))]);
        s.button(at(100.0), true);
        for x in 100..260 {
            s.frame(vec![Event::PointerMoved(at(x as f32))]);
            let shown = s.app.session.position() * 26.0;
            assert!((shown - x as f64).abs() < 0.1, "pointer {x}, playhead {shown}");
        }
        s.button(at(259.0), false);
        // Or only from bar to bar, if wanted.
        s.app.session.config.snap_playhead = true;
        s.frame(vec![Event::PointerMoved(at(230.0))]);
        s.button(at(230.0), true);
        s.button(at(230.0), false);
        assert!((s.app.session.position() - 8.0).abs() < 0.01, "{}", s.app.session.position());
        s.app.session.config.snap_playhead = false;
        s.frame(vec![]);
    }

    #[test]
    fn the_program_stays_open_while_it_plays() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut s = with_two_tracks();
        s.app.session.project.bpm = 90.0;
        s.app.session.shared.playing.store(true, Relaxed);
        s.frame(vec![]);
        s.app.request(Pending::Quit);
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("Stop playing before closing TapeRoom.");
        assert!(s.app.dialog.is_none());
        // A driver that hangs must not keep it open for ever.
        s.app.session.stop();
        s.frame(vec![]);
        s.app.request(Pending::Quit);
        assert!(s.app.dialog == Some(Dialog::Confirm(Pending::Quit)));
        s.app.session.shared.playing.store(false, Relaxed);
    }

    #[test]
    fn the_video_window_opens_where_it_was_left() {
        let film = |s: &mut Screen| {
            let mut p = Project::default();
            p.video = Some(crate::model::VideoClip { path: "missing.mp4".into(), start: 0.0, len: 10.0 });
            s.app.begin(p);
            (0..5).for_each(|_| s.frame(vec![]));
        };
        let place = |s: &Screen| s.ctx.memory(|m| m.area_rect(Id::unique("video window"))).unwrap();
        let mut s = Screen::new();
        s.app.session.config.video_place = None;
        film(&mut s);
        assert!(s.app.session.config.video_place.is_none());
        let first = place(&s);
        s.drag(first.left_top() + vec2(100.0, 10.0), vec2(-200.0, -60.0));
        s.drag(place(&s).right_bottom() - vec2(1.0, 1.0), vec2(150.0, 90.0));
        let left = place(&s);
        assert!((left.left() - first.left() + 200.0).abs() < 2.0 && (left.width() - first.width() - 150.0).abs() < 3.0, "{first:?} {left:?}");
        let kept = s.app.session.config.video_place;
        drop(s);

        // The next time the program first shows itself in a smaller size.
        let mut s = Screen::new();
        s.app.session.config.video_place = kept;
        let full = std::mem::replace(&mut s.size, vec2(700.0, 500.0));
        film(&mut s);
        assert!(place(&s) != left);
        s.size = full;
        (0..5).for_each(|_| s.frame(vec![]));
        let now = place(&s);
        assert!((now.min - left.min).length() < 1.0 && (now.size() - left.size()).length() < 1.0, "{left:?} {now:?}");
        assert_eq!(s.app.session.config.video_place, kept);
        s.app.session.config.video_place = None;
    }

    #[test]
    fn an_update_is_offered_and_waits_for_the_music() {
        use crate::update::State;
        use std::sync::atomic::Ordering::Relaxed;
        let answer = |v: &str| crate::update::tests::found(v);
        let mut s = with_two_tracks();
        s.app.show_start();
        s.app.updater.set(State::Found(answer("9.8.7")));
        (0..3).for_each(|_| s.frame(vec![]));
        s.click("Update to 9.8.7");
        (0..3).for_each(|_| s.frame(vec![]));
        for text in ["TapeRoom 9.8.7 is available.", "Download", "What's new in 9.8.7", "Better", "What's new in 1.1.0"] {
            s.find(text);
        }
        s.app.updater.set(State::Fetching(answer("9.8.7"), 0.5));
        (0..2).for_each(|_| s.frame(vec![]));
        s.app.updater.set(State::Ready(answer("9.8.7"), "no such file.exe".into()));
        (0..2).for_each(|_| s.frame(vec![]));
        // Playing goes on, whatever is clicked.
        s.app.session.shared.playing.store(true, Relaxed);
        s.frame(vec![]);
        s.click("Install and restart");
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("Stop playing before closing TapeRoom.");
        s.app.session.shared.playing.store(false, Relaxed);
        s.app.updater.set(State::Failed("no network".into()));
        (0..2).for_each(|_| s.frame(vec![]));
        s.find("no network");
    }

    #[test]
    fn the_store_sells_and_looks_after_an_add_on() {
        use crate::{stems::About, store::{State, tests::on_sale as offer}};
        let mut s = with_two_tracks();
        s.app.dialog = Some(Dialog::Store);
        let mut show = |here: Option<&str>, version: &str, on_sale: bool, failed: Option<&str>, sees: &[&str], not: &[&str]| {
            let mut offer = offer();
            if !on_sale {
                offer.buy.clear();
            }
            offer.version = version.into();
            let here = here.map(|l| About { missing: 0, version: "1.0.0".into(), licence: l.into() });
            s.app.store.set(State { offers: vec![offer], here, work: None, failed: failed.map(Into::into) });
            (0..3).for_each(|_| s.frame(vec![]));
            sees.iter().for_each(|t| assert!(s.texts.iter().any(|x| x.0 == *t), "{t} is missing"));
            not.iter().for_each(|t| assert!(!s.texts.iter().any(|x| x.0 == *t), "{t} is shown"));
        };
        show(None, "", false, None, &["Coming soon."], &["Activate", "Remove"]);
        show(None, "1.0.0", true, Some("no luck"), &["$9", "Buy for $9", "Activate", "no luck"], &["Remove", "Coming soon."]);
        show(Some("none"), "1.0.0", true, None, &["Buy for $9", "Activate", "Remove"], &["Take the key off", "Update to 1.0.0"]);
        show(Some("ok"), "1.1.0", true, None, &["Update to 1.1.0", "Take the key off", "Remove"], &["Buy for $9", "Activate"]);
        show(Some("open"), "", false, None, &["Remove"], &["Coming soon.", "Take the key off", "Activate"]);
        // Only what is on this computer.
        s.click("Installed");
        (0..2).for_each(|_| s.frame(vec![]));
        s.find("Voice separation");
        s.app.store.set(State { offers: vec![offer()], here: None, work: None, failed: None });
        (0..2).for_each(|_| s.frame(vec![]));
        s.find("Nothing installed yet.");
        assert!(!s.texts.iter().any(|t| t.0 == "Buy for $9"));
    }

    #[test]
    fn news_are_shown_once_after_an_update() {
        let mut s = Screen::new();
        s.app.session.config.look_for_updates = false;
        s.app.session.config.version_seen = String::new();
        s.app.greet(true);
        assert!(s.app.dialog.is_none());
        s.app.session.config.version_seen = "1.0.0".into();
        s.app.greet(false);
        assert!(s.app.dialog == Some(Dialog::Settings) && s.app.page == settings::Page::Updates);
        s.app.dialog = None;
        s.app.greet(false);
        assert!(s.app.dialog.is_none());
        s.app.session.config.look_for_updates = true;
    }

    #[test]
    fn close_leads_to_the_start_screen() {
        let mut s = with_two_tracks();
        for name in ["File", "Close"] {
            s.click(name);
            (0..3).for_each(|_| s.frame(vec![]));
        }
        assert!(s.app.start && s.clips(0).is_empty() && s.app.session.path.is_none());
        // Changes are not thrown away without asking.
        s.app.begin(Project::default());
        s.app.session.project.bpm = 90.0;
        (0..3).for_each(|_| s.frame(vec![]));
        for name in ["File", "Close"] {
            s.click(name);
            (0..3).for_each(|_| s.frame(vec![]));
        }
        assert!(!s.app.start && s.app.session.project.bpm == 90.0);
        s.click("Don't save");
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(s.app.start);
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
        s.drag(at, vec2(120.0, 69.0));
        assert!(s.clips(0).is_empty());
        assert_eq!(s.clips(1)[0].start, 3.0);
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.clips(0)[0].start, 1.0);
        s.key(Key::Y, Modifiers::COMMAND);
        assert_eq!(s.clips(1)[0].start, 3.0);

        s.app.session.seek(5.0);
        s.key(Key::S, Modifiers::NONE);
        assert_eq!(s.clips(1).iter().map(|c| (c.start, c.len)).collect::<Vec<_>>(), [(3.0, 2.0), (5.0, 2.0)]);
        s.app.view.clips = vec![s.clips(1)[0].id];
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

    #[test]
    fn parts_of_takes_are_chosen_by_dragging() {
        let mut s = with_two_tracks();
        let t = &mut s.app.session.project.tracks[0];
        let first = t.clips[0].clone();
        t.takes = vec![Clip { id: 901, name: "Take 1".into(), ..first.clone() }, Clip { id: 902, name: "Take 2".into(), source: "other.wav".into(), ..first }];
        (0..2).for_each(|_| s.frame(vec![]));
        s.click(icon::LAYERS);
        assert!(s.app.session.project.tracks[0].show_takes);
        let y = s.find("Take 2").y;
        let left = s.app.view.bars[0].left();
        // Seconds 2 to 3 at 60 pixels each.
        s.drag(pos2(left + 120.0, y), vec2(60.0, 0.0));
        let mut c = s.clips(0).to_vec();
        c.sort_by(|a, b| a.start.total_cmp(&b.start));
        assert_eq!(c.len(), 3, "{c:?}");
        assert_eq!(c[1].source.to_str(), Some("other.wav"));
        assert!((c[1].start - 2.0).abs() < 0.01 && (c[1].end() - 3.0).abs() < 0.01);
        s.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(s.clips(0).len(), 1);
    }

    #[test]
    fn work_left_behind_is_offered() {
        let mut s = with_two_tracks();
        let mut project = Project::default();
        project.bpm = 63.0;
        let copy = crate::recovery::Copy { path: None, project, takes: vec![] };
        s.app.leftovers = vec![crate::recovery::Leftover { file: "gone.json".into(), when: std::time::SystemTime::now(), copy }];
        s.app.dialog = Some(Dialog::Recover);
        (0..10).for_each(|_| s.frame(vec![]));
        s.click("Recover");
        assert_eq!(s.app.session.project.bpm, 63.0);
        assert!(s.app.session.unsaved() && s.app.dialog.is_none());
    }

    #[test]
    fn automation_is_drawn_with_the_mouse() {
        let mut s = with_two_tracks();
        s.app.view.track = Some(s.app.session.project.tracks[0].id);
        s.key(Key::A, Modifiers::NONE);
        (0..2).for_each(|_| s.frame(vec![]));
        let lane = |s: &Screen| s.app.session.project.tracks[0].lanes[0].clone();
        assert_eq!(lane(&s).target, crate::model::Target::Volume);
        // The lane is as high as its name and buttons, to the right of them.
        let y = s.texts.iter().filter(|(t, _)| t == "Volume").map(|(_, r)| r.center()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap().y;
        s.app.view.snap = false;
        for x in [500.0, 700.0] {
            s.frame(vec![Event::PointerMoved(pos2(x, y))]);
            s.button(pos2(x, y), true);
            s.button(pos2(x, y), false);
        }
        let before = lane(&s).points;
        assert_eq!(before.len(), 2);
        s.drag(pos2(700.0, y), vec2(60.0, 14.0));
        let after = lane(&s).points;
        assert!(after.len() == 2 && after[1].time > before[1].time + 0.8 && after[1].value < before[1].value - 0.2, "{after:?}");
        // Dragging from an empty place adds a point there.
        s.drag(pos2(600.0, y), vec2(0.0, -10.0));
        assert_eq!(lane(&s).points.len(), 3);
        // A lane goes with its effect.
        let (a, b) = (s.app.session.project.tracks[0].id, s.app.session.project.tracks[1].id);
        s.app.add_effect(Chain::Track(a), &mixer::Pick::Builtin(crate::fx::Kind::Reverb), None);
        let uid = s.app.session.project.tracks[0].plugins[0].uid;
        s.app.add_lane(a, crate::model::Target::Param { uid, id: 0 }, "Reverb: Size".into());
        s.frame(vec![]);
        s.find("Reverb: Size");
        s.app.session.move_effect(uid, Chain::Track(b), 0);
        s.frame(vec![]);
        assert_eq!(s.app.session.project.tracks.iter().map(|t| t.lanes.len()).collect::<Vec<_>>(), [1, 1]);
        s.app.session.project.tracks[1].plugins.clear();
        s.frame(vec![]);
        assert!(s.app.session.project.tracks[1].lanes.is_empty());
    }

    #[test]
    fn a_moved_fader_is_written_down() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        s.app.toggle_lanes(id);
        s.app.session.project.tracks[0].lanes[0].write = true;
        let shared = s.app.session.shared.clone();
        let at = |s: &mut Screen, t: f64| {
            shared.playing.store(true, std::sync::atomic::Ordering::Relaxed);
            shared.pos.store((t * s.app.session.rate() as f64) as i64, std::sync::atomic::Ordering::Relaxed);
            s.frame(vec![]);
        };
        at(&mut s, 0.0);
        at(&mut s, 0.5);
        assert!(s.app.session.project.tracks[0].lanes[0].points.is_empty(), "nothing was touched");
        s.app.session.project.tracks[0].volume_db = -12.0;
        at(&mut s, 0.6);
        at(&mut s, 0.7);
        at(&mut s, 0.8);
        let points = &s.app.session.project.tracks[0].lanes[0].points;
        assert!(!points.is_empty() && points.last().unwrap().time > 0.79);
        let level = |p: &crate::model::Point| crate::model::volume_at(p.value);
        assert!((points[0].time - 0.5).abs() < 0.01 && level(&points[0]).abs() < 0.01, "{points:?}");
        assert!(points.len() == 3 && points[1..].iter().all(|p| (level(p) + 12.0).abs() < 0.01), "{points:?}");
    }

    #[test]
    fn presets_chains_and_templates_are_kept() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        s.app.add_effect(Chain::Track(id), &mixer::Pick::Builtin(crate::fx::Kind::Reverb), None);
        s.app.open_fx.clear();
        s.app.session.project.tracks[0].plugins[0].params[0] = 77.0;
        let uid = s.app.session.project.tracks[0].plugins[0].uid;
        for what in [Naming::Preset(uid), Naming::Chain(Chain::Track(id)), Naming::Template] {
            s.app.ask_name(what);
            s.app.naming = "Big hall".into();
            (0..2).for_each(|_| s.frame(vec![]));
            s.click("Save");
            assert!(s.app.dialog.is_none());
        }
        s.app.session.project.tracks[0].plugins[0].params[0] = 10.0;
        s.app.preset_wish(uid, effects::PresetWish::Use(0));
        assert_eq!(s.app.session.project.tracks[0].plugins[0].params[0], 77.0);
        let slots = s.app.presets.chains[0].slots.clone();
        s.app.session.add_chain(Chain::Master, &slots);
        assert_eq!(s.app.session.project.master_plugins.len(), 1);
        s.app.show_start();
        (0..3).for_each(|_| s.frame(vec![]));
        s.click("Big hall");
        let p = &s.app.session.project;
        assert!(p.tracks.len() == 2 && p.tracks[0].clips.is_empty() && p.tracks[0].plugins[0].params[0] == 77.0);
        assert!(!s.app.start && s.app.session.path.is_none());
    }

    #[test]
    fn keys_switch_effects() {
        let mut s = with_two_tracks();
        let id = s.app.session.project.tracks[0].id;
        s.app.view.track = Some(id);
        for kind in [crate::fx::Kind::Reverb, crate::fx::Kind::Delay] {
            s.app.session.add_builtin(Chain::Track(id), kind);
        }
        let off = |s: &Screen| s.app.session.project.tracks[0].plugins.iter().map(|p| p.bypass).collect::<Vec<_>>();
        s.key(Key::Num2, Modifiers::ALT);
        assert_eq!(off(&s), [false, true]);
        s.key(Key::Num0, Modifiers::ALT);
        assert_eq!(off(&s), [true, true]);
        s.key(Key::Num0, Modifiers::ALT);
        assert_eq!(off(&s), [false, false]);
        assert_eq!(s.app.view.tool, Tool::Select);
    }

    #[test]
    fn a_group_folds_and_a_tempo_change_moves_the_grid() {
        let mut s = with_two_tracks();
        let ids: Vec<u64> = s.app.session.project.tracks.iter().map(|t| t.id).collect();
        let g = s.app.session.project.add_group();
        ids.iter().for_each(|id| s.app.session.project.set_group(*id, Some(g)));
        (0..3).for_each(|_| s.frame(vec![]));
        let shown = |s: &Screen| s.app.view.rows.len();
        assert_eq!(shown(&s), 2);
        let fold = s.find("Group 1") - vec2(37.0, 0.0);
        s.drag(fold, Vec2::ZERO);
        s.frame(vec![]);
        assert_eq!(shown(&s), 0);
        s.drag(fold, Vec2::ZERO);
        s.frame(vec![]);
        assert_eq!(shown(&s), 2);

        // 120 to begin with, 60 from the third bar.
        s.app.session.project.add_tempo(4.1);
        s.app.session.project.set_tempo(4.1, 60.0);
        (0..3).for_each(|_| s.frame(vec![]));
        s.find("60.0");
        s.app.view.grid = 0;
        let p = &s.app.session.project;
        assert_eq!(p.tempos[0].beat, 8.0);
        let step = s.app.view.snapped(6.02, p, false);
        assert!((step - 6.0).abs() < 1e-9, "{step}");
        assert_eq!(s.app.view.snapped(6.02, p, true), 6.02);
    }

    #[test]
    fn a_frozen_track_is_released_with_a_click() {
        let mut s = with_two_tracks();
        let p = &mut s.app.session.project;
        let imprint = p.imprint(&p.tracks[0]);
        p.tracks[0].frozen = Some(crate::model::Frozen { path: "frozen.wav".into(), imprint });
        (0..3).for_each(|_| s.frame(vec![]));
        assert!(s.app.session.project.tracks[0].frozen.is_some());
        s.click("Frozen");
        assert!(s.app.session.project.tracks[0].frozen.is_none());
    }
}
