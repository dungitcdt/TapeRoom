//! Every colour in the interface comes from a `Theme`. To add one, put a JSON
//! file in the `themes` settings folder, or add it to `built_in`. Fields left
//! out of a file fall back to the default theme.

use eframe::egui::{self, Color32, CornerRadius, Painter, Rect, Shape, Stroke, TextureId, pos2};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::path::Path;

/// Written as "#rrggbb" or "#rrggbbaa".
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub Color32);

const fn c(rgb: u32) -> Color {
    Color(Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
}

impl std::ops::Deref for Color {
    type Target = Color32;
    fn deref(&self) -> &Color32 {
        &self.0
    }
}
impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let [r, g, b, a] = self.0.to_srgba_unmultiplied();
        s.serialize_str(&if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") })
    }
}
impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        match s.strip_prefix('#').and_then(crate::model::from_hex).as_deref() {
            Some(&[r, g, b]) => Ok(Color(Color32::from_rgb(r, g, b))),
            Some(&[r, g, b, a]) => Ok(Color(Color32::from_rgba_unmultiplied(r, g, b, a))),
            _ => Err(D::Error::custom(format!("{s:?} is not a colour like \"#3a86ff\""))),
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub name: String,
    /// Tells egui which base style suits the colours.
    pub dark: bool,
    /// Behind the timeline.
    pub background: Color,
    pub lane: Color,
    pub panel: Color,
    /// Menu, toolbar and status bar.
    pub toolbar: Color,
    /// Track headers and mixer strips.
    pub header: Color,
    /// Position display and other readouts.
    pub lcd: Color,
    pub lcd_text: Color,
    /// Buttons and fields.
    pub control: Color,
    pub control_hover: Color,
    pub outline: Color,
    pub text: Color,
    pub text_dim: Color,
    /// Text on top of `accent`, `record`, `mute`, `solo` and `play`.
    pub text_on_color: Color,
    pub accent: Color,
    pub record: Color,
    pub mute: Color,
    pub solo: Color,
    pub play: Color,
    pub grid: Color,
    pub grid_bar: Color,
    pub playhead: Color,
    pub meter_low: Color,
    pub meter_mid: Color,
    pub meter_high: Color,
    /// Assigned to tracks in turn.
    pub tracks: Vec<Color>,
    pub rounding: u8,
    /// Colours that flow into each other behind the whole window; empty for none.
    pub gradient: Vec<Color>,
    /// How much of the gradient the panels cover, in percent.
    pub cover: u8,
    /// Where the accent colour blends to.
    pub accent_to: Option<Color>,
    // Set by the program while it runs.
    #[serde(skip)]
    pub glass: Option<Glass>,
    #[serde(skip)]
    pub ramp: Option<TextureId>,
    #[serde(skip)]
    pub compact: bool,
}

/// The picture behind the window, for surfaces that let it through.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Glass {
    pub picture: TextureId,
    /// The same, blurred.
    pub soft: TextureId,
    pub window: Rect,
    pub cover: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            name: "Tape".into(),
            dark: true,
            background: c(0x161718),
            lane: c(0x1d1e20),
            panel: c(0x242628),
            toolbar: c(0x2b2d30),
            header: c(0x2a2c2f),
            lcd: c(0x111213),
            lcd_text: c(0xf3c887),
            control: c(0x393c40),
            control_hover: c(0x474b50),
            outline: c(0x121314),
            text: c(0xdfe1e4),
            text_dim: c(0x9a9ea4),
            text_on_color: c(0x121314),
            accent: c(0xe9a045),
            record: c(0xf0574b),
            mute: c(0x6fb3e0),
            solo: c(0xf2cc4d),
            play: c(0x7ccf7a),
            grid: c(0x26282a),
            grid_bar: c(0x36393c),
            playhead: c(0xffffff),
            meter_low: c(0x6cc070),
            meter_mid: c(0xe6c84f),
            meter_high: c(0xf0574b),
            tracks: [0x4f9fd8, 0x4db39e, 0x8fb84e, 0xd9b13f, 0xdd8446, 0xd4626b, 0xb86fc0, 0x8179d6, 0x7f93a8, 0x4bb6c9].map(c).to_vec(),
            rounding: 3,
            gradient: vec![],
            cover: 60,
            accent_to: None,
            glass: None,
            ramp: None,
            compact: false,
        }
    }
}

pub fn built_in() -> Vec<Theme> {
    vec![
        Theme::default(),
        Theme {
            name: "Midnight".into(),
            background: c(0x0d1119),
            lane: c(0x131924),
            panel: c(0x19202d),
            toolbar: c(0x1e2635),
            header: c(0x1d2533),
            lcd: c(0x090c12),
            lcd_text: c(0x9bd3ff),
            control: c(0x2b3548),
            control_hover: c(0x38455d),
            outline: c(0x090c12),
            text: c(0xe3e9f4),
            text_dim: c(0x93a0b8),
            text_on_color: c(0x0c1018),
            accent: c(0x5cb8ff),
            grid: c(0x1a212e),
            grid_bar: c(0x2a3447),
            playhead: c(0xffffff),
            ..Theme::default()
        },
        Theme {
            name: "Daylight".into(),
            dark: false,
            background: c(0xc9cdd2),
            lane: c(0xe6e8ea),
            panel: c(0xeff1f2),
            toolbar: c(0xe2e5e8),
            header: c(0xf4f5f6),
            lcd: c(0x23282d),
            lcd_text: c(0xbfe3f5),
            control: c(0xd6dade),
            control_hover: c(0xc6ccd2),
            outline: c(0xb4bac1),
            text: c(0x1f2529),
            text_dim: c(0x535c64),
            text_on_color: c(0xffffff),
            accent: c(0x0b6e99),
            record: c(0xc8322b),
            mute: c(0x2f78b7),
            solo: c(0x9a6a00),
            play: c(0x2c7d3a),
            grid: c(0xd9dcdf),
            grid_bar: c(0xbec4c9),
            playhead: c(0x111111),
            meter_low: c(0x3b9a4a),
            meter_mid: c(0xd3a51c),
            meter_high: c(0xc8322b),
            tracks: [0x5fa9dd, 0x57b9a5, 0x97bd5b, 0xdcb84e, 0xe19158, 0xdc757d, 0xbf80c7, 0x8f88dc, 0x8c9fb2, 0x5bbfd0].map(c).to_vec(),
            ..Theme::default()
        },
        Theme {
            name: "Aurora".into(),
            background: c(0x0d0e18),
            lane: c(0x131525),
            panel: c(0x181a2b),
            toolbar: c(0x151727),
            header: c(0x1d2036),
            lcd: c(0x090a13),
            lcd_text: c(0xcdd6ff),
            control: c(0x2f3354),
            control_hover: c(0x3e436d),
            outline: c(0x0a0b14),
            text: c(0xeff0fc),
            text_dim: c(0xb2b7d6),
            text_on_color: c(0x0d0e18),
            accent: c(0x8fa0ff),
            accent_to: Some(c(0xea86dc)),
            grid: c(0x1c1f33),
            grid_bar: c(0x2d3150),
            tracks: [0x5aa8ff, 0x3fd0b6, 0x9adf5f, 0xf5c84c, 0xff9a5a, 0xff6f86, 0xe07bea, 0x9a86ff, 0x8fa6c4, 0x45c8e6].map(c).to_vec(),
            rounding: 6,
            gradient: [0x4a35b0, 0x12719f, 0x9b3088, 0x0f8580].map(c).to_vec(),
            cover: 68,
            ..Theme::default()
        },
        Theme {
            name: "Sunset".into(),
            background: c(0x160d12),
            lane: c(0x1e1319),
            panel: c(0x251820),
            toolbar: c(0x21151c),
            header: c(0x2d1d27),
            lcd: c(0x12090d),
            lcd_text: c(0xffd9b8),
            control: c(0x4a3040),
            control_hover: c(0x5d3d51),
            outline: c(0x12090d),
            text: c(0xfbefee),
            text_dim: c(0xd2b4b8),
            text_on_color: c(0x190c10),
            accent: c(0xffb057),
            accent_to: Some(c(0xff7196)),
            grid: c(0x2a1b23),
            grid_bar: c(0x422b37),
            tracks: [0x5aa8ff, 0x3fd0b6, 0xa8d95f, 0xf5c84c, 0xff9a5a, 0xff6f86, 0xe07bea, 0x9a86ff, 0xb0a0a8, 0x45c8e6].map(c).to_vec(),
            rounding: 6,
            gradient: [0x8a2f5c, 0xb8562c, 0x5a2a86, 0xa03048].map(c).to_vec(),
            cover: 68,
            ..Theme::default()
        },
        Theme {
            name: "Dawn".into(),
            dark: false,
            background: c(0xdfe3f3),
            lane: c(0xf2f4fc),
            panel: c(0xf8f8fe),
            toolbar: c(0xf3f3fc),
            header: c(0xfbfbff),
            lcd: c(0x272445),
            lcd_text: c(0xe2dcff),
            control: c(0xdddff2),
            control_hover: c(0xcccfe9),
            outline: c(0xc0c4dd),
            text: c(0x1e1d33),
            text_dim: c(0x51516e),
            text_on_color: c(0xffffff),
            accent: c(0x5b4bdb),
            accent_to: Some(c(0xc02f8b)),
            record: c(0xcb2f3c),
            mute: c(0x2f74bd),
            solo: c(0x9a6400),
            play: c(0x20804a),
            grid: c(0xe2e5f2),
            grid_bar: c(0xc9cde3),
            playhead: c(0x1e1d33),
            meter_low: c(0x2fa36a),
            meter_mid: c(0xd99a1c),
            meter_high: c(0xcb2f3c),
            tracks: [0x5b9df0, 0x3fbfa6, 0x8fc64f, 0xe6b53a, 0xf08c50, 0xec6b80, 0xc873d8, 0x8b7cf0, 0x8c9ab8, 0x46b8d6].map(c).to_vec(),
            rounding: 6,
            gradient: [0xffc9b8, 0xb9ccff, 0xf3bdec, 0xb5eee4].map(c).to_vec(),
            cover: 68,
            ..Theme::default()
        },
    ]
}

/// Built-in themes followed by the user's, and a message per broken file.
pub fn load_all(dir: &Path) -> (Vec<Theme>, Vec<String>) {
    let (mut themes, mut problems) = (built_in(), vec![]);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let parsed = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|d| serde_json::from_slice::<Theme>(&d).map_err(|e| e.to_string()));
        match parsed {
            Ok(mut t) => {
                if t.tracks.is_empty() {
                    t.tracks = Theme::default().tracks;
                }
                themes.retain(|o| o.name != t.name);
                themes.push(t);
            }
            Err(e) => problems.push(format!("{}: {e}", path.display())),
        }
    }
    (themes, problems)
}

impl Theme {
    pub fn track(&self, index: usize) -> Color32 {
        *self.tracks[index % self.tracks.len()]
    }

    pub fn corner(&self) -> CornerRadius {
        CornerRadius::same(self.rounding)
    }

    /// A surface of the window: plain, or with the picture behind it shining through.
    /// `soft` ones are like frosted glass; the others keep the picture sharp and show more of it.
    pub fn surface(&self, rect: Rect, corner: impl Into<CornerRadius>, color: Color32, soft: bool) -> Shape {
        let corner = corner.into();
        let Some(g) = self.glass else { return Shape::rect_filled(rect, corner, color) };
        let place = |p: egui::Pos2| ((p - g.window.min) / g.window.size()).to_pos2();
        let uv = Rect::from_min_max(place(rect.min), place(rect.max));
        let behind = egui::epaint::RectShape::filled(rect, corner, Color32::WHITE).with_texture(if soft { g.soft } else { g.picture }, uv);
        let cover = if soft { g.cover } else { g.cover * 0.8 };
        Shape::Vec(vec![behind.into(), Shape::rect_filled(rect, corner, color.gamma_multiply(cover))])
    }

    pub fn fill(&self, p: &Painter, rect: Rect, corner: impl Into<CornerRadius>, color: Color32, soft: bool) {
        p.add(self.surface(rect, corner, color, soft));
    }

    /// A part in the accent colour, blended where the theme has two.
    pub fn accent_fill(&self, p: &Painter, rect: Rect, corner: impl Into<CornerRadius>, strength: f32) {
        let shape = match self.ramp {
            Some(ramp) => {
                let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                egui::epaint::RectShape::filled(rect, corner, Color32::WHITE.gamma_multiply(strength)).with_texture(ramp, all).into()
            }
            None => Shape::rect_filled(rect, corner, self.accent.gamma_multiply(strength)),
        };
        p.add(shape);
    }

    pub fn accent_stroke(&self, width: f32) -> egui::epaint::PathStroke {
        self.blend_stroke(width, |c| *c)
    }

    /// For curves on the dark displays, where the accent of a light theme would be too dark.
    pub fn curve_stroke(&self, width: f32) -> egui::epaint::PathStroke {
        self.blend_stroke(width, |c| self.on_display(c))
    }

    pub fn on_display(&self, color: Color) -> Color32 {
        if self.dark { *color } else { color.lerp_to_gamma(*self.lcd_text, 0.5) }
    }

    fn blend_stroke(&self, width: f32, shade: impl Fn(Color) -> Color32) -> egui::epaint::PathStroke {
        let from = shade(self.accent);
        let Some(to) = self.accent_to.map(shade) else { return Stroke::new(width, from).into() };
        egui::epaint::PathStroke::new_uv(width, move |area, at| from.lerp_to_gamma(to, ((at.x - area.left()) / area.width().max(1.0)).clamp(0.0, 1.0)))
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.override_text_color = Some(*self.text);
        v.weak_text_color = Some(*self.text_dim);
        v.panel_fill = *self.panel;
        v.window_fill = *self.panel;
        v.window_stroke = hair(*self.outline);
        v.window_corner_radius = CornerRadius::same(self.rounding + 2);
        v.menu_corner_radius = CornerRadius::same(self.rounding + 2);
        v.extreme_bg_color = *self.background;
        v.faint_bg_color = *self.lane;
        v.selection.bg_fill = self.accent.gamma_multiply(0.45);
        v.selection.stroke = hair(*self.text);
        v.hyperlink_color = *self.accent;
        v.warn_fg_color = *self.solo;
        v.error_fg_color = *self.record;
        let w = &mut v.widgets;
        for (state, fill, line) in [
            (&mut w.noninteractive, self.panel, self.outline),
            (&mut w.inactive, self.control, self.outline),
            (&mut w.hovered, self.control_hover, self.text_dim),
            (&mut w.active, self.control_hover, self.accent),
            (&mut w.open, self.control, self.outline),
        ] {
            state.bg_fill = *fill;
            state.weak_bg_fill = *fill;
            state.bg_stroke = hair(*line);
            state.fg_stroke = hair(*self.text);
            state.corner_radius = CornerRadius::same(self.rounding);
        }
        w.inactive.bg_stroke = Stroke::NONE;
        w.hovered.bg_stroke = Stroke::NONE;
        w.active.bg_stroke = Stroke::NONE;
        w.open.bg_stroke = Stroke::NONE;
        // egui grows hovered widgets by default, which reads as jitter here.
        w.hovered.expansion = 0.0;
        w.active.expansion = 0.0;
        // Fits letters to whole pixels in height only (see `install_fonts`): sharp lines, untouched shapes.
        v.text_options.font_hinting = true;
        // egui thickens light text by default, which turns smooth edges into steps.
        v.text_options.color_transfer_function = egui::epaint::FontColorTransferFunction::Gamma(0.8);
        v.text_options.subpixel_binning = true;
        v.window_shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(90) };
        v.popup_shadow = egui::Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(80) };
        v.button_frame = true;
        // The theme decides, not the Windows light or dark setting.
        ctx.set_theme(if self.dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.set_visuals(v);
        ctx.global_style_mut(|s| {
            use egui::{FontId, TextStyle, vec2};
            s.text_styles = [
                (TextStyle::Small, FontId::proportional(10.5)),
                (TextStyle::Body, FontId::proportional(12.0)),
                (TextStyle::Button, FontId::proportional(12.0)),
                (TextStyle::Heading, strong(13.0)),
                (TextStyle::Monospace, digits(12.0)),
            ]
            .into();
            let tight = self.compact;
            s.spacing.item_spacing = if tight { vec2(5.0, 3.0) } else { vec2(6.0, 4.0) };
            s.spacing.button_padding = if tight { vec2(7.0, 1.5) } else { vec2(8.0, 3.0) };
            s.spacing.interact_size = if tight { vec2(26.0, 17.0) } else { vec2(28.0, 20.0) };
            s.spacing.icon_width = 13.0;
            s.spacing.icon_width_inner = 7.0;
            s.spacing.icon_spacing = 5.0;
            s.spacing.menu_margin = egui::Margin::same(4);
            s.spacing.window_margin = egui::Margin::same(12);
            s.spacing.scroll = egui::style::ScrollStyle { bar_width: 8.0, ..egui::style::ScrollStyle::thin() };
            s.interaction.tooltip_delay = 0.4;
        });
    }
}

/// Semibold text, for names and headings.
pub fn strong(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("strong".into()))
}
/// Even-width numerals that do not jump about while they count.
pub fn digits(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("digits".into()))
}
/// Real pixels per point of the main window.
static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Remembers the scale of the screen; true if it changed.
pub fn set_scale(pixels_per_point: f32) -> bool {
    let bits = pixels_per_point.to_bits();
    SCALE.swap(bits, std::sync::atomic::Ordering::Relaxed) != bits
}

/// A width that covers whole pixels of the screen. In points, a line of 1 is 1.5 pixels at 150%,
/// which spreads into its neighbours and looks blurred. Here it is 1 pixel, and 2 from 200% on.
pub fn px(width: f32) -> f32 {
    let scale = f32::from_bits(SCALE.load(std::sync::atomic::Ordering::Relaxed));
    if scale > 0.0 { width * scale.floor().max(1.0) / scale } else { width }
}

/// The thinnest sharp line.
pub fn hair(color: impl Into<Color32>) -> Stroke {
    Stroke::new(px(1.0), color)
}

pub fn icons(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("icons".into()))
}

/// Smooths text the way Windows is set to: ClearType with the stripes of this screen, or plain grey.
/// Call it before the window opens.
pub fn follow_windows_text_smoothing() {
    use egui::epaint::text::{LcdText, set_lcd_text};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let read = |what| {
        let mut value = 0u32;
        let to = Some(&raw mut value as *mut _);
        unsafe { SystemParametersInfoW(what, 0, to, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok().then_some(value)
    };
    let clear_type = read(SPI_GETFONTSMOOTHING).is_some_and(|on| on != 0) && read(SPI_GETFONTSMOOTHINGTYPE) == Some(FE_FONTSMOOTHINGCLEARTYPE);
    set_lcd_text(match read(SPI_GETFONTSMOOTHINGORIENTATION) {
        _ if !clear_type => LcdText::Off,
        Some(FE_FONTSMOOTHINGORIENTATIONBGR) => LcdText::Bgr,
        _ => LcdText::Rgb,
    });
}

/// The font used unless the user chooses another.
pub const SEGOE: &str = "Segoe UI";

/// Uses the fonts of Windows, with `family` for the words; false if that one is missing.
/// Each family falls back to the ones egui brings.
pub fn install_fonts(ctx: &egui::Context, family: &str, language: &str) -> bool {
    use egui::{FontData, FontDefinitions, FontFamily};
    use egui::epaint::text::{HintingTarget, SmoothHinting, VariationCoords};
    static READ: std::sync::Mutex<std::collections::BTreeMap<String, std::sync::Arc<FontData>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let dir = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:/Windows".into())).join("Fonts");
    let mut fonts = FontDefinitions::default();
    let base = fonts.families[&FontFamily::Proportional].clone();
    let hinted = |mut font: FontData| {
        font.tweak.hinting_target = HintingTarget::Smooth(SmoothHinting { light: true, symmetric_rendering: true, preserve_linear_metrics: true });
        font
    };
    // The chosen font, regular and bold. Fonts with one file for all weights get theirs by number.
    let mut chosen = vec![];
    if family != SEGOE {
        for weight in [400, 700] {
            if let Some((data, index)) = crate::fonts::load(family, weight) {
                let mut font = hinted(FontData::from_blob(std::sync::Arc::new(data), index));
                font.tweak.coords = VariationCoords::new([(b"wght", if weight == 400 { 400.0 } else { 600.0 })]);
                let name = format!("{family} {weight}");
                fonts.font_data.insert(name.clone(), std::sync::Arc::new(font));
                chosen.push(name);
            }
        }
    }
    // Chinese, Japanese and Korean share signs that each writes in its own way,
    // so the font of the language in use comes first.
    let mut east = [("zh", "msyh.ttc"), ("ja", "YuGothM.ttc"), ("ko", "malgun.ttf")];
    east.sort_by_key(|(code, _)| *code != language);
    let [a, b, c] = east.map(|e| e.1);
    let mut add = |family: FontFamily, first: Option<&String>, files: &[&str]| {
        let mut list: Vec<String> = first.into_iter().cloned().collect();
        for f in files {
            // Some of these files are large, so each is read once.
            let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
            if !read.contains_key(*f) && let Ok(data) = std::fs::read(dir.join(f)) {
                read.insert(f.to_string(), std::sync::Arc::new(hinted(FontData::from_owned(data))));
            }
            if let Some(font) = read.get(*f) {
                fonts.font_data.insert(f.to_string(), font.clone());
                list.push(f.to_string());
            }
        }
        list.extend(base.clone());
        fonts.families.insert(family, list);
    };
    add(FontFamily::Proportional, chosen.first(), &["segoeui.ttf", a, b, c]);
    add(FontFamily::Name("strong".into()), chosen.last(), &["seguisb.ttf", "segoeui.ttf", a, b, c]);
    add(FontFamily::Name("digits".into()), None, &["bahnschrift.ttf", "segoeui.ttf"]);
    // Windows 11, then Windows 10. They share the codes used here.
    add(FontFamily::Name("icons".into()), None, &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let ok = family == SEGOE || !chosen.is_empty();
    ctx.set_fonts(fonts);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themes_survive_a_file_and_may_be_partial() {
        for t in built_in() {
            assert_eq!(serde_json::from_str::<Theme>(&serde_json::to_string(&t).unwrap()).unwrap(), t);
        }
        let t: Theme = serde_json::from_str(r##"{"name":"Mine","accent":"#ff0080"}"##).unwrap();
        assert_eq!(*t.accent, Color32::from_rgb(255, 0, 128));
        assert_eq!(t.panel, Theme::default().panel);
        assert!(serde_json::from_str::<Theme>(r#"{"accent":"red"}"#).is_err());
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (lum(a), lum(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn built_in_text_is_readable() {
        for t in built_in() {
            for (what, fg, bg) in [
                ("text", t.text, t.panel),
                ("text on control", t.text, t.control),
                ("dim text", t.text_dim, t.panel),
                ("dim text on header", t.text_dim, t.header),
                ("dim text on toolbar", t.text_dim, t.toolbar),
                ("display", t.lcd_text, t.lcd),
                ("on accent", t.text_on_color, t.accent),
                ("on record", t.text_on_color, t.record),
                ("on mute", t.text_on_color, t.mute),
                ("on solo", t.text_on_color, t.solo),
                ("on play", t.text_on_color, t.play),
            ] {
                let ratio = contrast(*fg, *bg);
                assert!(ratio >= 4.5, "{}: {what} has contrast {ratio:.1}", t.name);
            }
            // Panels let the gradient shine through; the brightest spot counts.
            for g in &t.gradient {
                let blend = |c: Color| g.lerp_to_gamma(*c, t.cover as f32 / 100.0);
                for (what, fg, bg) in [("text", t.text, t.panel), ("dim text", t.text_dim, t.panel), ("dim text on toolbar", t.text_dim, t.toolbar), ("dim text on header", t.text_dim, t.header)] {
                    let ratio = contrast(*fg, blend(bg));
                    assert!(ratio >= 4.5, "{}: {what} on the gradient has contrast {ratio:.1}", t.name);
                }
            }
            if let Some(to) = t.accent_to {
                assert!(contrast(*t.text_on_color, *to) >= 4.5, "{}", t.name);
            }
        }
    }
}
