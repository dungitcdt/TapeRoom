//! Draws the icon of the program and puts it, with its name and version, into the exe.

use std::path::PathBuf;

/// The mark of TapeRoom, two reels on a cassette, as red, green, blue and alpha.
fn mark(size: usize) -> Vec<u8> {
    const FINE: usize = 6;
    let mut out = vec![];
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut cover) = ([0.0f32; 3], 0.0f32);
            for i in 0..FINE * FINE {
                let at = |p: usize, n: usize| (p as f32 + (n as f32 + 0.5) / FINE as f32) / size as f32;
                let (u, v) = (at(x, i % FINE), at(y, i / FINE));
                // A rectangle with round corners, seen from its middle.
                let (dx, dy) = ((u - 0.5).abs() - 0.31, (v - 0.5).abs() - 0.18);
                let far = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
                if far > 0.17 {
                    continue;
                }
                cover += 1.0;
                let reel = ((u - 0.5).abs() - 0.215).hypot(v - 0.5) < 0.125;
                let t = ((u + v) / 2.0).clamp(0.0, 1.0);
                let color = if reel { [28.0, 26.0, 48.0] } else { [122.0 + 122.0 * t, 132.0 + 4.0 * t, 255.0 - 40.0 * t] };
                (0..3).for_each(|c| sum[c] += color[c]);
            }
            out.extend(sum.map(|c| (c / cover.max(1.0)) as u8));
            out.push((cover * 255.0 / (FINE * FINE) as f32) as u8);
        }
    }
    out
}

/// An icon file with uncompressed pictures.
fn ico(sizes: &[usize]) -> Vec<u8> {
    let (mut head, mut body) = (vec![0, 0, 1, 0, sizes.len() as u8, 0], vec![]);
    for &n in sizes {
        let mut picture = vec![];
        picture.extend(40u32.to_le_bytes());
        picture.extend((n as u32).to_le_bytes());
        // Twice the height, for the mask that follows the colours.
        picture.extend((n as u32 * 2).to_le_bytes());
        picture.extend([1, 0, 32, 0]);
        picture.extend([0; 24]);
        for row in mark(n).chunks(n * 4).rev() {
            row.chunks(4).for_each(|p| picture.extend([p[2], p[1], p[0], p[3]]));
        }
        picture.extend(vec![0; n.div_ceil(32) * 4 * n]);
        head.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        head.extend((picture.len() as u32).to_le_bytes());
        head.extend(((6 + 16 * sizes.len() + body.len()) as u32).to_le_bytes());
        body.extend(picture);
    }
    head.extend(body);
    head
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(dir.join("icon.rgba"), mark(64)).unwrap();
    let icon = dir.join("icon.ico");
    std::fs::write(&icon, ico(&[16, 20, 24, 32, 40, 48, 64, 256])).unwrap();
    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon.to_str().unwrap());
    res.set("ProductName", "TapeRoom").set("FileDescription", "TapeRoom").set("CompanyName", "Le Tien Dung").set("LegalCopyright", "© 2026 Le Tien Dung");
    res.compile().unwrap();
}
