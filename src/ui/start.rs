//! What the app shows first: recent projects, and templates for a new one.

use super::theme::{Theme, icons, strong};
use super::timeline::child;
use super::widgets::*;
use super::{App, Pending};
use crate::i18n::{tr, trf};
use crate::templates::{self, Template};
use eframe::egui::emath::GuiRounding as _;
use eframe::egui::*;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub struct Recent {
    path: PathBuf,
    /// Time since the last change, or none if the file is gone.
    age: Option<Duration>,
}

const GAP: f32 = 10.0;

fn glyph(t: Template) -> &'static str {
    match t {
        Template::Empty => icon::ADD,
        Template::Vocal => icon::MICROPHONE,
        Template::Karaoke => icon::MUSIC,
        Template::Band => icon::PEOPLE,
        Template::Podcast => icon::CHAT,
        Template::Live => icon::LIVE,
    }
}

fn age_text(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match minutes {
        0 => tr("Just now").into(),
        1..60 => trf("{} min ago", &[&minutes]),
        60..1440 => trf("{} h ago", &[&(minutes / 60)]),
        1440..2880 => tr("Yesterday").into(),
        _ => trf("{} days ago", &[&(minutes / 1440)]),
    }
}

impl App {
    pub fn show_start(&mut self) {
        // Asked once: a file on a sleeping network drive answers slowly.
        let age = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok().map(|t| SystemTime::now().duration_since(t).unwrap_or_default());
        self.recent = self.session.config.recent.iter().map(|p| Recent { path: p.clone(), age: age(p) }).collect();
        self.start = true;
    }

    pub fn start_screen(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let full = ui.available_rect_before_wrap();
        ui.allocate_rect(full, Sense::hover());
        ui.painter().rect_filled(full, 0, *theme.background);
        if let Some(texture) = self.backdrop.texture(ui.ctx(), &theme) {
            // Fill the window and cut off what does not fit.
            let have = texture.resolution_vec2();
            let part = full.size() / (full.size() / have).max_elem() / have;
            let uv = Rect::from_center_size(pos2(0.5, 0.5), part);
            ui.painter().image(texture.id(), full, uv, Color32::WHITE);
        }
        let size = vec2((full.width() - 60.0).min(980.0), (full.height() - 50.0).min(450.0));
        let area = Rect::from_center_size(full.center(), size).round_to_pixels(ui.pixels_per_point());

        // A sheet under everything keeps the text readable on the picture.
        let sheet = area.expand2(vec2(26.0, 22.0));
        let p = ui.painter();
        let shade = Color32::from_black_alpha(if theme.dark { 150 } else { 70 });
        p.add(Shadow { offset: [0, 10], blur: 40, spread: 0, color: shade }.as_shape(sheet, 12));
        p.rect_filled(sheet, 12, theme.panel.gamma_multiply(0.88));
        p.rect_stroke(sheet, 12, super::theme::hair(theme.text_dim.gamma_multiply(0.35)), StrokeKind::Inside);

        let head = area.with_max_y(area.top() + 46.0);
        let p = ui.painter();
        let mark = Rect::from_min_size(head.min + vec2(0.0, 2.0), vec2(42.0, 30.0));
        p.rect_filled(mark, 7, *theme.accent);
        for x in [-9.5, 9.5] {
            p.circle_filled(mark.center() + vec2(x, 0.0), 5.6, *theme.panel);
        }
        p.text(pos2(mark.right() + 14.0, mark.center().y), Align2::LEFT_CENTER, "TapeRoom", strong(22.0), *theme.text);
        let mut right = child(ui, "start settings", head, full);
        right.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("Settings")).clicked() {
                self.open_settings();
            }
        });

        let body = area.with_min_y(head.bottom() + 10.0);
        let split = body.left() + (body.width() * 0.56).round();
        self.template_cards(ui, &theme, body.with_max_x(split - 14.0));
        self.recent_list(ui, &theme, body.with_min_x(split + 14.0));
    }

    fn template_cards(&mut self, ui: &mut Ui, theme: &Theme, area: Rect) {
        title(ui, theme, area, tr("New project"));
        let area = area.with_min_y(area.top() + 30.0);
        let size = vec2((area.width() - GAP) / 2.0, ((area.height() - 2.0 * GAP) / 3.0).min(108.0));
        for (i, t) in templates::ALL.into_iter().enumerate() {
            let min = area.min + vec2((i % 2) as f32 * (size.x + GAP), (i / 2) as f32 * (size.y + GAP));
            let rect = Rect::from_min_size(min, size);
            let r = ui.interact(rect, ui.scope_id().with(("template", i)), Sense::click());
            r.widget_info(|| WidgetInfo::labeled(Role::Button, true, t.name()));
            let p = ui.painter().with_clip_rect(rect);
            let hot = r.hovered() || r.has_focus();
            p.rect_filled(rect, 6, if hot { *theme.control_hover } else { *theme.control });
            p.rect_stroke(rect, 6, super::theme::hair(if hot { *theme.accent } else { theme.text_dim.gamma_multiply(0.35) }), StrokeKind::Inside);
            p.text(rect.min + vec2(24.0, 25.0), Align2::CENTER_CENTER, glyph(t), icons(17.0), *theme.accent);
            p.text(rect.min + vec2(44.0, 25.0), Align2::LEFT_CENTER, t.name(), strong(13.0), *theme.text);
            let about = p.layout(t.about().into(), FontId::proportional(11.5), *theme.text_dim, rect.width() - 28.0);
            p.galley(rect.min + vec2(14.0, 46.0), about, *theme.text_dim);
            if r.clicked() {
                self.begin(t.project());
                // The template needs a program to listen to.
                if t == Template::Live && self.session.config.linked_app.is_empty() {
                    self.open_link();
                }
            }
        }
    }

    fn recent_list(&mut self, ui: &mut Ui, theme: &Theme, area: Rect) {
        title(ui, theme, area, tr("Recent projects"));
        let mut head = child(ui, "start open", area.with_max_y(area.top() + 22.0), area);
        head.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(tr("Open...")).clicked() {
                self.request(Pending::Open);
            }
        });
        let list = area.with_min_y(area.top() + 30.0);
        if self.recent.is_empty() {
            let text = ui.painter().layout(tr("Projects you save or open appear here.").into(), FontId::proportional(12.0), *theme.text_dim, list.width());
            ui.painter().galley(list.min + vec2(0.0, 6.0), text, *theme.text_dim);
            return;
        }
        let (mut open, mut forget) = (None, None);
        let mut ui = child(ui, "recent", list, list);
        ScrollArea::vertical().auto_shrink([false, false]).show(&mut ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, recent) in self.recent.iter().enumerate() {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
                let name = recent.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                let cross = Rect::from_center_size(rect.right_center() - vec2(16.0, 0.0), vec2(22.0, 22.0));
                let c = ui.interact(cross, ui.scope_id().with(("forget", i)), Sense::click());
                c.widget_info(|| WidgetInfo::labeled(Role::Button, true, tr("Remove from this list")));
                let p = ui.painter();
                let hot = r.hovered() || r.has_focus() || c.hovered();
                if hot {
                    p.rect_filled(rect, 5, *theme.control);
                    p.text(cross.center(), Align2::CENTER_CENTER, icon::CLOSE, icons(9.0), if c.hovered() { *theme.text } else { *theme.text_dim });
                }
                let (ink, state) = match recent.age {
                    Some(age) => (*theme.text, age_text(age)),
                    None => (*theme.text_dim, tr("File not found").to_string()),
                };
                let edge = p.text(pos2(rect.right() - 32.0, rect.top() + 13.0), Align2::RIGHT_CENTER, state, FontId::proportional(10.5), *theme.text_dim).left();
                let text = p.with_clip_rect(rect.with_max_x(edge - 8.0).intersect(ui.clip_rect()));
                text.text(pos2(rect.left() + 10.0, rect.top() + 13.0), Align2::LEFT_CENTER, &name, strong(12.5), ink);
                let folder = recent.path.parent().unwrap_or(&recent.path).display().to_string();
                let text = p.with_clip_rect(rect.with_max_x(rect.right() - 32.0).intersect(ui.clip_rect()));
                text.text(pos2(rect.left() + 10.0, rect.top() + 30.0), Align2::LEFT_CENTER, folder, FontId::proportional(10.5), *theme.text_dim);
                if c.clicked() {
                    forget = Some(i);
                } else if r.clicked() {
                    open = Some(recent.path.clone());
                }
                c.on_hover_text(tr("Remove from this list"));
                r.on_hover_text(recent.path.display().to_string());
            }
        });
        if let Some(i) = forget {
            let gone = self.recent.remove(i);
            self.session.config.recent.retain(|p| *p != gone.path);
        }
        if let Some(path) = open {
            self.open_path(path);
        }
    }
}

fn title(ui: &Ui, theme: &Theme, area: Rect, text: &str) {
    ui.painter().text(area.left_top() + vec2(0.0, 11.0), Align2::LEFT_CENTER, text, strong(14.0), *theme.text);
}
