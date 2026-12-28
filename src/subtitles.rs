//! Writes the words of a song on the pictures of a video.

use crate::lyrics::{self, Line};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows_core::HSTRING;

/// What is needed to write lyrics on a video.
#[derive(Clone)]
pub struct Words {
    pub lines: Vec<Line>,
    pub font: String,
}

/// In a longer pause, the next line appears this many seconds before it is sung.
const EARLY: f64 = 4.0;

/// Coverage of a text by white, from 0 to 255.
struct Drawn {
    width: usize,
    height: usize,
    ink: Vec<u8>,
}

/// Draws centred text that is broken into lines where it is too wide.
fn draw(text: &str, font: &str, size: usize, width: usize) -> Drawn {
    let mut text: Vec<u16> = text.encode_utf16().collect();
    let how = DT_CENTER | DT_WORDBREAK | DT_NOPREFIX;
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -(size as i32), 0, 0, 0, 700, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, &HSTRING::from(crate::fonts::windows_name(font)),
        );
        let old_font = SelectObject(dc, font.into());
        let mut rect = RECT { right: width as i32, ..Default::default() };
        DrawTextW(dc, &mut text, &mut rect, how | DT_CALCRECT);
        let height = rect.bottom.max(1) as usize;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative: from top to bottom.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let mut ink = vec![0; width * height];
        if let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bitmap.into());
            SetTextColor(dc, windows::Win32::Foundation::COLORREF(0xff_ffff));
            SetBkMode(dc, TRANSPARENT);
            rect = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
            DrawTextW(dc, &mut text, &mut rect, how);
            let _ = GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), width * height);
            ink.iter_mut().zip(pixels).for_each(|(i, p)| *i = p[1]);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
        }
        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        Drawn { width, height, ink }
    }
}

/// Text with a dark rim, placed on the stored picture. Positions are even, as
/// two by two points share a colour.
struct Overlay {
    x: usize,
    y: usize,
    width: usize,
    /// White and black in each point.
    ink: Vec<[u8; 2]>,
}

/// Puts text on pictures of one size.
pub struct Writer<'a> {
    words: &'a Words,
    /// Size of the stored picture, and how far it is turned for watching.
    width: usize,
    height: usize,
    turn: u32,
    ready: Option<([Option<usize>; 2], Option<Overlay>)>,
}

impl<'a> Writer<'a> {
    pub fn new(words: &'a Words, width: usize, height: usize, turn: u32) -> Self {
        Writer { words, width, height, turn: turn % 360, ready: None }
    }

    /// Writes what is sung at `t` on an NV12 picture.
    pub fn write(&mut self, picture: &mut [u8], stride: usize, t: f64) {
        let shown = lyrics::shown(&self.words.lines, t);
        let next = shown.next.filter(|(_, wait)| shown.now.is_some() || *wait < EARLY).map(|(i, _)| i);
        let wanted = [shown.now, next];
        if self.ready.as_ref().is_none_or(|(have, _)| *have != wanted) {
            self.ready = Some((wanted, self.overlay(wanted)));
        }
        let Some((_, Some(o))) = &self.ready else { return };
        // The rows of colour begin after all rows of light, of which there may be more than are seen.
        let rows = picture.len() * 2 / 3 / stride;
        let (light, colour) = picture.split_at_mut(rows * stride);
        let towards = |v: &mut u8, to: i32, by: u8| *v = (*v as i32 + (to - *v as i32) * by as i32 / 255) as u8;
        for (n, row) in o.ink.chunks_exact(o.width).enumerate() {
            let from = (o.y + n) * stride + o.x;
            for (v, [white, black]) in light[from..from + o.width].iter_mut().zip(row) {
                towards(v, 16, *black);
                towards(v, 235, *white);
            }
        }
        for (n, rows) in o.ink.chunks_exact(2 * o.width).enumerate() {
            let from = (o.y / 2 + n) * stride + o.x;
            for (i, uv) in colour[from..from + o.width].chunks_exact_mut(2).enumerate() {
                let most = |k: usize| rows[k][0].max(rows[k][1]) as u32;
                let sum = most(2 * i) + most(2 * i + 1) + most(o.width + 2 * i) + most(o.width + 2 * i + 1);
                uv.iter_mut().for_each(|c| towards(c, 128, (sum / 4) as u8));
            }
        }
    }

    fn overlay(&self, [now, next]: [Option<usize>; 2]) -> Option<Overlay> {
        let lying = self.turn % 180 != 0;
        let (width, height) = if lying { (self.height, self.width) } else { (self.width, self.height) };
        let size = (width.min(height) as f32 * 0.075).max(10.0) as usize;
        let rim = size.div_ceil(14);
        let room = width * 9 / 10;
        let text = |i: Option<usize>, size: usize| i.map(|i| draw(self.words.lines[i].text.trim(), &self.words.font, size, room));
        // The line to come is smaller and fainter.
        let parts: Vec<(Drawn, u32)> = [(text(now, size), 255), (text(next, size * 7 / 10), 165)].into_iter().filter_map(|(d, a)| Some((d?, a))).collect();
        if parts.is_empty() {
            return None;
        }
        let tall = (parts.iter().map(|(d, _)| d.height + 2 * rim).sum::<usize>().next_multiple_of(2)).min(height / 2 * 2);
        let wide = (room + 2 * rim).min(width) / 2 * 2;
        let mut ink = vec![[0u8; 2]; wide * tall];
        let mut top = 0;
        for (d, strength) in &parts {
            for (i, v) in d.ink.iter().enumerate().filter(|(_, v)| **v > 0) {
                let (x, y) = (i % d.width + rim, i / d.width + rim + top);
                if x >= wide || y >= tall {
                    continue;
                }
                let v = (*v as u32 * strength / 255) as u8;
                ink[y * wide + x][0] = ink[y * wide + x][0].max(v);
                for dy in 0..=2 * rim {
                    for dx in 0..=2 * rim {
                        let (a, b) = (dx.abs_diff(rim), dy.abs_diff(rim));
                        let (x, y) = (x + dx - rim, y + dy - rim);
                        if a * a + b * b <= rim * rim + 1 && x < wide && y < tall {
                            let k = &mut ink[y * wide + x][1];
                            *k = (*k).max(v);
                        }
                    }
                }
            }
            top += d.height + 2 * rim;
        }
        let x = (width - wide) / 4 * 2;
        let y = (height * 94 / 100).saturating_sub(tall).min(height - tall) / 2 * 2;
        if self.turn == 0 {
            return Some(Overlay { x, y, width: wide, ink });
        }
        // Lay it down the way the picture is stored.
        let w = if lying { tall } else { wide };
        let mut turned = vec![[0u8; 2]; wide * tall];
        for (i, v) in ink.into_iter().enumerate() {
            let (cx, cy) = (i % wide, i / wide);
            let (sx, sy) = match self.turn {
                90 => (cy, wide - 1 - cx),
                180 => (wide - 1 - cx, tall - 1 - cy),
                _ => (tall - 1 - cy, cx),
            };
            turned[sy * w + sx] = v;
        }
        let (x, y) = match self.turn {
            90 => (y, width - wide - x),
            180 => (width - wide - x, height - tall - y),
            _ => (height - tall - y, x),
        };
        Some(Overlay { x: x / 2 * 2, y: y / 2 * 2, width: w, ink: turned })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stays_inside_the_picture() {
        let long = "Một câu hát thật dài để phải xuống dòng khi màn hình quá hẹp ".repeat(6);
        let words = Words { lines: lyrics::read(format!("[00:01.00]Ngắn\n[00:02.00]{long}").as_bytes()), font: "Segoe UI".into() };
        for (w, h) in [(1920, 1080), (640, 360), (320, 240), (608, 1080)] {
            for turn in [0, 90, 180, 270] {
                let mut writer = Writer::new(&words, w, h, turn);
                for t in [0.0, 1.5, 2.5] {
                    let stride = w + 32;
                    let mut picture = vec![90u8; stride * h * 3 / 2];
                    writer.write(&mut picture, stride, t);
                    let o = writer.ready.as_ref().unwrap().1.as_ref().unwrap();
                    let tall = o.ink.len() / o.width;
                    assert!(o.x + o.width <= w && o.y + tall <= h && tall.is_multiple_of(2) && o.width.is_multiple_of(2));
                    let light = &picture[..stride * h];
                    assert!(light.iter().any(|v| *v > 200) || t == 0.0);
                    assert!(light.chunks(stride).all(|r| r[w..].iter().all(|v| *v == 90)));
                }
                let mut picture = vec![90u8; w * h * 3 / 2];
                writer.write(&mut picture, w, 100.0);
                assert!(picture.iter().all(|v| *v == 90));
            }
        }
    }
}
