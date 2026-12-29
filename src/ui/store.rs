//! The plugin store: what there is on the left, the chosen plugin on the right.

use super::dialogs::open_in_windows;
use super::hardware;
use super::theme::{Theme, hair, strong};
use super::timeline::child;
use super::widgets::*;
use super::{App, Dialog};
use crate::i18n::{tr, trf};
use crate::store::{Offer, State};
use crate::update::numbers;
use eframe::egui::*;
use std::f32::consts::TAU;

const SIZE: Vec2 = vec2(760.0, 516.0);
const LIST: f32 = 214.0;
/// Text on the page of a plugin.
const TEXT: f32 = 11.5;

/// What is open in the store.
#[derive(Default)]
pub struct Shop {
    /// A place in the list of products.
    chosen: usize,
    /// 0 for everything, 1 for what is on this computer.
    tab: usize,
}

/// How a plugin is presented. Its price and version are in the list of offers.
struct Product {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    glyph: &'static str,
    claim: &'static str,
    about: &'static str,
    /// What to do with it once it is there.
    usage: &'static str,
    points: [(&'static str, &'static str, &'static str); 4],
    needs: [(&'static str, &'static str); 3],
    art: fn(&Painter, &Theme, Rect),
}

/// Another plugin is one more entry here, and one in `store/addons.json`.
fn products() -> Vec<Product> {
    vec![Product {
        id: "stems",
        name: tr("Voice separation"),
        kind: tr("Vocals"),
        glyph: icon::MICROPHONE,
        claim: tr("Splits a song into its voice and its music"),
        about: tr("Takes the voice out of any song. It runs on your own computer, and nothing is uploaded."),
        usage: tr("Installed. Select one clip of a song, then choose to separate the voice."),
        points: [
            (icon::LAYERS, tr("Two tracks"), tr("Voice and music get tracks of their own, in time with the project.")),
            (icon::HOME, tr("On your computer"), tr("Nothing is uploaded, and there is no limit on songs.")),
            (icon::CHECK, tr("Pay once"), tr("One key for two computers. No subscription.")),
            (icon::LIVE, tr("Uses your graphics card"), tr("It works together with the processor. Without one it takes longer.")),
        ],
        needs: [(tr("Free memory"), "3 GB"), (tr("Disk space"), "480 MB"), (tr("Time for a song"), tr("Several minutes"))],
        art: one_becomes_two,
    }]
}

/// A plugin as it stands on this computer.
struct Standing {
    offer: Offer,
    installed: bool,
    /// Installed, and still without a key.
    locked: bool,
}

impl Standing {
    fn of(id: &str, state: &State) -> Self {
        let here = state.here.as_ref().filter(|_| id == "stems");
        Standing { offer: state.offer(id), installed: here.is_some(), locked: here.is_some_and(|h| h.licence == "none") }
    }

    fn ready(&self) -> bool {
        self.installed && !self.locked
    }
}

/// The picture of the voice separation: the waves of a song part into two.
fn one_becomes_two(p: &Painter, theme: &Theme, rect: Rect) {
    let inner = rect.shrink2(vec2(26.0, 0.0));
    let step = 5.0;
    let count = (inner.width() / step) as usize;
    let (voice, music) = (theme.on_display(theme.accent), theme.on_display(theme.solo));
    let song = mix(*theme.lcd, *theme.lcd_text, 0.55);
    for i in 0..=count {
        let u = i as f32 / count as f32;
        let part = ((u - 0.30) / 0.22).clamp(0.0, 1.0);
        let part = part * part * (3.0 - 2.0 * part);
        let x = inner.left() + i as f32 * step;
        // Phrases with breaths between them, over a steady beat.
        let sung = (0.5 + 0.5 * (u * 5.0 * TAU).sin()).powf(0.7) * (0.55 + 0.45 * (i as f32 * 1.9).sin().abs());
        let beat = 0.35 + 0.65 * (1.0 - (i % 7) as f32 / 7.0) * (0.7 + 0.3 * (i as f32 * 0.8).sin().abs());
        let whole = 0.36 * rect.height() * (0.35 + 0.65 * sung.max(beat));
        let half = 0.19 * rect.height();
        for (side, color, own) in [(-1.0, voice, sung), (1.0, music, beat)] {
            let y = rect.center().y + side * part * rect.height() * 0.23;
            let tall = whole + (half * own.max(0.06) - whole) * part;
            let bar = Rect::from_center_size(pos2(x, y), vec2(2.6, 2.0 * tall));
            p.rect_filled(bar, 1, mix(song, color, part));
        }
    }
}

/// A word in a coloured frame, such as "Installed".
fn badge(p: &Painter, right: Pos2, text: &str, color: Color32) -> Rect {
    let font = strong(10.0);
    let width = p.layout_no_wrap(text.into(), font.clone(), color).size().x + 18.0;
    let rect = Rect::from_min_size(right - vec2(width, 10.0), vec2(width, 20.0));
    p.rect(rect, 10, color.gamma_multiply(0.16), hair(color.gamma_multiply(0.6)), StrokeKind::Inside);
    level(p, rect.left_center() + vec2(9.0, 0.0), text, font, color);
    rect
}

impl App {
    pub fn open_store(&mut self) {
        self.store.look(self.session.repaint.clone());
        self.dialog = Some(Dialog::Store);
    }

    /// Separating a voice is worth a button: it is installed or can be bought.
    pub fn can_have_split(&self) -> bool {
        crate::stems::addon().is_some() || self.store.state().offer("stems").on_sale()
    }

    pub fn store_dialog(&mut self, ui: &mut Ui, theme: &Theme) {
        let state = self.store.state();
        let size = SIZE.min(ui.ctx().content_rect().size() - vec2(70.0, 120.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let list = rect.with_max_x(rect.left() + LIST);
        ui.painter().rect_filled(list, theme.rounding + 1, hardware::shell(theme));
        let mut left = child(ui, "products", list.shrink(8.0), list);
        let shown = self.product_list(&mut left, theme, &state);

        let page = rect.with_min_x(list.right() + 16.0);
        let mut right = child(ui, ("product", self.shop.chosen), page, page);
        match shown {
            Some(product) => {
                ScrollArea::vertical().auto_shrink([false, false]).show(&mut right, |ui| {
                    ui.set_width(ui.available_width() - 12.0);
                    ui.spacing_mut().item_spacing.y = 8.0;
                    self.product_page(ui, theme, &product, &state);
                });
            }
            None => {
                level_center(right.painter(), page.center(), tr("Nothing installed yet."), FontId::proportional(12.0), *theme.text_dim);
            }
        }
    }

    /// The list on the left. Gives the chosen plugin.
    fn product_list(&mut self, ui: &mut Ui, theme: &Theme, state: &State) -> Option<Product> {
        tabs(ui, theme, &[tr("All"), tr("Installed")], &mut self.shop.tab);
        ui.add_space(6.0);
        let mut all: Vec<_> = products().into_iter().enumerate().collect();
        all.retain(|(_, p)| self.shop.tab == 0 || Standing::of(p.id, state).installed);
        if !all.iter().any(|(i, _)| *i == self.shop.chosen) {
            self.shop.chosen = all.first()?.0;
        }
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (i, product) in &all {
                let on = *i == self.shop.chosen;
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, product.name));
                let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                if on || r.hovered() {
                    p.rect_filled(rect, theme.corner(), if on { *theme.control } else { theme.control.gamma_multiply(0.5) });
                }
                let tile = Rect::from_center_size(rect.left_center() + vec2(24.0, 0.0), Vec2::splat(32.0));
                p.rect_filled(tile, 6, *theme.accent);
                p.text(tile.center(), Align2::CENTER_CENTER, product.glyph, super::theme::icons(15.0), theme.on(*theme.accent));
                let x = tile.right() + 10.0;
                level(&p, pos2(x, rect.center().y - 8.0), product.name, strong(11.5), *theme.text);
                let standing = Standing::of(product.id, state);
                let (word, ink) = match &standing.offer {
                    _ if standing.ready() => (tr("Installed").to_string(), *theme.play),
                    o if o.on_sale() => (o.price.clone(), *theme.text_dim),
                    _ => (product.kind.to_string(), *theme.text_dim),
                };
                let ink = if standing.ready() && !theme.dark { *theme.text_dim } else { ink };
                level(&p, pos2(x, rect.center().y + 9.0), word, FontId::proportional(10.0), ink);
                focus_ring(&p, &r, theme);
                if r.clicked() {
                    self.shop.chosen = *i;
                }
            }
        });
        let chosen = self.shop.chosen;
        all.into_iter().find(|(i, _)| *i == chosen).map(|(_, p)| p)
    }

    fn product_page(&mut self, ui: &mut Ui, theme: &Theme, product: &Product, state: &State) {
        let standing = Standing::of(product.id, state);
        let (offer, dim) = (&standing.offer, *theme.text_dim);
        let width = ui.available_width();

        let (rect, _) = ui.allocate_exact_size(vec2(width, 118.0), Sense::hover());
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, theme.rounding + 2, mix(*theme.lcd, *theme.accent, 0.10));
        (product.art)(&p, theme, rect);

        let (rect, _) = ui.allocate_exact_size(vec2(width, 42.0), Sense::hover());
        let p = ui.painter();
        level(p, pos2(rect.left(), rect.top() + 13.0), product.name, strong(18.0), *theme.text);
        level(p, pos2(rect.left(), rect.top() + 34.0), product.claim, FontId::proportional(TEXT), dim);
        let corner = pos2(rect.right(), rect.top() + 13.0);
        let green = if theme.dark { *theme.play } else { mix(*theme.play, Color32::BLACK, 0.4) };
        if standing.ready() {
            badge(p, corner, tr("Installed"), green);
        } else if !offer.price.is_empty() {
            level_right(p, corner, offer.price.as_str(), strong(18.0), *theme.text);
        }

        self.product_actions(ui, theme, product, &standing, state);
        ui.separator();
        ui.label(RichText::new(product.about).size(TEXT));
        ui.add_space(2.0);

        // What speaks for it, two beside each other.
        let half = (width - 12.0) / 2.0;
        for pair in product.points.chunks(2) {
            let texts: Vec<_> = pair.iter().map(|(_, _, text)| ui.painter().layout(text.to_string(), FontId::proportional(10.5), dim, half - 44.0)).collect();
            let tall = texts.iter().map(|t| t.size().y).fold(0.0, f32::max) + 32.0;
            let (rect, _) = ui.allocate_exact_size(vec2(width, tall), Sense::hover());
            for (i, ((glyph, name, _), text)) in pair.iter().zip(texts).enumerate() {
                let card = Rect::from_min_size(rect.min + vec2(i as f32 * (half + 12.0), 0.0), vec2(half, tall));
                let p = ui.painter();
                p.rect_filled(card, theme.corner(), theme.control.gamma_multiply(0.4));
                p.text(card.min + vec2(18.0, 15.0), Align2::CENTER_CENTER, glyph, super::theme::icons(13.0), theme.on_panel(theme.accent));
                level(p, card.min + vec2(34.0, 15.0), *name, strong(11.0), *theme.text);
                p.galley(card.min + vec2(34.0, 24.0), text, dim);
            }
        }

        ui.add_space(2.0);
        let version = [(tr("Version"), offer.version.as_str())];
        let facts = product.needs.iter().copied().chain(version.into_iter().filter(|v| !v.1.is_empty()));
        for (name, value) in facts {
            let (rect, r) = ui.allocate_exact_size(vec2(width, 16.0), Sense::hover());
            r.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {value}")));
            let p = ui.painter();
            level(p, rect.left_center(), name, FontId::proportional(10.5), dim);
            level_right(p, rect.right_center(), value, FontId::proportional(10.5), *theme.text);
            p.hline(rect.x_range(), rect.bottom() + 4.0, hair(dim.gamma_multiply(0.25)));
        }
        ui.add_space(4.0);
    }

    /// Buying, the key, and looking after what is installed.
    fn product_actions(&mut self, ui: &mut Ui, theme: &Theme, product: &Product, standing: &Standing, state: &State) {
        let wake = self.session.repaint.clone();
        let offer = &standing.offer;
        // Its files are in use while it works.
        let free = state.work.is_none() && self.session.split.is_none();
        let main = |ui: &mut Ui, text: String| {
            let text = RichText::new(text).font(strong(12.0)).color(theme.on(*theme.accent));
            ui.add(Button::new(text).fill(*theme.accent).min_size(vec2(120.0, 26.0))).clicked()
        };
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            ui.add_enabled_ui(free, |ui| {
                if let Some(here) = state.here.as_ref().filter(|_| standing.installed) {
                    let newer = offer.on_sale() && numbers(&offer.version) > numbers(&here.version);
                    if newer && main(ui, trf("Update to {}", &[&offer.version])) {
                        self.store.install(wake.clone());
                    }
                }
                if !standing.ready() && offer.on_sale() && main(ui, trf("Buy for {}", &[&offer.price])) {
                    open_in_windows(&offer.buy);
                }
                if !standing.installed && !offer.on_sale() {
                    ui.label(RichText::new(tr("Coming soon.")).font(strong(12.0)));
                }
                if state.here.as_ref().is_some_and(|h| standing.installed && h.licence == "ok") && ui.button(tr("Take the key off")).on_hover_text(tr("Frees the key for another computer.")).clicked() {
                    self.store.release(wake.clone());
                }
                if standing.installed && ui.button(tr("Remove")).clicked() {
                    self.store.remove(wake.clone());
                }
            });
            match state.work {
                Some(Some(part)) => drop(ui.add(ProgressBar::new(part).desired_width(150.0).show_percentage())),
                Some(None) => drop(ui.spinner()),
                None => {}
            }
        });
        if standing.ready() {
            ui.label(RichText::new(product.usage).size(TEXT));
        } else if offer.on_sale() {
            ui.add_enabled_ui(free, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Already bought it?")).size(TEXT));
                    ui.add(TextEdit::singleline(&mut self.licence_key).hint_text(tr("Licence key")).desired_width(230.0)).on_hover_text(tr("Buying gives you a key. Enter it here to install the plugin."));
                    let given = !self.licence_key.trim().is_empty();
                    let tip = tr("Sends the key to the shop, Polar. Nothing about you or your projects is sent.");
                    if ui.add_enabled(given, Button::new(tr("Activate"))).on_hover_text(tip).clicked() {
                        self.store.activate(self.licence_key.clone(), wake.clone());
                    }
                });
            });
        }
        if let (None, Some(e)) = (&state.work, &state.failed) {
            ui.add(Label::new(RichText::new(e).color(*theme.record)).wrap());
        }
    }
}
