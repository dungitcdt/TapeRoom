//! The look of real devices, for themes that ask for it: grained faces for
//! the effects, machined knobs and solid symbols. All of it is computed here.

use super::theme::{Theme, hair};
use super::widgets::mix;
use eframe::egui::{emath::GuiRounding, *};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Art {
    /// Fine powder coating, light and shade only. Repeats.
    pub grain: TextureId,
    /// Shade that grows towards the lower edge of a plate.
    pub fade: TextureId,
    /// The cap of a knob.
    pub cap: TextureId,
}

/// Points along one side of the repeating pictures.
const TILE: usize = 256;

pub fn load(ctx: &Context) -> [TextureHandle; 3] {
    let cap = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
    [
        ctx.load_texture("grain", grain_picture(), TextureOptions::LINEAR_REPEAT),
        ctx.load_texture("fade", fade_picture(), TextureOptions::LINEAR),
        ctx.load_texture("cap", cap_picture(), cap),
    ]
}

/// Chance from 0 to 1 that belongs to a place.
fn chance(x: usize, y: usize, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Noise in the repeating picture, smoothed to bumps of about `size` points and
/// brought to a spread of 1.
fn bumps(size: f32, seed: u32) -> Vec<f32> {
    let reach = (size * 3.0).ceil() as usize;
    let weights: Vec<f32> = (0..=2 * reach).map(|i| (-0.5 * ((i as f32 - reach as f32) / size).powi(2)).exp()).collect();
    // Once along each side; the picture goes on at its other end.
    let blur = |from: &[f32], step: (usize, usize)| -> Vec<f32> {
        (0..TILE * TILE).map(|i| {
            let (x, y) = (i % TILE + TILE - reach * step.0, i / TILE + TILE - reach * step.1);
            weights.iter().enumerate().map(|(k, w)| w * from[(y + k * step.1) % TILE * TILE + (x + k * step.0) % TILE]).sum()
        }).collect()
    };
    let raw: Vec<f32> = (0..TILE * TILE).map(|i| chance(i % TILE, i / TILE, seed) - 0.5).collect();
    let mut soft = blur(&blur(&raw, (1, 0)), (0, 1));
    let spread = (soft.iter().map(|v| v * v).sum::<f32>() / soft.len() as f32).sqrt();
    soft.iter_mut().for_each(|v| *v /= spread);
    soft
}

/// Matt moulded plastic: fine round pimples, alike in every direction, as they
/// look in the soft light of a room. A lamp from one side would make streaks of them.
fn grain_picture() -> ColorImage {
    let (fine, wide) = (bumps(0.6, 7), bumps(1.6, 5));
    let pixels = (0..TILE * TILE).map(|i| {
        let below = (i + TILE) % (TILE * TILE);
        // Tops are lighter than the ground, and a touch of the light comes from above.
        let v = fine[i] + 0.3 * (fine[i] - fine[below]) + 0.35 * wide[i];
        let level = 0.03 * (v + 0.5 * (v - 2.0).max(0.0));
        let cover = (level.abs().min(1.0) * 255.0) as u8;
        if level > 0.0 { Color32::from_white_alpha(cover) } else { Color32::from_black_alpha((level.abs().min(0.5) * 2.0 * 255.0) as u8) }
    });
    ColorImage::new([TILE, TILE], pixels.collect())
}

/// Even over the upper third, then a seventh darker at the bottom.
fn fade_picture() -> ColorImage {
    const N: usize = 64;
    let shade = |y: usize| {
        let t = ((y as f32 / (N - 1) as f32 - 0.3) / 0.7).max(0.0);
        Color32::from_black_alpha((0.15 * t.powf(1.2) * 255.0).round() as u8)
    };
    ColorImage::new([1, N], (0..N).map(shade).collect())
}

fn cap_picture() -> ColorImage {
    const N: usize = 128;
    let half = N as f32 / 2.0;
    let pixels = (0..N * N).map(|i| {
        let v = vec2((i % N) as f32 + 0.5 - half, (i / N) as f32 + 0.5 - half) / half;
        let (r, a, up) = (v.length(), v.y.atan2(v.x), 0.5 - v.y / 2.0);
        // Turned metal mirrors the light in wedges and is scored in rings.
        let wedges = |a: f32| 0.6 * (2.0 * a + 2.5).cos() + 0.4 * (4.0 * a + 1.0).cos();
        let rings = chance((r * 60.0) as usize, 0, 8) - 0.5;
        // A thin edge catches the light from above.
        let level = if r > 0.94 { 0.20 + 0.42 * up * up } else { 0.235 + 0.05 * up + 0.05 * wedges(a) + 0.02 * rings };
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

/// A coated plate that stands out from what is behind it, lit from above.
pub fn face(p: &Painter, theme: &Theme, rect: Rect, round: u8, color: Color32) -> Shape {
    let rect = rect.round_to_pixels(p.pixels_per_point());
    // A wide soft shadow, and a tight one where the plate touches the ground.
    let shadow = |y: i8, blur: u8, dark: u8, light: u8| {
        let color = Color32::from_black_alpha(if theme.dark { dark } else { light });
        Shape::from(Shadow { offset: [0, y], blur, spread: 0, color }.as_shape(rect, round))
    };
    let mut parts = vec![shadow(2, 6, 46, 16), shadow(1, 1, 50, 14), Shape::rect_filled(rect, round, color)];
    if let Some(art) = theme.art {
        let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        parts.push(epaint::RectShape::filled(rect, round, Color32::WHITE).with_texture(art.fade, all).into());
        // Hardly to be seen; it also hides the steps of the shade.
        parts.push(grain(p, rect, round, art.grain, 0.13));
    }
    parts.push(rim(p, theme, rect, round));
    Shape::Vec(parts)
}

/// The edge of a plate: one dark line around it, and inside that a line of
/// light which is brightest at the top and fades out down the sides.
fn rim(p: &Painter, theme: &Theme, rect: Rect, round: u8) -> Shape {
    let px = 1.0 / p.pixels_per_point();
    let inner = rect.shrink(1.5 * px);
    let r = (f32::from(round) - 1.5 * px).max(0.0);
    let corners = [(inner.left_top(), vec2(r, r), 0.5), (inner.right_top(), vec2(-r, r), 0.75), (inner.right_bottom(), vec2(-r, -r), 0.0), (inner.left_bottom(), vec2(r, -r), 0.25)];
    let points: Vec<_> = corners.iter().flat_map(|(at, to, from)| (0..=6).map(move |i| *at + *to + Vec2::angled((from + i as f32 / 24.0) * TAU) * r)).collect();
    let (light, reach) = (if theme.dark { 28.0 } else { 230.0 }, (rect.height() * 0.6).min(90.0));
    let top = inner.top();
    let glow = epaint::PathStroke::new_uv(px, move |_, at| {
        let left = (1.0 - (at.y - top) / reach).clamp(0.0, 1.0);
        Color32::from_white_alpha((light * (0.12 + 0.88 * left * left)) as u8)
    });
    // The light on a long side needs points in between to fade.
    let mut path = vec![];
    for (i, a) in points.iter().enumerate() {
        let b = points[(i + 1) % points.len()];
        let n = ((b.y - a.y).abs() / 6.0).ceil().max(1.0) as usize;
        path.extend((0..n).map(|k| a.lerp(b, k as f32 / n as f32)));
    }
    let line = epaint::PathShape { points: path, closed: true, fill: Color32::TRANSPARENT, stroke: glow };
    Shape::Vec(vec![Shape::rect_stroke(rect, round, hair(*theme.outline), StrokeKind::Inside), line.into()])
}

/// The frame and title of a window, lighter than the dark app behind it.
pub fn shell(theme: &Theme) -> Color32 {
    if theme.dark { mix(*theme.toolbar, *theme.control, 0.6) } else { *theme.toolbar }
}

/// A dark place for a list inside a window.
pub fn well(theme: &Theme) -> Color32 {
    if theme.hardware { mix(*theme.background, *theme.lcd, 0.45) } else { *theme.toolbar }
}

/// The plate of a window: charcoal, with less colour in it than the bars.
pub fn plate(theme: &Theme) -> Color32 {
    let c = *theme.toolbar;
    let grey = Color32::from_gray(((u16::from(c.r()) + u16::from(c.g()) + u16::from(c.b())) / 3) as u8);
    if theme.hardware { mix(mix(c, grey, 0.6), Color32::BLACK, 0.04) } else { *theme.panel }
}

/// Height of the line above the front of a device.
const HEAD: f32 = 28.0;
/// The dark frame around the front.
pub const EDGE: i8 = 4;

/// A window that is a device: a plate in a dark frame. `head` is in the line above
/// the plate, which has the colour `front`, with `place` at its other end. It is moved by any free place.
#[allow(clippy::too_many_arguments)]
pub fn device(ctx: &Context, theme: &Theme, window: Window<'_>, id: Id, front: Color32, place: &str, open: &mut bool, head: impl FnOnce(&mut Ui), add: impl FnOnce(&mut Ui)) {
    let round = theme.rounding + 2;
    let frame = Frame::window(&ctx.global_style()).inner_margin(0).corner_radius(round);
    // The title bar of the app belongs to Windows: a window under it could not be caught again.
    let room = ctx.content_rect();
    let room = room.with_min_y(room.top() + super::titlebar::height(theme));
    window.id(id).constrain_to(room).title_bar(false).frame(frame).show(ctx, |ui| {
        let spacing = ui.spacing().item_spacing;
        ui.spacing_mut().item_spacing.y = 0.0;
        let back = ui.painter().add(Shape::Noop);
        let mut place = text::LayoutJob::simple_singleline(place.into(), FontId::proportional(10.0), *theme.text_dim);
        place.wrap = text::TextWrapping::truncate_at_width(130.0);
        let room = ui.painter().layout_job(place.clone()).size().x;
        ui.allocate_ui_with_layout(vec2(0.0, HEAD), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(HEAD);
            ui.add_space(10.0);
            head(ui);
            // For the place and the cross.
            ui.add_space(room + 44.0);
        });
        let under = ui.painter().add(Shape::Noop);
        let body = Frame::new().inner_margin(Margin { left: 12 + EDGE, right: 12 + EDGE, top: 8, bottom: 12 + EDGE }).show(ui, |ui| {
            ui.spacing_mut().item_spacing = spacing;
            add(ui);
        }).response.rect;
        let all = ui.min_rect();
        let p = ui.painter();
        p.set(back, Shape::Vec(vec![Shape::rect_filled(all, round, shell(theme)), rim(p, theme, all, round)]));
        let edge = f32::from(EDGE);
        let plate = Rect::from_min_max(pos2(all.left() + edge, body.top()), all.max - Vec2::splat(edge));
        p.set(under, face(p, theme, plate, theme.rounding + 1, front));
        super::widgets::level_job(p, pos2(all.right() - 34.0 - room, all.top() + HEAD / 2.0), place);
        if super::widgets::close_button(ui, theme, Rect::from_center_size(pos2(all.right() - 18.0, all.top() + HEAD / 2.0), Vec2::splat(22.0))) {
            *open = false;
        }
    });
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

/// `travel` and `from`, where the lit part begins, run from 0 to 1.
pub fn knob(p: &Painter, theme: &Theme, art: Art, rect: Rect, travel: f32, from: f32, hot: bool) {
    let (c, size) = (rect.center(), rect.width());
    let point = |t: f32, radius: f32| c + Vec2::angled((0.75 + t * 1.5) * PI) * radius;
    let width = (size / 16.0).clamp(1.6, 3.0);
    let ring = size / 2.0 - 1.5;
    let arc = |from: f32, to: f32, color: Color32| {
        let n = ((to - from).abs() * 48.0).ceil().max(1.0) as usize;
        p.add(Shape::line((0..=n).map(|i| point(from + (to - from) * i as f32 / n as f32, ring)).collect(), Stroke::new(width, color)));
    };
    arc(0.0, 1.0, Color32::from_black_alpha(55));
    if (travel - from).abs() > 0.002 {
        arc(from, travel, theme.on_panel(theme.accent));
    }
    // The cap stands on a black skirt, which shows more below.
    let body = ring - width - size * 0.045;
    let place = Rect::from_center_size(c, Vec2::splat(body * 2.0));
    p.add(Shadow { offset: [0, 2], blur: 4, spread: 0, color: Color32::from_black_alpha(140) }.as_shape(place, body as u8));
    p.circle_filled(c + vec2(0.0, size * 0.018), body + size * 0.025, Color32::from_gray(18));
    let tint = if hot { Color32::WHITE } else { Color32::from_gray(228) };
    p.image(art.cap, place, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), tint);
    p.line_segment([point(travel, body * 0.58), point(travel, body * 0.96)], Stroke::new((size / 20.0).max(1.4), mix(theme.on_panel(theme.accent), Color32::WHITE, 0.72)));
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
        for picture in [grain_picture()] {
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
