//! Every colour in the interface comes from a `Theme`. To add one, put a JSON
//! file in the `themes` settings folder, or add it to `built_in`. Fields left
//! out of a file fall back to the default theme.

use eframe::egui::{self, Color32, CornerRadius, Stroke};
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
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            name: "Tape".into(),
            dark: true,
            background: c(0x1b1a19),
            lane: c(0x232120),
            panel: c(0x2b2928),
            control: c(0x3a3735),
            control_hover: c(0x4a4643),
            outline: c(0x45413e),
            text: c(0xece7e1),
            text_dim: c(0xa39c95),
            text_on_color: c(0x171615),
            accent: c(0xe8a14b),
            record: c(0xf0574b),
            mute: c(0x6fb3e0),
            solo: c(0xf2cc4d),
            play: c(0x7ccf7a),
            grid: c(0x2c2a28),
            grid_bar: c(0x3d3a37),
            playhead: c(0xfff3df),
            meter_low: c(0x6cc070),
            meter_mid: c(0xe6c84f),
            meter_high: c(0xf0574b),
            tracks: [0xd98e4a, 0x5fa8a0, 0xb77fb5, 0x7d9fd3, 0xa5b45c, 0xd4776f].map(c).to_vec(),
            rounding: 4,
        }
    }
}

pub fn built_in() -> Vec<Theme> {
    vec![
        Theme::default(),
        Theme {
            name: "Midnight".into(),
            background: c(0x10141c),
            lane: c(0x161b25),
            panel: c(0x1c2330),
            control: c(0x2a3345),
            control_hover: c(0x38445b),
            outline: c(0x344056),
            text: c(0xe3e9f4),
            text_dim: c(0x93a0b8),
            text_on_color: c(0x0c1018),
            accent: c(0x5cb8ff),
            grid: c(0x1e2532),
            grid_bar: c(0x2f3a4e),
            playhead: c(0xffffff),
            tracks: [0x4fa3e0, 0x59c3a5, 0xa58be6, 0xe08bb0, 0xe0b05a, 0x7fc46b].map(c).to_vec(),
            ..Theme::default()
        },
        Theme {
            name: "Daylight".into(),
            dark: false,
            background: c(0xdcdfe3),
            lane: c(0xeceef0),
            panel: c(0xf7f8f9),
            control: c(0xe0e4e8),
            control_hover: c(0xd0d6dc),
            outline: c(0xb9c0c8),
            text: c(0x1f2529),
            text_dim: c(0x5c666f),
            text_on_color: c(0xffffff),
            accent: c(0x0b6e99),
            record: c(0xc8322b),
            mute: c(0x2f78b7),
            solo: c(0x9a6a00),
            play: c(0x2c7d3a),
            grid: c(0xdfe2e5),
            grid_bar: c(0xc3c9cf),
            playhead: c(0x111111),
            meter_low: c(0x3b9a4a),
            meter_mid: c(0xd3a51c),
            meter_high: c(0xc8322b),
            tracks: [0xe0a468, 0x74bdb4, 0xc79ac6, 0x93b2e0, 0xb7c673, 0xe59a92].map(c).to_vec(),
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

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.override_text_color = Some(*self.text);
        v.weak_text_color = Some(*self.text_dim);
        v.panel_fill = *self.panel;
        v.window_fill = *self.panel;
        v.window_stroke = Stroke::new(1.0, *self.outline);
        v.window_corner_radius = CornerRadius::same(self.rounding + 2);
        v.menu_corner_radius = CornerRadius::same(self.rounding + 2);
        v.extreme_bg_color = *self.background;
        v.faint_bg_color = *self.lane;
        v.selection.bg_fill = self.accent.gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0, *self.text);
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
            state.bg_stroke = Stroke::new(1.0, *line);
            state.fg_stroke = Stroke::new(1.0, *self.text);
            state.corner_radius = CornerRadius::same(self.rounding);
        }
        w.inactive.bg_stroke = Stroke::NONE;
        // The theme decides, not the Windows light or dark setting.
        ctx.set_theme(if self.dark { egui::Theme::Dark } else { egui::Theme::Light });
        ctx.set_visuals(v);
    }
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
                ("on accent", t.text_on_color, t.accent),
                ("on record", t.text_on_color, t.record),
                ("on mute", t.text_on_color, t.mute),
                ("on solo", t.text_on_color, t.solo),
                ("on play", t.text_on_color, t.play),
            ] {
                let ratio = contrast(*fg, *bg);
                assert!(ratio >= 4.5, "{}: {what} has contrast {ratio:.1}", t.name);
            }
        }
    }
}
