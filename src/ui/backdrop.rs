//! The picture behind the start screen: two tape reels in warm light, with a
//! wave of sound running between them. It is computed, so it follows the theme.

use super::theme::Theme;
use eframe::egui::*;
use std::f32::consts::{PI, TAU};
use std::sync::mpsc::{Receiver, channel};

const SIZE: [usize; 2] = [1920, 1080];

type Rgb = [f32; 3];

fn rgb(c: Color32) -> Rgb {
    [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn step(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A repeatable random number from 0 to 1.
pub(super) fn noise(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ h >> 15).wrapping_mul(0xC2B2_AE3D);
    (h ^ h >> 13) as f32 / u32::MAX as f32
}

struct Paint {
    dark: bool,
    ground: Rgb,
    warm: Rgb,
    cool: Rgb,
    metal: Rgb,
    tape: Rgb,
}

struct Reel {
    at: Vec2,
    radius: f32,
    turn: f32,
    /// How far the tape is wound, from the hub (0) to the rim (1).
    full: f32,
}

const REELS: [Reel; 2] = [
    Reel { at: vec2(250.0, 930.0), radius: 500.0, turn: 0.35, full: 0.92 },
    Reel { at: vec2(1700.0, 170.0), radius: 430.0, turn: 1.25, full: 0.62 },
];

impl Reel {
    /// Lays the reel over `under`.
    fn shade(&self, p: Vec2, under: Rgb, c: &Paint) -> Rgb {
        let d = (p - self.at) / self.radius;
        let r = d.length();
        if r > 1.25 {
            return under;
        }
        // Its shadow falls down and to the left of the light.
        let s = ((p - self.at - vec2(-14.0, 26.0)) / self.radius).length();
        let under = mix(under, [0.0; 3], (1.0 - step(0.93, 1.16, s)) * if c.dark { 0.6 } else { 0.22 });
        if r > 1.01 {
            return under;
        }
        let px = 1.0 / self.radius;
        let a = d.y.atan2(d.x);
        // Light slides over round grooves in two opposite fans.
        let fan = |at: f32, sharp: f32| (a - at).cos().abs().powf(sharp);

        // The wound tape.
        let ring = noise((r * self.radius / 1.6) as i32, 7) - 0.5;
        let shine = fan(-0.9, 14.0) * 0.5 + fan(0.55, 40.0) * 0.2;
        let wound = 0.34 + 0.52 * self.full;
        let mut tape = mix(c.tape, c.warm, shine * (0.55 + ring * 0.5));
        tape = tape.map(|v| v * (1.0 + ring * 0.22));
        let behind = mix(under, c.ground, 0.4);
        let mut col = mix(tape, behind, step(wound - px, wound + px, r));

        // The metal flange with three windows.
        let third = TAU / 3.0;
        let w = (a + self.turn).rem_euclid(third) - third / 2.0;
        let round = 0.07;
        let q = vec2((w.abs() - 0.74) * r, (r - 0.63).abs() - 0.255) + Vec2::splat(round);
        let edge = q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - round;
        let brushed = 0.62 + 0.5 * fan(-0.75, 5.0) + 0.16 * fan(0.9, 18.0) + (noise((r * self.radius / 1.1) as i32, 3) - 0.5) * 0.09;
        let metal = c.metal.map(|v| v * brushed);
        // The windows throw a soft shadow on the tape.
        col = mix(col, [0.0; 3], step(-0.05, 0.0, edge) * 0.45);
        col = mix(col, metal, step(-px, px, edge));
        let rim = (-(edge / (2.2 * px)).powi(2)).exp() + (-((r - 0.985) / (3.0 * px)).powi(2)).exp();
        col = mix(col, mix(c.metal, [1.0; 3], 0.5), rim.min(1.0) * (0.25 + 0.5 * fan(-0.75, 3.0)));

        // The hub.
        let ringed = |at: f32, half: f32| 1.0 - step(half - px, half + px, (r - at).abs());
        col = mix(col, c.warm.map(|v| v * (0.6 + 0.5 * fan(-0.75, 3.0))), ringed(0.285, 0.012));
        col = mix(col, metal.map(|v| v * 0.5), 1.0 - step(0.17 - px, 0.17 + px, r));
        col = mix(col, c.metal.map(|v| v * brushed * 1.15), 1.0 - step(0.145 - px, 0.145 + px, r));
        let slot = (a + self.turn).rem_euclid(third) - third / 2.0;
        let notch = step(0.022 + px, 0.022 - px, (slot.sin() * r).abs()) * step(0.12 + px, 0.12 - px, r);
        let hole = 1.0 - step(0.055 - px, 0.055 + px, r);
        col = mix(col, c.ground.map(|v| v * 0.5), notch.max(hole));
        mix(col, under, step(1.0 - px, 1.0 + px, r))
    }
}

/// Distance to the straight tape that touches both reels.
fn tape_line(p: Vec2) -> f32 {
    let [a, b] = &REELS;
    let radius = |r: &Reel| r.radius * (0.34 + 0.52 * r.full);
    let along = b.at - a.at;
    let len = along.length();
    let (dir, ra, rb) = (along / len, radius(a), radius(b));
    // An outer tangent leaves both circles on the same side.
    let sin = (ra - rb) / len;
    let cos = (1.0 - sin * sin).sqrt();
    let normal = vec2(dir.x * sin + dir.y * cos, dir.y * sin - dir.x * cos);
    let (from, to) = (a.at + normal * ra, b.at + normal * rb);
    let line = to - from;
    let t = ((p - from).dot(line) / line.length_sq()).clamp(0.0, 1.0);
    (p - from - line * t).length()
}

const STRANDS: usize = 13;

/// The strands of sound where they cross one column of the picture.
struct Column {
    swell: f32,
    at: [f32; STRANDS],
}

impl Column {
    fn new(x: usize) -> Self {
        let across = (x as f32 + 0.5) / SIZE[0] as f32;
        let swell = (across * PI).sin().max(0.0).powf(1.4);
        let axis = 650.0 - 170.0 * (across - 0.5);
        let at = std::array::from_fn(|i| {
            let f = i as f32 / (STRANDS - 1) as f32;
            let wave = (across * 17.0 + f * 1.3).sin() * 0.6 + (across * 31.0 - f * 2.1).sin() * 0.28 + (across * 7.0 + f).sin() * 0.35;
            axis + wave * swell * 190.0 * (f - 0.5) * 2.0
        });
        Column { swell, at }
    }
}

fn pixel(x: usize, y: usize, column: &Column, c: &Paint) -> Rgb {
    let p = vec2(x as f32 + 0.5, y as f32 + 0.5);
    let glow = |at: Vec2, size: f32| (-(p - at).length_sq() / (size * size)).exp();
    let k = if c.dark { 1.0 } else { 0.75 };
    let mut col = mix(c.ground, c.warm, glow(vec2(1430.0, 90.0), 760.0) * 0.30 * k);
    col = mix(col, c.cool, glow(vec2(520.0, 1000.0), 820.0) * 0.24 * k);
    col = mix(col, c.warm, glow(vec2(80.0, 60.0), 520.0) * 0.08 * k);

    // Sound: strands that swell in the middle and share their knots.
    let Column { swell, at } = column;
    let sharp = (0.45 + 0.55 * swell).recip().min(1.4);
    let mut light = [0f32; 2];
    for (i, at) in at.iter().enumerate() {
        let off = (p.y - at).abs() * sharp;
        if off > 90.0 {
            continue;
        }
        let strand = (-(off / 1.1).powi(2)).exp() * 0.5 + (-off / 13.0).exp() * 0.075;
        light[(i > STRANDS / 2) as usize] += strand * (0.35 + 0.65 * swell);
    }
    col = mix(col, c.cool, (light[0] * 0.62).min(0.85));
    col = mix(col, c.warm, (light[1] * 0.62).min(0.85));

    let line = tape_line(p);
    col = mix(col, [0.0; 3], (1.0 - step(2.0, 16.0, line)) * if c.dark { 0.35 } else { 0.1 });
    col = mix(col, mix(c.tape, c.warm, 0.28), 1.0 - step(2.4, 3.6, line));
    for reel in &REELS {
        // Hold the reels back a little so that what is in front stands out.
        col = mix(col, reel.shade(p, col, c), if c.dark { 0.86 } else { 0.8 });
    }

    // Darker corners, and grain against visible bands of colour.
    let from_centre = (p - vec2(960.0, 540.0)) / vec2(1150.0, 760.0);
    col = mix(col, c.ground.map(|v| v * 0.55), step(0.45, 1.25, from_centre.length()) * if c.dark { 0.6 } else { 0.22 });
    let grain = (noise(x as i32, y as i32) - 0.5) * 0.016;
    col.map(|v| (v + grain).clamp(0.0, 1.0))
}

/// The picture for the current theme, drawn on another thread.
#[derive(Default)]
pub struct Backdrop {
    theme: String,
    coming: Option<Receiver<ColorImage>>,
    texture: Option<TextureHandle>,
}

impl Backdrop {
    pub fn texture(&mut self, ctx: &Context, theme: &Theme) -> Option<&TextureHandle> {
        if self.theme != theme.name {
            self.theme = theme.name.clone();
            let (send, coming) = channel();
            self.coming = Some(coming);
            let (ctx, theme) = (ctx.clone(), theme.clone());
            std::thread::spawn(move || {
                if send.send(render(&theme)).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
        if let Some(image) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) {
            self.coming = None;
            self.texture = Some(ctx.load_texture("backdrop", image, TextureOptions::LINEAR));
        }
        self.texture.as_ref()
    }
}

fn render(theme: &Theme) -> ColorImage {
    let ground = rgb(*theme.background);
    let c = Paint {
        dark: theme.dark,
        ground,
        warm: rgb(*theme.accent),
        cool: rgb(theme.track(1)),
        metal: if theme.dark { mix([0.62, 0.62, 0.64], ground, 0.35) } else { mix([0.86, 0.86, 0.88], ground, 0.2) },
        tape: if theme.dark { mix([0.17, 0.10, 0.07], ground, 0.3) } else { [0.42, 0.33, 0.28] },
    };
    let [w, h] = SIZE;
    let mut pixels = vec![Color32::BLACK; w * h];
    let columns: Vec<Column> = (0..w).map(Column::new).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let rows = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (part, out) in pixels.chunks_mut(rows * w).enumerate() {
            let (c, columns) = (&c, &columns);
            s.spawn(move || {
                for (i, o) in out.iter_mut().enumerate() {
                    let [r, g, b] = pixel(i % w, part * rows + i / w, &columns[i % w], c).map(|v| (v * 255.0 + 0.5) as u8);
                    *o = Color32::from_rgb(r, g, b);
                }
            });
        }
    });
    ColorImage::new(SIZE, pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_follows_the_theme() {
        let light = |t: &Theme| {
            let start = std::time::Instant::now();
            let image = render(t);
            println!("{}: {:?}", t.name, start.elapsed());
            assert_eq!(image.resolution(), SIZE);
            image.pixels().iter().map(|p| p.g() as f64).sum::<f64>() / image.pixels().len() as f64
        };
        for t in super::super::theme::built_in() {
            assert_eq!(light(&t) < 110.0, t.dark, "{}", t.name);
        }
    }
}
