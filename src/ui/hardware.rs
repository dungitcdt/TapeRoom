//! The look of real devices, for themes that ask for it: grained shells around
//! the effects, metal knobs and solid symbols. All of it is computed here.

use super::theme::{Theme, hair, strong};
use super::widgets::{ink_on, mix};
use eframe::egui::{emath::GuiRounding, *};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Art {
    /// Pebbled leather, light and shade only. Repeats.
    pub shell: TextureId,
    /// Fine fibres along the width. Repeats.
    pub plate: TextureId,
    /// Knob caps.
    pub metal: TextureId,
    pub dark: TextureId,
}

/// Points along one side of the repeating pictures.
const TILE: usize = 256;

pub fn load(ctx: &Context) -> [TextureHandle; 4] {
    let cap = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
    [
        ctx.load_texture("shell", shell_picture(), TextureOptions::LINEAR_REPEAT),
        ctx.load_texture("plate", plate_picture(), TextureOptions::LINEAR_REPEAT),
        ctx.load_texture("metal cap", cap_picture(true), cap),
        ctx.load_texture("dark cap", cap_picture(false), cap),
    ]
}

/// Chance from 0 to 1 that belongs to a place.
fn chance(x: usize, y: usize, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Smooth noise with spots of `w` by `h` points, which must divide `TILE`.
fn spots(x: usize, y: usize, w: usize, h: usize, seed: u32) -> f32 {
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (i, j) = (x / w, y / h);
    let (u, v) = (smooth((x % w) as f32 / w as f32), smooth((y % h) as f32 / h as f32));
    let at = |i: usize, j: usize| chance(i % (TILE / w), j % (TILE / h), seed);
    let (top, bottom) = (at(i, j) + (at(i + 1, j) - at(i, j)) * u, at(i, j + 1) + (at(i + 1, j + 1) - at(i, j + 1)) * u);
    top + (bottom - top) * v
}

/// A height map seen in light from the upper left, as light and shade to lay over a colour.
fn relief(height: impl Fn(usize, usize) -> f32, light: f32, shade: f32) -> ColorImage {
    let heights: Vec<f32> = (0..TILE * TILE).map(|i| height(i % TILE, i / TILE)).collect();
    let pixels = (0..TILE * TILE).map(|i| {
        let (x, y) = (i % TILE, i / TILE);
        let slope = heights[i] - heights[(y + 1) % TILE * TILE + (x + 1) % TILE];
        if slope > 0.0 { Color32::from_white_alpha((slope * light * 255.0).min(90.0) as u8) } else { Color32::from_black_alpha((-slope * shade * 255.0).min(150.0) as u8) }
    });
    ColorImage::new([TILE, TILE], pixels.collect())
}

fn shell_picture() -> ColorImage {
    const CELL: usize = 4;
    const CELLS: usize = TILE / CELL;
    relief(
        |x, y| {
            // Each place belongs to the nearest pebble, which is highest in its middle.
            let mut near = f32::MAX;
            for j in 0..3 {
                for i in 0..3 {
                    let (cx, cy) = (x / CELL + CELLS + i - 1, y / CELL + CELLS + j - 1);
                    let at = |seed| chance(cx % CELLS, cy % CELLS, seed);
                    let dx = (cx as f32 - CELLS as f32) + at(1) - x as f32 / CELL as f32;
                    let dy = (cy as f32 - CELLS as f32) + at(2) - y as f32 / CELL as f32;
                    near = near.min(dx * dx + dy * dy);
                }
            }
            1.0 - near.sqrt() + 0.5 * spots(x, y, 16, 16, 3) + 0.25 * chance(x, y, 4)
        },
        0.30,
        0.75,
    )
}

fn plate_picture() -> ColorImage {
    relief(|x, y| 0.9 * spots(x, y, 16, 2, 5) + 0.6 * spots(x, y, 32, 4, 6) + 0.3 * chance(x, y, 7), 0.07, 0.24)
}

fn cap_picture(metal: bool) -> ColorImage {
    const N: usize = 128;
    let half = N as f32 / 2.0;
    let pixels = (0..N * N).map(|i| {
        let v = vec2((i % N) as f32 + 0.5 - half, (i / N) as f32 + 0.5 - half) / half;
        let (r, a, up) = (v.length(), v.y.atan2(v.x), 0.5 - v.y / 2.0);
        // Turned metal mirrors the light in wedges and is scored in rings.
        let wedges = |a: f32| 0.6 * (2.0 * a + 2.5).cos() + 0.4 * (4.0 * a + 1.0).cos();
        let rings = chance((r * 60.0) as usize, 0, 8) - 0.5;
        let level = match (metal, r) {
            (true, r) if r > 0.80 => 0.16 + 0.72 * up * up,
            (true, r) if r > 0.68 => 0.10 + 0.07 * (a * 36.0).sin(),
            (true, _) => 0.68 + 0.20 * wedges(a) + 0.08 * rings,
            (false, r) if r > 0.86 => 0.12 + 0.34 * up * up,
            (false, _) => 0.23 + 0.06 * wedges(a) + 0.03 * rings,
        };
        let cover = ((0.985 - r) * half).clamp(0.0, 1.0);
        let level = (level.clamp(0.0, 1.0) * 255.0) as u8;
        Color32::from_gray(level).gamma_multiply(cover)
    });
    ColorImage::new([N, N], pixels.collect())
}

/// A repeating picture over a place, one of its points for each of the screen.
fn grain(p: &Painter, rect: Rect, corner: impl Into<CornerRadius>, texture: TextureId, strength: f32) -> Shape {
    let uv = Rect::from_min_size(Pos2::ZERO, rect.size() * p.pixels_per_point() / TILE as f32);
    epaint::RectShape::filled(rect, corner, Color32::WHITE.gamma_multiply(strength)).with_texture(texture, uv).into()
}

/// Blends from the colour at the edge of `outer` to the one at the edge of `inner`.
fn frame(outer: Rect, inner: Rect, from: Color32, to: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for (r, color) in [(outer, from), (inner, to)] {
        for at in [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()] {
            mesh.colored_vertex(at, color);
        }
    }
    for a in 0..4 {
        let b = (a + 1) % 4;
        mesh.add_triangle(a, b, a + 4);
        mesh.add_triangle(b, b + 4, a + 4);
    }
    Shape::mesh(mesh)
}

/// Width of the padded rim.
const RIM: f32 = 15.0;
const BAND: f32 = 19.0;

/// A device around some controls: a padded rim, and sunk into it a plate with
/// its name on a coloured band. `out` is the margin of the window, which it covers.
pub fn shell(ui: &mut Ui, theme: &Theme, art: Art, name: &str, color: Color32, out: f32, add: impl FnOnce(&mut Ui)) {
    let back = ui.painter().add(Shape::Noop);
    let side = (RIM + 11.0 - out) as i8;
    let inside = Margin { left: side, right: side, top: (RIM + BAND + 9.0) as i8, bottom: side };
    let r = Frame::new().inner_margin(inside).show(ui, add).response;
    let mut rect = r.rect.expand2(vec2(out, 0.0));
    rect.max.y += out;
    let p = ui.painter();
    let round = theme.rounding + 2;
    let low = CornerRadius { nw: 0, ne: 0, sw: round, se: round };
    let rim = mix(*theme.panel, Color32::from_gray(if theme.dark { 62 } else { 170 }), 0.55);
    let plate = rect.shrink(RIM);
    let floor = mix(*theme.panel, *theme.background, 0.6);
    let clear = Color32::TRANSPARENT;
    let shade = Color32::from_black_alpha;

    let mut parts = vec![Shape::rect_filled(rect, low, rim)];
    // The rim is round: light on its back, dark where it bends away.
    parts.push(frame(rect, rect.shrink(RIM * 0.45), shade(120), clear));
    parts.push(frame(plate.expand(RIM * 0.5), plate, clear, shade(130)));
    parts.push(grain(p, rect, low, art.shell, 1.0));
    parts.push(Shape::hline(rect.x_range(), rect.top() + 1.0, hair(Color32::from_white_alpha(40))));
    // The plate lies deeper.
    parts.push(Shape::rect_filled(plate.expand(2.5), 6, shade(170)));
    parts.push(Shape::rect_filled(plate, 5, floor));
    parts.push(theme.light(plate, 5));
    parts.push(grain(p, plate, 5, art.plate, 1.0));
    let band = plate.with_max_y(plate.top() + BAND);
    let top = CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 };
    parts.push(Shape::rect_filled(band, top, color));
    parts.push(grain(p, band, top, art.shell, 0.32));
    parts.push(epaint::RectShape::stroke(plate, 5, Stroke::new(1.5, color), StrokeKind::Inside).into());
    p.set(back, Shape::Vec(parts));

    let mut text = text::LayoutJob::default();
    text.append(&name.to_uppercase(), 0.0, TextFormat { font_id: strong(11.0), color: ink_on(color), extra_letter_spacing: 1.2, ..Default::default() });
    let text = p.layout_job(text);
    p.galley(band.center() - text.size() / 2.0, text, Color32::WHITE);
}

/// Buttons that belong together lie in a hollow of the toolbar: darker, in
/// shade under its upper edge, with light caught on the lower one. Takes no
/// room, so other themes look as before.
pub struct Hollow {
    back: layers::ShapeIdx,
    from: Pos2,
}

impl Hollow {
    pub fn begin(ui: &Ui) -> Self {
        Hollow { back: ui.painter().add(Shape::Noop), from: ui.next_widget_position() }
    }

    /// `height` is that of the buttons.
    pub fn end(self, ui: &Ui, theme: &Theme, height: f32) {
        if !theme.hardware {
            return;
        }
        let to = ui.next_widget_position();
        let gap = ui.spacing().item_spacing.x * (to.x - self.from.x).signum();
        let p = ui.painter();
        let rect = Rect::from_two_pos(self.from, to - vec2(gap, 0.0)).expand2(vec2(3.0, height / 2.0 + 3.0)).round_to_pixels(p.pixels_per_point());
        let px = 1.0 / p.pixels_per_point();
        let round = theme.rounding + 2;
        // Dark above and at the sides, one bright line below.
        let inner = Rect::from_min_max(rect.min + Vec2::splat(px), rect.max - vec2(px, 0.0));
        let floor = mix(*theme.toolbar, Color32::BLACK, 0.34);
        let depth = Rect::from_min_max(inner.min, pos2(inner.right(), inner.top() + 5.0)).shrink2(vec2(f32::from(round) * 0.4, 0.0));
        let mut shade = Mesh::default();
        for (at, color) in [(depth.left_top(), 90), (depth.right_top(), 90), (depth.right_bottom(), 0), (depth.left_bottom(), 0)] {
            shade.colored_vertex(at, Color32::from_black_alpha(color));
        }
        shade.add_triangle(0, 1, 2);
        shade.add_triangle(0, 2, 3);
        p.set(self.back, Shape::Vec(vec![
            Shape::rect_filled(rect.translate(vec2(0.0, px)), round, Color32::from_white_alpha(60)),
            Shape::rect_filled(rect, round, mix(*theme.toolbar, Color32::BLACK, 0.68)),
            Shape::rect_filled(inner, round, floor),
            Shape::mesh(shade),
        ]));
    }
}

/// Knobs from this size on are metal with a scale around them.
const LARGE: f32 = 40.0;

/// `travel` and `from`, where the lit part begins, run from 0 to 1.
pub fn knob(p: &Painter, theme: &Theme, art: Art, rect: Rect, travel: f32, from: f32, hot: bool) {
    let (c, size) = (rect.center(), rect.width());
    let large = size >= LARGE;
    let point = |t: f32, radius: f32| c + Vec2::angled((0.75 + t * 1.5) * PI) * radius;
    let arc = |from: f32, to: f32, radius: f32, stroke: Stroke| {
        let n = ((to - from).abs() * 48.0).ceil().max(1.0) as usize;
        p.add(Shape::line((0..=n).map(|i| point(from + (to - from) * i as f32 / n as f32, radius)).collect(), stroke));
    };
    let width = if large { 2.0 } else { (size / 13.0).clamp(1.6, 3.0) };
    let ring = size / 2.0 - if large { 4.0 } else { 1.5 };
    let ink = mix(*theme.panel, *theme.text, 0.75);
    if large {
        for i in 0..=10 {
            let t = i as f32 / 10.0;
            p.line_segment([point(t, ring), point(t, ring + if i % 5 == 0 { 4.0 } else { 2.8 })], Stroke::new(1.0, ink));
        }
    }
    arc(0.0, 1.0, ring, Stroke::new(width, if large { mix(*theme.panel, *theme.text, 0.35) } else { *theme.lcd }));
    if (travel - from).abs() > 0.002 {
        arc(from, travel, ring, Stroke::new(width, theme.on_panel(theme.accent)));
    }
    let body = ring - width - if large { 1.0 } else { 0.0 };
    let place = Rect::from_center_size(c, Vec2::splat(body * 2.0));
    let (drop, blur) = if large { (3, 6) } else { (1, 3) };
    p.add(Shadow { offset: [0, drop], blur, spread: 0, color: Color32::from_black_alpha(170) }.as_shape(place, body as u8));
    let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    let tint = if hot { Color32::WHITE } else { Color32::from_gray(232) };
    p.image(if large { art.metal } else { art.dark }, place, all, tint);
    let (near, far, color) = if large { (0.16, 0.62, Color32::from_gray(16)) } else { (0.35, 0.84, Color32::from_gray(245)) };
    p.line_segment([point(travel, body * near), point(travel, body * far)], Stroke::new(if large { 2.2 } else { width * 0.8 }, color));
}

/// Draws a symbol of the icon font as a solid shape. False if there is none.
pub fn solid(p: &Painter, c: Pos2, symbol: &str, size: f32, ink: Color32) -> bool {
    use super::widgets::icon;
    let k = size / 14.0;
    let at = |x: f32, y: f32| c + vec2(x, y) * k;
    let shape = |points: &[(f32, f32)]| {
        p.add(Shape::convex_polygon(points.iter().map(|(x, y)| at(*x, *y)).collect(), ink, Stroke::NONE));
    };
    let block = |x0: f32, y0: f32, x1: f32, y1: f32, round: f32| {
        p.rect_filled(Rect::from_min_max(at(x0, y0), at(x1, y1)), round * k, ink);
    };
    let line = |width: f32| Stroke::new(width * k, ink);
    let path = |points: Vec<Pos2>, width: f32| {
        p.add(Shape::line(points, line(width)));
    };
    // From one angle to another, in turns; clockwise from the right.
    let bow = |x: f32, y: f32, r: f32, a: f32, b: f32| (0..=20).map(move |i| at(x, y) + Vec2::angled((a + (b - a) * i as f32 / 20.0) * TAU) * r * k);
    let speaker = || {
        block(-6.6, -2.3, -3.2, 2.3, 0.6);
        shape(&[(-4.0, -2.2), (0.6, -6.0), (0.6, 6.0), (-4.0, 2.2)]);
    };
    match symbol {
        icon::CUT => {
            // A blade with its handle.
            shape(&[(4.6, -6.8), (6.8, -4.6), (0.6, 1.8), (-1.8, -0.6)]);
            shape(&[(-2.6, 0.2), (-0.2, 2.6), (-3.0, 5.0), (-6.4, 6.6), (-4.8, 3.0)]);
        }
        icon::ERASE => {
            let turned = |u: f32, v: f32| ((u + v) * 0.707, (v - u) * 0.707);
            for (a, b) in [(-6.4, -2.2), (-1.1, 6.4)] {
                shape(&[turned(a, -3.3), turned(b, -3.3), turned(b, 3.3), turned(a, 3.3)]);
            }
        }
        icon::MUTE => {
            speaker();
            p.line_segment([at(2.6, -2.3), at(7.0, 2.3)], line(1.7));
            p.line_segment([at(2.6, 2.3), at(7.0, -2.3)], line(1.7));
        }
        icon::SPEAKER => {
            speaker();
            path(bow(0.4, 0.0, 3.4, -0.14, 0.14).collect(), 1.6);
            path(bow(0.4, 0.0, 6.2, -0.14, 0.14).collect(), 1.6);
        }
        icon::UNDO | icon::REDO => {
            let side = if symbol == icon::UNDO { 1.0 } else { -1.0 };
            shape(&[(-6.8 * side, -2.0), (-1.6 * side, -6.2), (-1.6 * side, 2.2)]);
            let bend = (0..=16).map(|i| {
                let a = PI * i as f32 / 16.0;
                at(side * (2.0 + a.sin() * 3.8), 1.8 - a.cos() * 3.8)
            });
            path(std::iter::once(at(-2.0 * side, -2.0)).chain(bend).chain([at(-2.4 * side, 5.6)]).collect(), 2.0);
        }
        icon::LOOP => {
            let right = bow(3.0, 0.0, 3.7, -0.25, 0.25);
            let left = bow(-3.0, 0.0, 3.7, 0.25, 0.75);
            p.add(Shape::closed_line(right.chain(left).collect(), line(1.8)));
            shape(&[(-1.6, -6.9), (2.6, -3.7), (-1.6, -0.5)]);
            shape(&[(1.6, 6.9), (-2.6, 3.7), (1.6, 0.5)]);
        }
        icon::START => {
            block(-6.0, -5.2, -3.8, 5.2, 0.4);
            shape(&[(5.6, -5.4), (5.6, 5.4), (-3.4, 0.0)]);
        }
        icon::LEFT_PANEL | icon::RIGHT_PANEL | icon::BOTTOM_PANEL => {
            p.rect_stroke(Rect::from_min_max(at(-6.8, -5.4), at(6.8, 5.4)), 1.6 * k, line(1.4), StrokeKind::Inside);
            match symbol {
                icon::LEFT_PANEL => block(-6.4, -5.0, -2.0, 5.0, 0.8),
                icon::RIGHT_PANEL => block(2.0, -5.0, 6.4, 5.0, 0.8),
                _ => block(-6.4, 0.8, 6.4, 5.0, 0.8),
            }
        }
        icon::FLAG => {
            block(-5.4, -6.4, -3.6, 6.6, 0.4);
            shape(&[(-3.8, -6.0), (6.2, -6.0), (3.4, -2.6), (-3.8, -2.6)]);
            shape(&[(-3.8, -2.7), (3.4, -2.7), (6.2, 0.8), (-3.8, 0.8)]);
        }
        icon::FOLDER => {
            block(-6.6, -5.4, -0.6, -1.0, 1.0);
            block(-6.6, -3.5, 6.6, 5.4, 1.0);
        }
        icon::POWER => {
            path(bow(0.0, 0.6, 5.2, -0.13, 0.63).collect(), 1.9);
            p.line_segment([at(0.0, -6.6), at(0.0, -0.4)], line(2.0));
        }
        icon::HEADPHONES => {
            path(bow(0.0, 0.8, 5.4, 0.5, 1.0).collect(), 1.8);
            block(-6.8, 0.4, -3.2, 6.2, 1.2);
            block(3.2, 0.4, 6.8, 6.2, 1.2);
        }
        icon::VIDEO => {
            block(-6.8, -4.2, 2.4, 4.2, 1.2);
            shape(&[(3.0, -1.0), (6.8, -3.8), (6.8, 3.8), (3.0, 1.0)]);
        }
        icon::ZOOM_IN | icon::ZOOM_OUT => {
            p.circle_stroke(at(-1.2, -1.2), 4.6 * k, line(1.6));
            p.line_segment([at(2.4, 2.4), at(6.2, 6.2)], line(2.4));
            p.line_segment([at(-3.4, -1.2), at(1.0, -1.2)], line(1.5));
            if symbol == icon::ZOOM_IN {
                p.line_segment([at(-1.2, -3.4), at(-1.2, 1.0)], line(1.5));
            }
        }
        icon::ADD => {
            block(-5.4, -1.0, 5.4, 1.0, 0.4);
            block(-1.0, -5.4, 1.0, 5.4, 0.4);
        }
        icon::CLOSE => {
            p.line_segment([at(-4.4, -4.4), at(4.4, 4.4)], line(1.9));
            p.line_segment([at(-4.4, 4.4), at(4.4, -4.4)], line(1.9));
        }
        icon::CHECK => path(vec![at(-5.4, 0.2), at(-1.6, 4.0), at(5.6, -4.0)], 2.2),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grain_repeats_without_a_seam() {
        for picture in [shell_picture(), plate_picture()] {
            // Neighbours across the edge differ no more than neighbours elsewhere.
            let level = |x: usize, y: usize| {
                let c = picture[(x, y)];
                f32::from(c.r()) - f32::from(c.a() - c.r())
            };
            let step = |x: usize| (0..TILE).map(|y| (level(x, y) - level((x + 1) % TILE, y)).abs()).sum::<f32>();
            let usual = (0..TILE - 1).map(step).sum::<f32>() / (TILE - 1) as f32;
            assert!(step(TILE - 1) < usual * 1.4, "{} and {usual}", step(TILE - 1));
            assert!(usual > TILE as f32, "it can be seen");
        }
    }
}
