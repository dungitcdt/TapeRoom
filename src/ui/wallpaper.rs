//! What lies behind the whole window: the user's pictures, or the gradient of
//! the theme. It is prepared on another thread in the exact size of the window,
//! together with a blurred copy that shows through the panels like frosted glass.

use super::backdrop::noise;
use super::theme::{Color, Glass, Theme};
use crate::i18n::{tr, trf};
use eframe::egui::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    pub on: bool,
    /// Pictures, and folders of them.
    pub pictures: Vec<PathBuf>,
    /// Minutes until the next picture; 0 keeps the present one.
    pub every: u32,
    pub shuffle: bool,
    /// The one shown last.
    pub now: PathBuf,
    pub effects: Effects,
    /// How much of the picture the panels cover, in percent.
    pub cover: u8,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    /// Show the whole picture instead of filling the window.
    pub fit: bool,
    pub opacity: u8,
    pub dim: u8,
    pub readable: bool,
    pub blur: u8,
    pub gray: bool,
    pub tint: u8,
    pub vignette: u8,
    pub grain: u8,
    pub texture: Texture,
    pub strength: u8,
    pub frost: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Texture {
    None,
    Grid,
    Dots,
    Lines,
    Diagonal,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Wallpaper { on: false, pictures: vec![], every: 30, shuffle: false, now: PathBuf::new(), effects: Effects::default(), cover: 70 }
    }
}

impl Effects {
    const PLAIN: Effects = Effects { fit: false, opacity: 100, dim: 0, readable: false, blur: 0, gray: false, tint: 0, vignette: 0, grain: 0, texture: Texture::None, strength: 10, frost: false };

    /// Whole looks in one press.
    pub fn styles() -> [(&'static str, Effects); 5] {
        let base = Effects { readable: true, frost: true, ..Self::PLAIN };
        [
            (tr("Clear"), Effects { dim: 10, ..base }),
            (tr("Soft"), Effects { dim: 25, blur: 35, ..base }),
            (tr("Cinema"), Effects { dim: 30, tint: 12, vignette: 60, grain: 25, ..base }),
            (tr("Mono"), Effects { dim: 30, gray: true, tint: 20, vignette: 30, ..base }),
            (tr("Studio"), Effects { dim: 35, tint: 15, vignette: 35, texture: Texture::Grid, strength: 12, ..base }),
        ]
    }
}

impl Default for Effects {
    fn default() -> Self {
        Effects { dim: 20, readable: true, vignette: 25, frost: true, ..Self::PLAIN }
    }
}

pub const TYPES: [&str; 14] = ["jpg", "jpeg", "jpe", "jfif", "png", "bmp", "gif", "webp", "tif", "tiff", "heic", "heif", "avif", "jxr"];

#[derive(Clone, PartialEq)]
enum Source {
    Picture(PathBuf),
    Gradient(Vec<Color>),
}

/// Everything the finished picture depends on.
#[derive(Clone, PartialEq)]
struct Look {
    size: [usize; 2],
    source: Source,
    effects: Effects,
    ground: Color,
    accent: Color,
    dark: bool,
}

/// A picture scaled for the window, with its alpha multiplied in.
struct Decoded {
    path: PathBuf,
    target: [usize; 2],
    fit: bool,
    size: [usize; 2],
    bgra: Vec<u8>,
}

struct Done {
    sharp: ColorImage,
    soft: ColorImage,
    decoded: Option<Arc<Decoded>>,
}

#[derive(Default)]
pub struct Canvas {
    asked: Vec<PathBuf>,
    listing: Option<Receiver<Vec<PathBuf>>>,
    pub files: Vec<PathBuf>,
    order: Vec<usize>,
    at: usize,
    shuffled: bool,
    changed: Option<Instant>,
    /// Pictures in a row that could not be read.
    failed: usize,
    pub trouble: Option<String>,
    wanted: Option<(Look, Instant)>,
    made: Option<Look>,
    coming: Option<(Look, Receiver<Result<Done, String>>)>,
    decoded: Option<Arc<Decoded>>,
    shown: Option<(TextureHandle, TextureHandle)>,
}

impl Canvas {
    /// The picture for this frame, if there is one. `busy` is true while sound
    /// runs, when a new picture can wait.
    pub fn update(&mut self, ctx: &Context, theme: &Theme, set: &mut Wallpaper, busy: bool) -> Option<Glass> {
        self.receive(ctx);
        let window = ctx.content_rect();
        let source = if set.on { self.pick(ctx, set, busy) } else { None };
        let (source, effects, cover) = match source {
            Some(path) => (Source::Picture(path), set.effects, set.cover),
            None if !theme.gradient.is_empty() => (Source::Gradient(theme.gradient.clone()), Effects::PLAIN, theme.cover),
            None => {
                (self.wanted, self.made, self.shown, self.decoded) = (None, None, None, None);
                return None;
            }
        };
        let most = ctx.input(|i| i.max_texture_side) as f32;
        let size = window.size() * ctx.pixels_per_point();
        let size = size * (most / size.max_elem()).min(1.0);
        let size = [size.x.round() as usize, size.y.round() as usize];
        if size[0] >= 16 && size[1] >= 16 {
            let look = Look { size, source, effects, ground: theme.background, accent: theme.accent, dark: theme.dark };
            self.want(ctx, look);
        }
        // A picture of another theme would not suit the colours.
        let made = self.made.as_ref()?;
        if made.ground != theme.background {
            return None;
        }
        let (sharp, soft) = self.shown.as_ref()?;
        let soft = if made.effects.frost { soft } else { sharp };
        Some(Glass { picture: sharp.id(), soft: soft.id(), window, cover: cover as f32 / 100.0 })
    }

    fn receive(&mut self, ctx: &Context) {
        if let Some(files) = self.listing.as_ref().and_then(|l| l.try_recv().ok()) {
            (self.listing, self.files, self.failed) = (None, files, 0);
            self.order.clear();
        }
        let Some(result) = self.coming.as_ref().and_then(|(_, c)| c.try_recv().ok()) else { return };
        let look = self.coming.take().unwrap().0;
        match result {
            Ok(done) => {
                let options = TextureOptions::LINEAR;
                self.shown = Some((ctx.load_texture("wallpaper", done.sharp, options), ctx.load_texture("wallpaper soft", done.soft, options)));
                (self.decoded, self.failed) = (done.decoded, 0);
                if matches!(look.source, Source::Picture(_)) {
                    self.trouble = None;
                }
            }
            Err(why) => {
                self.trouble = Some(why);
                self.failed += 1;
                if self.failed < self.files.len() {
                    self.at += 1;
                }
            }
        }
        self.made = Some(look);
    }

    /// Which picture is to be shown now.
    fn pick(&mut self, ctx: &Context, set: &mut Wallpaper, busy: bool) -> Option<PathBuf> {
        if self.asked != set.pictures {
            self.asked = set.pictures.clone();
            let (send, listing) = channel();
            self.listing = Some(listing);
            let (from, ctx) = (self.asked.clone(), ctx.clone());
            std::thread::spawn(move || {
                let mut all = vec![];
                from.iter().for_each(|p| list(p, 4, &mut all));
                if send.send(all).is_ok() {
                    ctx.request_repaint();
                }
            });
        }
        if self.files.is_empty() {
            return None;
        }
        if self.order.len() != self.files.len() || self.shuffled != set.shuffle {
            self.arrange(set.shuffle);
            // Go on with the picture of the last time.
            let last = self.order.iter().position(|i| self.files[*i] == set.now);
            if let Some(i) = last {
                if set.shuffle { self.order.swap(0, i) } else { self.at = i }
            }
            self.changed = Some(Instant::now());
        }
        let wait = Duration::from_secs(set.every as u64 * 60);
        let due = self.changed.is_none_or(|t| t.elapsed() >= wait);
        if set.every > 0 && due && self.files.len() > 1 && !busy && ctx.input(|i| i.focused) {
            self.next();
        }
        if self.at >= self.order.len() {
            self.arrange(set.shuffle);
        }
        let path = self.files[self.order[self.at]].clone();
        if set.now != path {
            set.now = path.clone();
        }
        Some(path)
    }

    pub fn next(&mut self) {
        self.at += 1;
        self.failed = 0;
        self.changed = Some(Instant::now());
    }

    fn arrange(&mut self, shuffle: bool) {
        self.order = (0..self.files.len()).collect();
        self.at = 0;
        self.shuffled = shuffle;
        if shuffle {
            let mut seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
            for i in (1..self.order.len()).rev() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                self.order.swap(i, (seed % (i as u64 + 1)) as usize);
            }
        }
    }

    fn want(&mut self, ctx: &Context, look: Look) {
        if self.made.as_ref() == Some(&look) || self.coming.as_ref().is_some_and(|(l, _)| *l == look) {
            self.wanted = None;
            return;
        }
        if self.wanted.as_ref().is_none_or(|(l, _)| *l != look) {
            self.wanted = Some((look, Instant::now()));
        }
        // While the window is being resized the old picture is stretched.
        let resized = self.made.as_ref().zip(self.wanted.as_ref()).is_some_and(|(m, (l, _))| m.size != l.size);
        let settled = self.wanted.as_ref().is_some_and(|(_, t)| !resized || t.elapsed() > Duration::from_millis(150));
        if self.coming.is_some() || !settled {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        let Some((look, _)) = self.wanted.take() else { return };
        let (send, coming) = channel();
        let (job, had, ctx) = (look.clone(), self.decoded.clone(), ctx.clone());
        std::thread::spawn(move || {
            let made = prepare(&job, had);
            if send.send(made).is_ok() {
                ctx.request_repaint();
            }
        });
        self.coming = Some((look, coming));
    }
}

fn list(path: &Path, depth: usize, all: &mut Vec<PathBuf>) {
    if !path.is_dir() {
        all.push(path.into());
        return;
    }
    let mut inside: Vec<PathBuf> = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
    inside.sort();
    for p in inside {
        if all.len() >= 10_000 {
            return;
        }
        if p.is_dir() {
            if depth > 0 {
                list(&p, depth - 1, all);
            }
        } else if p.extension().is_some_and(|e| TYPES.iter().any(|t| e.eq_ignore_ascii_case(t))) {
            all.push(p);
        }
    }
}

fn prepare(look: &Look, had: Option<Arc<Decoded>>) -> Result<Done, String> {
    let decoded = match &look.source {
        Source::Gradient(_) => None,
        Source::Picture(path) => {
            let same = had.filter(|d| d.path == *path && d.target == look.size && d.fit == look.effects.fit);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            Some(match same {
                Some(d) => d,
                None => Arc::new(decode(path, look.size, look.effects.fit).map_err(|e| trf("Cannot read {}: {}", &[&name, &e.message()]))?),
            })
        }
    };
    let (sharp, soft) = render(look, decoded.as_deref());
    Ok(Done { sharp, soft, decoded })
}

/// Reads a picture with the codecs of Windows, upright and in the size needed.
fn decode(path: &Path, target: [usize; 2], fit: bool) -> windows::core::Result<Decoded> {
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::{HSTRING, w};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        // Cameras note how they were held.
        let turned = frame.GetMetadataQueryReader().and_then(|m| {
            let mut value = Default::default();
            m.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)?;
            u16::try_from(&value)
        });
        let turn = match turned.unwrap_or(1) {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        let sideways = turn.0 & 1 == 1;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let (across, down) = if sideways { (h, w) } else { (w, h) };
        let (kx, ky) = (target[0] as f64 / across.max(1) as f64, target[1] as f64 / down.max(1) as f64);
        let k = if fit { kx.min(ky) } else { kx.max(ky) };
        // A very long picture would need a lot of memory that is cut off anyway.
        let size = |n: u32| ((n as f64 * k).round() as u32).clamp(1, 16_384);
        // In this order of colours because the scaler works in it.
        let converter = factory.CreateFormatConverter()?;
        converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&converter, size(w), size(h), WICBitmapInterpolationModeFant)?;
        let upright = factory.CreateBitmapFlipRotator()?;
        if turn == WICBitmapTransformRotate0 {
            upright.Initialize(&scaler, turn)?;
        } else {
            // Turning reads in jumps, which is slow without a copy in memory.
            upright.Initialize(&factory.CreateBitmapFromSource(&scaler, WICBitmapCacheOnLoad)?, turn)?;
        }
        upright.GetSize(&mut w, &mut h)?;
        let mut bgra = vec![0; w as usize * h as usize * 4];
        upright.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Decoded { path: path.into(), target, fit, size: [w as usize, h as usize], bgra })
    }
}

type Rgb = [f32; 3];

fn rgb(c: Color) -> Rgb {
    [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0)
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn light(c: Rgb) -> f32 {
    c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114
}

struct Small {
    size: [usize; 2],
    pixels: Vec<Rgb>,
}

impl Small {
    /// Averages blocks of `step` pixels.
    fn new(size: [usize; 2], step: usize, at: impl Fn(usize, usize) -> Rgb) -> Self {
        let [w, h] = size.map(|n| n.div_ceil(step));
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (xs, ys) = (x * step..((x + 1) * step).min(size[0]), y * step..((y + 1) * step).min(size[1]));
                let n = (xs.len() * ys.len()) as f32;
                let mut sum = [0.0; 3];
                for y in ys {
                    for x in xs.clone() {
                        let c = at(x, y);
                        (0..3).for_each(|i| sum[i] += c[i]);
                    }
                }
                pixels.push(sum.map(|v| v / n));
            }
        }
        Small { size: [w, h], pixels }
    }

    /// Three passes of a moving average come close to a true blur.
    fn blur(&mut self, radius: usize) {
        let [w, h] = self.size;
        let mut line = vec![[0.0; 3]; w.max(h)];
        for _ in 0..3 {
            for (count, length, start, step) in [(h, w, w, 1), (w, h, 1, w)] {
                for n in 0..count {
                    let first = n * start;
                    (0..length).for_each(|i| line[i] = self.pixels[first + i * step]);
                    let get = |i: isize| line[i.clamp(0, length as isize - 1) as usize];
                    let r = radius as isize;
                    let mut sum = [0.0; 3];
                    for i in -r..=r {
                        let c = get(i);
                        (0..3).for_each(|k| sum[k] += c[k]);
                    }
                    for i in 0..length {
                        self.pixels[first + i * step] = sum.map(|v| v / (2 * r + 1) as f32);
                        let (new, old) = (get(i as isize + r + 1), get(i as isize - r));
                        (0..3).for_each(|k| sum[k] += new[k] - old[k]);
                    }
                }
            }
        }
    }

    /// The colour at a place given in blocks.
    fn at(&self, x: f32, y: f32) -> Rgb {
        let [w, h] = self.size;
        let (x, y) = ((x - 0.5).clamp(0.0, (w - 1) as f32), (y - 0.5).clamp(0.0, (h - 1) as f32));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let p = |x: usize, y: usize| self.pixels[y * w + x];
        let (tx, ty) = (x - x0 as f32, y - y0 as f32);
        mix(mix(p(x0, y0), p(x1, y0), tx), mix(p(x0, y1), p(x1, y1), tx), ty)
    }
}

/// Paints the window: the picture as it is, and small and blurred.
fn render(look: &Look, picture: Option<&Decoded>) -> (ColorImage, ColorImage) {
    let [w, h] = look.size;
    let e = &look.effects;
    let (ground, accent) = (rgb(look.ground), rgb(look.accent));
    let part = |v: u8| v.min(100) as f32 / 100.0;

    let raw = |d: &Decoded, x: usize, y: usize| -> Rgb {
        let i = (y * d.size[0] + x) * 4;
        let rest = 1.0 - d.bgra[i + 3] as f32 / 255.0;
        std::array::from_fn(|k| d.bgra[i + 2 - k] as f32 / 255.0 + ground[k] * rest)
    };
    // A wide blur needs few pixels.
    let radius = part(e.blur) * w.max(h) as f32 * 0.03;
    let step = (radius / 4.0).max(1.0) as usize;
    let blurred = picture.filter(|_| radius >= 1.0).map(|d| {
        let mut s = Small::new(d.size, step, |x, y| raw(d, x, y));
        s.blur((radius / step as f32 / 1.7).round().max(1.0) as usize);
        s
    });
    let colour = |c: Rgb| {
        let c = if e.gray { [light(c); 3] } else { c };
        mix(mix(ground, c, part(e.opacity)), accent, part(e.tint) * 0.6)
    };
    let mut dim = part(e.dim);
    if let (true, Some(d)) = (e.readable, picture) {
        let places = (0..32 * 32).map(|i| colour(raw(d, (i % 32) * d.size[0] / 32, (i / 32) * d.size[1] / 32)));
        let (mean, base) = (places.map(light).sum::<f32>() / 1024.0, light(ground));
        let limit = if look.dark { 0.32 } else { 0.68 };
        if (look.dark && mean > limit) || (!look.dark && mean < limit) {
            dim = dim.max(((mean - limit) / (mean - base)).clamp(0.0, 0.85));
        }
    }
    let blobs: Vec<(Rgb, Vec2)> = match &look.source {
        Source::Gradient(colours) => {
            let places = [vec2(0.08, 0.05), vec2(0.95, 0.12), vec2(0.78, 0.98), vec2(0.18, 0.92), vec2(0.5, 0.45)];
            colours.iter().map(|c| rgb(*c)).zip(places).collect()
        }
        _ => vec![],
    };
    // Lines of the texture stay as fine as the screen allows.
    let pattern = |x: usize, y: usize| match e.texture {
        Texture::None => false,
        Texture::Grid => x % 36 == 0 || y % 36 == 0,
        Texture::Dots => x % 18 < 2 && y % 18 < 2,
        Texture::Lines => y % 4 == 0,
        Texture::Diagonal => (x + y) % 14 < 2,
    };
    let (mark, strength) = (if look.dark { [1.0; 3] } else { [0.0; 3] }, part(e.strength) * 0.5);

    let pixel = |x: usize, y: usize| -> Rgb {
        let place = vec2(x as f32 / w as f32, y as f32 / h as f32);
        let mut c = match picture {
            Some(d) => {
                let dx = x as isize + (d.size[0] as isize - w as isize) / 2;
                let dy = y as isize + (d.size[1] as isize - h as isize) / 2;
                if dx < 0 || dy < 0 || dx >= d.size[0] as isize || dy >= d.size[1] as isize {
                    ground
                } else {
                    let c = match &blurred {
                        Some(s) => s.at((dx as f32 + 0.5) / step as f32, (dy as f32 + 0.5) / step as f32),
                        None => raw(d, dx as usize, dy as usize),
                    };
                    colour(c)
                }
            }
            None => {
                let (mut sum, mut weight) = (ground.map(|v| v * 0.12), 0.12);
                for (c, at) in &blobs {
                    let near = (-(place - *at).length_sq() * 4.5).exp();
                    (0..3).for_each(|i| sum[i] += c[i] * near);
                    weight += near;
                }
                sum.map(|v| v / weight)
            }
        };
        c = mix(c, ground, dim);
        if e.vignette > 0 {
            let out = ((place - vec2(0.5, 0.5)).length() / 0.707 - 0.35).max(0.0) / 0.65;
            c = mix(c, ground.map(|v| if look.dark { v * 0.4 } else { v }), (out * out * (3.0 - 2.0 * out)).min(1.0) * part(e.vignette));
        }
        if pattern(x, y) {
            c = mix(c, mark, strength);
        }
        // A trace of noise hides the steps between two shades.
        let grain = (noise(x as i32, y as i32) - 0.5) * (1.0 / 255.0 + part(e.grain) * 0.16);
        c.map(|v| (v + grain).clamp(0.0, 1.0))
    };

    let mut out = vec![Color32::BLACK; w * h];
    // Half of the processor: sound may be running.
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2));
    let rows = h.div_ceil(threads);
    std::thread::scope(|s| {
        for (n, out) in out.chunks_mut(rows * w).enumerate() {
            let pixel = &pixel;
            s.spawn(move || {
                for (i, o) in out.iter_mut().enumerate() {
                    let [r, g, b] = pixel(i % w, n * rows + i / w).map(|v| (v * 255.0 + 0.5) as u8);
                    *o = Color32::from_rgb(r, g, b);
                }
            });
        }
    });
    let mut soft = Small::new(look.size, 8, |x, y| {
        let c = out[y * w + x];
        [c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0)
    });
    soft.blur((w.max(h) / 8 / 50).max(1));
    let pixels = soft.pixels.iter().map(|c| c.map(|v| (v * 255.0 + 0.5) as u8)).map(|[r, g, b]| Color32::from_rgb(r, g, b)).collect();
    (ColorImage::new(look.size, out), ColorImage::new(soft.size, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(effects: Effects) -> Look {
        let t = Theme::default();
        Look { size: [320, 200], source: Source::Picture("x".into()), effects, ground: t.background, accent: t.accent, dark: true }
    }

    /// Left half white, right half black.
    fn halves() -> Decoded {
        let bgra = (0..320 * 200).flat_map(|i| if i % 320 < 160 { [255; 4] } else { [0, 0, 0, 255] }).collect();
        Decoded { path: "x".into(), target: [320, 200], fit: false, size: [320, 200], bgra }
    }

    fn at(i: &ColorImage, x: usize, y: usize) -> i32 {
        i.pixels()[y * i.resolution()[0] + x].g() as i32
    }

    #[test]
    fn effects_change_the_picture() {
        let d = halves();
        let (plain, soft) = render(&look(Effects::PLAIN), Some(&d));
        assert!(at(&plain, 10, 100) > 250 && at(&plain, 300, 100) < 4);
        assert_eq!(soft.resolution(), [40, 25]);
        // Near the edge the soft copy is in between.
        assert!((40..215).contains(&at(&soft, 20, 12)));
        let (blurred, _) = render(&look(Effects { blur: 100, ..Effects::PLAIN }), Some(&d));
        assert!((90..165).contains(&at(&blurred, 160, 100)), "{}", at(&blurred, 160, 100));
        let (dimmed, _) = render(&look(Effects { dim: 50, ..Effects::PLAIN }), Some(&d));
        assert!((125..150).contains(&at(&dimmed, 10, 100)));
        let (readable, _) = render(&look(Effects { readable: true, ..Effects::PLAIN }), Some(&d));
        assert!(at(&readable, 10, 100) < 200);
        let (edges, _) = render(&look(Effects { vignette: 100, ..Effects::PLAIN }), Some(&d));
        assert!(at(&edges, 0, 0) < 40 && at(&edges, 120, 100) > 240);
        let (grid, _) = render(&look(Effects { texture: Texture::Grid, strength: 100, ..Effects::PLAIN }), Some(&d));
        assert!(at(&grid, 288, 100) > 100 && at(&grid, 300, 100) < 4);
    }

    #[test]
    fn pictures_are_read_and_scaled() {
        let dir = std::env::temp_dir().join(format!("taperoom-pictures-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("more")).unwrap();
        // A bitmap of 4 x 2 pixels, all red.
        let mut bmp = b"BM".to_vec();
        for n in [54 + 24u32, 0, 54, 40, 4, 2] {
            bmp.extend(n.to_le_bytes());
        }
        bmp.extend([1, 0, 24, 0]);
        bmp.extend([0; 24]);
        (0..8).for_each(|_| bmp.extend([0, 0, 255]));
        let path = dir.join("more").join("red.BMP");
        std::fs::write(&path, bmp).unwrap();
        std::fs::write(dir.join("notes.txt"), "no picture").unwrap();
        let mut all = vec![];
        list(&dir, 4, &mut all);
        assert_eq!(all, [path.clone()]);
        let fill = decode(&path, [200, 200], false).unwrap();
        assert_eq!((fill.size, &fill.bgra[..4]), ([400, 200], &[0, 0, 255, 255][..]));
        assert_eq!(decode(&path, [200, 200], true).unwrap().size, [200, 100]);
        assert!(decode(&dir.join("notes.txt"), [200, 200], true).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
