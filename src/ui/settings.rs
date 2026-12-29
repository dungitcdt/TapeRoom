//! Settings: a list of pages on the left, the chosen page on the right.

use super::theme::{Theme, strong};
use super::timeline::child;
use super::widgets::*;
use super::{App, dialogs, hardware};
use crate::applink::{self, LinkState};
use crate::i18n::{self, tr, trf};
use crate::session::config_dir;
use eframe::egui::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Overview,
    Audio,
    AppAudio,
    Plugins,
    Themes,
    Wallpaper,
    Language,
    Shortcuts,
    Updates,
    About,
}

impl Page {
    pub const ALL: [Page; 10] = [Page::Overview, Page::Audio, Page::AppAudio, Page::Plugins, Page::Themes, Page::Wallpaper, Page::Language, Page::Shortcuts, Page::Updates, Page::About];

    fn look(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Page::Overview => (icon::HOME, tr("Overview"), tr("How TapeRoom is set up")),
            Page::Audio => (icon::SPEAKER, tr("Audio device"), tr("The sound card used for recording and listening")),
            Page::AppAudio => (icon::LINK, tr("App audio"), tr("Bring the sound of another program into the project")),
            Page::Plugins => (icon::PLUG, tr("Plugins"), tr("VST3 effects found on this computer")),
            Page::Themes => (icon::PALETTE, tr("Theme"), tr("Colours and font of the whole window")),
            Page::Wallpaper => (icon::PICTURE, tr("Wallpaper"), tr("A picture behind the whole window")),
            Page::Language => (icon::GLOBE, tr("Language"), tr("Changes at once, without a restart")),
            Page::Shortcuts => (icon::KEYBOARD, tr("Shortcuts"), tr("Keys that work anywhere in the main window")),
            Page::Updates => (icon::REFRESH, tr("What's new"), tr("Updates, and what each version brought")),
            Page::About => (icon::INFO, tr("About"), tr("The program and who made it")),
        }
    }
}

const SIZE: Vec2 = vec2(800.0, 540.0);
const LIST: f32 = 184.0;

impl App {
    pub fn settings(&mut self, ctx: &Context) {
        let theme = self.theme.clone();
        let size = SIZE.min(ctx.content_rect().size() - vec2(40.0, 2.0 * super::titlebar::height(&theme) + 12.0));
        let mut close = false;
        let frame = Frame::window(&ctx.global_style()).inner_margin(0).corner_radius(8);
        let modal = Modal::new(Id::unique("settings")).frame(frame).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let list = rect.with_max_x(rect.left() + LIST);
            let edge = f32::from(hardware::EDGE);
            let p = ui.painter();
            p.rect_filled(rect, 8, hardware::shell(&theme));
            let plate = Rect::from_min_max(pos2(list.right(), rect.top() + edge), rect.max - Vec2::splat(edge));
            p.add(hardware::face(p, &theme, plate, 6, hardware::plate(&theme)));
            let mut left = child(ui, "pages", list.shrink2(vec2(8.0, 12.0)), list);
            self.page_list(&mut left, &theme);

            let area = Rect::from_min_max(pos2(list.right() + 26.0, rect.top() + 20.0), rect.max - vec2(14.0, 12.0));
            let mut right = child(ui, ("page", self.page as u8), area, rect);
            let (_, name, about) = self.page.look();
            right.label(RichText::new(name).font(strong(18.0)));
            right.label(RichText::new(about).color(*theme.text_dim));
            right.add_space(12.0);
            ScrollArea::vertical().auto_shrink([false, false]).show(&mut right, |ui| {
                ui.set_width(ui.available_width() - 14.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                self.page(ui, &theme);
            });
            close = close_button(ui, &theme, Rect::from_min_size(rect.right_top() + vec2(-36.0, 8.0), vec2(28.0, 24.0)));
        });
        if close || modal.should_close() {
            self.dialog = None;
        }
    }

    fn page_list(&mut self, ui: &mut Ui, theme: &Theme) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.label(RichText::new(tr("Settings")).font(strong(13.5)));
        });
        ui.add_space(8.0);
        for page in Page::ALL {
            let group = match page {
                Page::Audio => Some(tr("Sound")),
                Page::Themes => Some(tr("Appearance")),
                Page::Shortcuts => Some(tr("Help")),
                _ => None,
            };
            if let Some(name) = group {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(name).font(strong(10.5)).color(*theme.text_dim));
                });
            }
            let on = self.page == page;
            let (glyph, name, _) = page.look();
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
            r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
            let p = ui.painter();
            if on || r.hovered() || r.has_focus() {
                p.rect_filled(rect, 4, if on { *theme.control } else { theme.control.gamma_multiply(0.5) });
            }
            p.text(pos2(rect.left() + 16.0, rect.center().y), Align2::CENTER_CENTER, glyph, super::theme::icons(13.0), if on { theme.on_panel(theme.accent) } else { *theme.text });
            let font = if on { strong(12.0) } else { FontId::proportional(12.0) };
            level(p, pos2(rect.left() + 32.0, rect.center().y), name, font, *theme.text);
            if r.clicked() {
                self.page = page;
            }
        }
    }

    fn page(&mut self, ui: &mut Ui, theme: &Theme) {
        match self.page {
            Page::Overview => self.overview(ui, theme),
            Page::Audio => self.audio_page(ui),
            Page::AppAudio => self.link_page(ui),
            Page::Plugins => self.plugins_page(ui, theme),
            Page::Themes => {
                self.size_picker(ui);
                self.font_picker(ui, theme);
                ui.add_space(8.0);
                self.theme_picker(ui, theme);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(tr("Make a theme from this one")).on_hover_text(tr("Saves the colours to a file you can edit.")).clicked() {
                        self.export_theme();
                    }
                    if ui.button(tr("Reload themes and languages")).clicked() {
                        self.load_custom(ui.ctx());
                    }
                });
            }
            Page::Wallpaper => self.wallpaper_page(ui, theme),
            Page::Language => {
                let current = self.session.config.language.clone();
                for (code, name) in i18n::languages() {
                    if ui.radio(code == current, name).clicked() {
                        self.set_language(ui.ctx(), code);
                    }
                }
            }
            Page::Shortcuts => shortcuts(ui, theme),
            Page::Updates => self.updates_page(ui, theme),
            Page::About => about(ui, theme),
        }
    }

    fn overview(&mut self, ui: &mut Ui, theme: &Theme) {
        let audio = match &self.session.audio {
            Some(a) => {
                let ms = a.latency().iter().sum::<usize>() as f64 * 1000.0 / a.rate as f64;
                let kind = if self.session.config.audio.backend == crate::audio::Backend::Asio { "ASIO" } else { "WASAPI" };
                (Some(true), format!("{kind}, {} kHz, {}", a.rate as f64 / 1000.0, trf("Latency {} ms", &[&format!("{ms:.1}")])))
            }
            None => (Some(false), tr("No audio device").to_string()),
        };
        let link = match &self.session.link {
            Some(l) => {
                let name = applink::App::label(&l.exe);
                match l.state() {
                    LinkState::Connected => (Some(true), trf("Connected to {}.", &[&name])),
                    LinkState::Waiting => (None, trf("Waiting for {} to start.", &[&name])),
                    LinkState::Failed => (Some(false), l.error()),
                    LinkState::Blocked => (Some(false), l.advice().0),
                }
            }
            None => (None, tr("Not connected").to_string()),
        };
        let count = self.session.catalog.len();
        let plugins = if count == 0 { (None, tr("No VST3 plugins listed yet.").into()) } else { (Some(true), trf("{} effects ready", &[&count])) };
        let frame = Frame::new().fill(*theme.header).corner_radius(6).stroke(super::theme::hair(*theme.outline));
        frame.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, (page, (good, text))) in [(Page::Audio, audio), (Page::AppAudio, link), (Page::Plugins, plugins)].into_iter().enumerate() {
                let (glyph, name, _) = page.look();
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{name}: {text}")));
                let p = ui.painter().with_clip_rect(rect);
                if r.hovered() || r.has_focus() {
                    p.rect_filled(rect.shrink(2.0), 5, *theme.control);
                }
                if i > 0 {
                    p.hline(rect.x_range().shrink(14.0), rect.top(), super::theme::hair(theme.text_dim.gamma_multiply(0.4)));
                }
                let tile = Rect::from_center_size(pos2(rect.left() + 32.0, rect.center().y), Vec2::splat(32.0));
                p.rect_filled(tile, 5, *theme.control);
                p.text(tile.center(), Align2::CENTER_CENTER, glyph, super::theme::icons(15.0), *theme.text);
                let x = tile.right() + 12.0;
                p.text(pos2(x, rect.center().y - 9.0), Align2::LEFT_CENTER, name, strong(12.5), *theme.text);
                let dot = match good {
                    Some(true) => *theme.play,
                    Some(false) => *theme.record,
                    None => *theme.text_dim,
                };
                p.circle_filled(pos2(x + 3.0, rect.center().y + 9.0), 3.0, dot);
                p.text(pos2(x + 12.0, rect.center().y + 9.0), Align2::LEFT_CENTER, text, FontId::proportional(11.5), *theme.text_dim);
                p.text(rect.right_center() - vec2(20.0, 0.0), Align2::CENTER_CENTER, icon::NEXT, super::theme::icons(10.0), *theme.text_dim);
                if r.clicked() {
                    self.page = page;
                }
            }
        });
        ui.add_space(10.0);
        ui.label(RichText::new(tr("Theme")).font(strong(13.0)));
        self.theme_picker(ui, theme);
    }

    /// Small pictures of the app, one per theme.
    fn theme_picker(&mut self, ui: &mut Ui, theme: &Theme) {
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            for t in &self.themes {
                let on = t.name == self.theme.name;
                let (rect, r) = ui.allocate_exact_size(vec2(172.0, 124.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &t.name));
                let picture = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(164.0, 96.0));
                preview(&ui.painter().with_clip_rect(picture.intersect(ui.clip_rect())), t, picture);
                let ring = if on { Some(*theme.accent) } else if r.hovered() || r.has_focus() { Some(*theme.text_dim) } else { None };
                if let Some(c) = ring {
                    ui.painter().rect_stroke(picture.expand(3.0), 7, Stroke::new(super::theme::px(2.0), c), StrokeKind::Inside);
                }
                let font = if on { strong(11.5) } else { FontId::proportional(11.5) };
                ui.painter().text(pos2(picture.center().x, rect.bottom() - 9.0), Align2::CENTER_CENTER, &t.name, font, *theme.text);
                if r.clicked() {
                    chosen = Some(t.clone());
                }
            }
        });
        if let Some(t) = chosen {
            self.set_theme(ui.ctx(), t);
        }
    }

    fn size_picker(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new(tr("Layout")).font(strong(12.5)));
        let compact = &mut self.session.config.compact;
        ui.horizontal(|ui| {
            ui.radio_value(compact, false, tr("Standard"));
            ui.radio_value(compact, true, tr("Compact")).on_hover_text(tr("Smaller buttons, rows and margins leave more room for the tracks."));
        });
    }

    fn wallpaper_page(&mut self, ui: &mut Ui, theme: &Theme) {
        use super::wallpaper::{Effects, TYPES, Texture};
        let set = &mut self.session.config.wallpaper;
        ui.checkbox(&mut set.on, tr("Show a wallpaper"));
        ui.horizontal(|ui| {
            if ui.button(tr("Add pictures")).clicked()
                && let Some(files) = rfd::FileDialog::new().add_filter(tr("Pictures"), &TYPES).pick_files()
            {
                set.on = true;
                set.now = files[0].clone();
                files.into_iter().for_each(|f| if !set.pictures.contains(&f) { set.pictures.push(f) });
            }
            if ui.button(tr("Add a folder")).clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
                && !set.pictures.contains(&dir)
            {
                set.on = true;
                set.pictures.push(dir);
            }
            if ui.add_enabled(set.on && self.canvas.files.len() > 1, Button::new(tr("Next picture"))).clicked() {
                self.canvas.next();
            }
        });
        if set.pictures.is_empty() {
            ui.label(RichText::new(tr("One picture stays, several take turns, and a folder gives every picture in it.")).color(*theme.text_dim));
        }
        let mut remove = None;
        for (i, path) in set.pictures.iter().enumerate() {
            ui.horizontal(|ui| {
                if tool_button(ui, theme, Glyph::Font(icon::CLOSE), None, vec2(20.0, 18.0), &trf("Take {} out of the wallpapers", &[&path.display()])).clicked() {
                    remove = Some(i);
                }
                ui.add(Label::new(path.display().to_string()).truncate());
            });
        }
        if let Some(i) = remove {
            set.pictures.remove(i);
        }
        if set.pictures.is_empty() {
            set.on = false;
        }
        if let (true, Some(why)) = (set.on, &self.canvas.trouble) {
            ui.label(RichText::new(why).color(*theme.record));
        }
        ui.separator();
        ui.add_enabled_ui(set.on, |ui| {
            let line = |ui: &mut Ui, name: &str, add: &mut dyn FnMut(&mut Ui)| {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(150.0, 20.0), Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(150.0);
                        ui.label(name);
                    });
                    add(ui);
                });
            };
            line(ui, tr("Style"), &mut |ui| {
                for (name, look) in Effects::styles() {
                    let look = Effects { fit: set.effects.fit, ..look };
                    if ui.selectable_label(set.effects == look, name).clicked() {
                        set.effects = look;
                    }
                }
            });
            line(ui, tr("Change the picture"), &mut |ui| {
                let name = |n: u32| match n {
                    0 => tr("Never").to_string(),
                    n => trf("Every {} min", &[&n]),
                };
                dropdown(ui, theme, &name(set.every), 110.0, tr("Change the picture"), |ui| {
                    for n in [0, 1, 5, 15, 30, 60, 180] {
                        ui.selectable_value(&mut set.every, n, name(n));
                    }
                });
                ui.checkbox(&mut set.shuffle, tr("Shuffle"));
            });
            let e = &mut set.effects;
            line(ui, tr("Picture fit"), &mut |ui| {
                ui.radio_value(&mut e.fit, false, tr("Fill the window"));
                ui.radio_value(&mut e.fit, true, tr("Whole picture"));
            });
            let sliders = [
                (tr("Opacity"), &mut e.opacity, 10),
                (tr("Dim"), &mut e.dim, 0),
                (tr("Blur"), &mut e.blur, 0),
                (tr("Accent tint"), &mut e.tint, 0),
                (tr("Dark edges"), &mut e.vignette, 0),
                (tr("Film grain"), &mut e.grain, 0),
            ];
            for (name, value, least) in sliders {
                line(ui, name, &mut |ui| drop(slider(ui, theme, value, least..=100, 1.0, Some((0, " %")))));
            }
            line(ui, tr("Texture"), &mut |ui| {
                let name = |t: Texture| match t {
                    Texture::None => tr("None"),
                    Texture::Grid => tr("Grid"),
                    Texture::Dots => tr("Dots"),
                    Texture::Lines => tr("Lines"),
                    Texture::Diagonal => tr("Diagonal"),
                };
                dropdown(ui, theme, name(e.texture), 84.0, tr("Texture"), |ui| {
                    for t in [Texture::None, Texture::Grid, Texture::Dots, Texture::Lines, Texture::Diagonal] {
                        ui.selectable_value(&mut e.texture, t, name(t));
                    }
                });
                ui.add_enabled_ui(e.texture != Texture::None, |ui| slider(ui, theme, &mut e.strength, 1..=100, 1.0, Some((0, " %"))));
            });
            line(ui, tr("Panel opacity"), &mut |ui| {
                slider(ui, theme, &mut set.cover, 30..=100, 1.0, Some((0, " %"))).on_hover_text(tr("How much of the picture the panels cover"));
            });
            ui.checkbox(&mut e.frost, tr("Frosted panels")).on_hover_text(tr("The picture is blurred behind the panels and stays sharp behind the timeline."));
            ui.checkbox(&mut e.readable, tr("Keep text readable")).on_hover_text(tr("Dims a picture more when text would be hard to read on it."));
            ui.checkbox(&mut e.gray, tr("Black and white"));
        });
    }

    fn font_picker(&mut self, ui: &mut Ui, theme: &Theme) {
        if self.fonts.is_empty() {
            self.fonts = crate::fonts::families();
        }
        let mut chosen = None;
        ui.add_space(4.0);
        ui.label(RichText::new(tr("Font")).font(strong(12.5)));
        ui.horizontal(|ui| {
            let current = self.session.config.font.clone();
            let search = Id::unique("search font");
            ComboBox::from_id_salt("font").close_behavior(PopupCloseBehavior::CloseOnClickOutside).selected_text(&current).width(260.0).height(280.0).show_ui(ui, |ui| {
                let mut text: String = ui.data(|d| d.get_temp(search)).unwrap_or_default();
                search_field(ui, &self.theme, &mut text, tr("Search"), 240.0);
                let wanted = text.to_lowercase();
                for name in self.fonts.iter().filter(|n| n.to_lowercase().contains(&wanted)) {
                    if ui.selectable_label(*name == current, name).clicked() {
                        chosen = Some(name.clone());
                        text.clear();
                        ui.close();
                    }
                }
                ui.data_mut(|d| d.insert_temp(search, text));
            });
            if current != crate::fonts::INTER && ui.button(tr("Default font")).clicked() {
                chosen = Some(crate::fonts::INTER.into());
            }
        });
        ui.label(RichText::new(tr("Fonts of this computer that have every Vietnamese letter.")).color(*theme.text_dim));
        if let Some(name) = chosen {
            self.session.config.font = name;
            self.install_font(ui.ctx());
        }
    }

    pub fn install_font(&mut self, ctx: &Context) {
        if !super::theme::install_fonts(ctx, &self.session.config.font, &self.session.config.language) {
            let name = std::mem::replace(&mut self.session.config.font, crate::fonts::INTER.into());
            super::theme::install_fonts(ctx, crate::fonts::INTER, &self.session.config.language);
            self.session.messages.push(trf("The font {} is not on this computer.", &[&name]));
        }
    }

    fn plugins_page(&mut self, ui: &mut Ui, theme: &Theme) {
        ui.horizontal(|ui| {
            ui.label(trf("{} effects ready", &[&self.session.catalog.len()]));
            if self.session.scanning {
                ui.spinner();
                ui.label(tr("Scanning..."));
            } else if ui.button(tr("Scan again")).clicked() {
                self.session.scan_plugins();
            }
        });
        ui.label(RichText::new(tr("TapeRoom looks in the standard VST3 folder. Instruments and VST2 plugins are not supported.")).color(*theme.text_dim));
        if !self.session.scan_failures.is_empty() {
            ui.label(RichText::new(trf("{} files could not be read", &[&self.session.scan_failures.len()])).font(strong(12.0)));
            for (path, e) in &self.session.scan_failures {
                ui.label(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
            }
        }
        if ui.button(tr("Open settings folder")).clicked() {
            let _ = std::fs::create_dir_all(config_dir());
            dialogs::open_in_windows(config_dir());
        }
    }
}

/// The main window in miniature.
fn preview(p: &Painter, t: &Theme, rect: Rect) {
    let part = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(rect.min + vec2(x0, y0), rect.min + vec2(x1, y1));
    p.rect_filled(rect, 4, *t.background);
    if let [a, b, c, d, ..] = t.gradient[..] {
        let mut m = Mesh::default();
        for (at, color) in [(rect.left_top(), a), (rect.right_top(), b), (rect.right_bottom(), c), (rect.left_bottom(), d)] {
            m.colored_vertex(at, *color);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        p.add(Shape::mesh(m));
    }
    // Surfaces let the gradient through as in the real window.
    let cover = if t.gradient.is_empty() { 1.0 } else { t.cover as f32 / 100.0 };
    p.rect_filled(part(0.0, 0.0, 164.0, 13.0), CornerRadius { nw: 4, ne: 4, sw: 0, se: 0 }, t.toolbar.gamma_multiply(cover));
    p.rect_filled(part(64.0, 3.0, 100.0, 10.0), 1, *t.lcd);
    p.rect_filled(part(68.0, 5.0, 90.0, 8.0), 1, *t.lcd_text);
    p.rect_filled(part(5.0, 4.0, 11.0, 10.0), 1, *t.accent);
    for (i, x) in [44.0, 52.0].into_iter().enumerate() {
        p.circle_filled(rect.min + vec2(x, 6.5), 2.5, if i == 0 { *t.text } else { *t.record });
    }
    for i in 0..3 {
        let y = 15.0 + i as f32 * 14.0;
        let c = t.track(i);
        p.rect_filled(part(0.0, y, 40.0, y + 13.0), 0, t.header.gamma_multiply(cover));
        p.rect_filled(part(0.0, y, 4.0, y + 13.0), 0, c);
        p.rect_filled(part(8.0, y + 5.0, 28.0, y + 8.0), 1, *t.text_dim);
        p.rect_filled(part(41.0, y, 164.0, y + 13.0), 0, t.lane.gamma_multiply(cover * 0.8));
        let (a, b) = [(41.0, 118.0), (62.0, 140.0), (92.0, 156.0)][i];
        p.rect_filled(part(a, y + 1.0, b, y + 12.0), 1, mix(*t.lane, c, 0.45));
        p.rect_filled(part(a, y + 1.0, b, y + 4.0), 1, c);
    }
    p.rect_filled(part(0.0, 58.0, 164.0, 96.0), CornerRadius { nw: 0, ne: 0, sw: 4, se: 4 }, t.panel.gamma_multiply(cover));
    for i in 0..6 {
        let x = 3.0 + i as f32 * 19.0;
        p.rect_filled(part(x, 60.0, x + 17.0, 93.0), 1, mix(*t.header, t.track(i), 0.15));
        p.rect_filled(part(x, 88.0, x + 17.0, 93.0), 1, t.track(i));
        p.rect_filled(part(x + 5.0, 64.0, x + 6.0, 85.0), 0, *t.lcd);
        let knob = 68.0 + (i * 5 % 9) as f32;
        p.rect_filled(part(x + 3.0, knob, x + 8.0, knob + 4.0), 1, *t.text);
        p.rect_filled(part(x + 11.0, knob + 2.0, x + 13.0, 85.0), 0, *t.meter_low);
    }
}

/// The mark and the name of the program.
pub fn brand(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
    let p = ui.painter();
    let mark = Rect::from_min_size(rect.min + vec2(2.0, 6.0), vec2(62.0, 44.0));
    p.rect_filled(mark, 9, *theme.accent);
    for x in [-14.0, 14.0] {
        p.circle_filled(mark.center() + vec2(x, 0.0), 8.2, *theme.panel);
    }
    let x = mark.right() + 16.0;
    p.text(pos2(x, mark.center().y - 10.0), Align2::LEFT_CENTER, "TapeRoom", strong(20.0), *theme.text);
    p.text(pos2(x, mark.center().y + 13.0), Align2::LEFT_CENTER, tr("Multitrack recording for Windows"), FontId::proportional(12.0), *theme.text_dim);
}

fn about(ui: &mut Ui, theme: &Theme) {
    brand(ui, theme);
    let author = env!("CARGO_PKG_AUTHORS");
    Grid::new("about").num_columns(2).spacing(vec2(28.0, 8.0)).show(ui, |ui| {
        for (name, value) in [(tr("Author"), author.to_string()), (tr("Version"), env!("CARGO_PKG_VERSION").into()), (tr("Copyright"), format!("© 2026 {author}"))] {
            ui.label(RichText::new(name).color(*theme.text_dim));
            ui.label(value);
            ui.end_row();
        }
    });
    ui.add_space(10.0);
    // Its licence asks to travel with it.
    CollapsingHeader::new("Inter font - SIL Open Font License 1.1").show(ui, |ui| {
        ui.label(RichText::new(crate::fonts::INTER_LICENSE).size(10.5).color(*theme.text_dim));
    });
}

fn shortcuts(ui: &mut Ui, theme: &Theme) {
    let groups = [
        (tr("Transport"), vec![
            ("Space", tr("Play or stop")),
            ("R", tr("Record")),
            ("Home", tr("Back to start")),
            ("L", tr("Loop on or off")),
            ("P", tr("Record only inside the loop, on or off")),
            (", .", tr("Previous or next marker")),
            ("M", tr("Add marker")),
            ("A", tr("Show or hide the automation of the track")),
            ("Alt+1 - 9", tr("Switch an effect of the track on or off")),
            ("Alt+0", tr("Switch all effects of the track on or off")),
        ]),
        (tr("Edit"), vec![
            ("1 2 3 4", tr("Select, split, erase and mute tools")),
            ("S", tr("Split at playhead")),
            ("X", tr("Crossfade overlaps")),
            ("Ctrl+X  C  V", tr("Cut, copy and paste")),
            ("Ctrl+D", tr("Duplicate")),
            ("Ctrl+M", tr("Mute clip")),
            ("Ctrl+A", tr("Select all clips")),
            ("Ctrl+Z  Y", tr("Undo and redo")),
            ("Delete", tr("Delete clip")),
        ]),
        (tr("With the mouse"), vec![
            ("Alt", tr("Ignore the grid while dragging")),
            ("Ctrl", tr("Copy clips while dragging")),
            ("Shift", tr("Fine steps on knobs and faders")),
            (tr("Double-click"), tr("Reset a knob or fader")),
        ]),
        (tr("View"), vec![
            ("F3  F4  F5  F6", tr("Mixer, inspector, effect browser, lyrics")),
            ("+  -  F", tr("Zoom in, zoom out, show everything")),
            (tr("Ctrl+wheel"), tr("Zoom at the pointer")),
        ]),
    ];
    for (title, rows) in groups {
        ui.add_space(4.0);
        ui.label(RichText::new(title).font(strong(12.5)));
        for (keys, text) in rows {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(104.0, 18.0), Sense::hover());
                let p = ui.painter();
                let g = p.layout_no_wrap(keys.into(), strong(10.5), *theme.text);
                let key = Rect::from_min_size(rect.min, vec2(g.size().x + 12.0, 18.0));
                p.rect_filled(key, 3, *theme.control);
                p.galley(pos2(key.left() + 6.0, key.center().y - g.size().y / 2.0), g, *theme.text);
                ui.label(text);
            });
        }
    }
}
