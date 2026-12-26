//! Fonts installed in Windows.

use windows::Win32::Foundation::LPARAM;
use windows::Win32::Graphics::Gdi::*;
use windows_core::{HSTRING, PCWSTR};

/// Names of the outline fonts that can write Vietnamese, and so English too.
pub fn families() -> Vec<String> {
    unsafe extern "system" fn each(font: *const LOGFONTW, metrics: *const TEXTMETRICW, kind: u32, out: LPARAM) -> i32 {
        const TRUETYPE: u32 = 4;
        const POSTSCRIPT_OUTLINES: u32 = 0x20000;
        unsafe {
            let name = &(*font).lfFaceName;
            let name = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())]);
            // Names with @ are for vertical text.
            let outlines = kind == TRUETYPE || (*metrics.cast::<NEWTEXTMETRICW>()).ntmFlags & POSTSCRIPT_OUTLINES != 0;
            if outlines && !name.starts_with('@') {
                (*(out.0 as *mut Vec<String>)).push(name);
            }
        }
        1
    }
    let mut names: Vec<String> = vec![];
    unsafe {
        let dc = GetDC(None);
        let any = LOGFONTW { lfCharSet: VIETNAMESE_CHARSET, ..Default::default() };
        EnumFontFamiliesExW(dc, &any, Some(each), LPARAM(&raw mut names as isize), 0);
        ReleaseDC(None, dc);
    }
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    // Fonts with all weights in one file are listed again for each weight, some with a cut name.
    let same = |a: &str, b: &str| {
        let size = |name| with_font(name, 400, |dc| unsafe { (GetFontData(dc, FVAR, 0, None, 0), GetFontData(dc, 0, 0, None, 0)) });
        let (a, b) = (size(a), size(b));
        a.0 != u32::MAX && a == b
    };
    // Some fonts claim the language without having its letters.
    names.retain(|name| {
        let letters: Vec<u16> = "ăâđêôơưẠạảãàáậẫặẵệễịỉĩọộỗợỡụữựỳỵỷỹ".encode_utf16().collect();
        let mut glyphs = vec![0u16; letters.len()];
        with_font(name, 400, |dc| unsafe {
            GetGlyphIndicesW(dc, PCWSTR(letters.as_ptr()), letters.len() as i32, glyphs.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS);
        });
        !glyphs.contains(&0xffff)
    });
    let mut kept: Vec<String> = vec![];
    for name in names {
        let is_weight = kept.iter().any(|k| name.strip_prefix(k.as_str()).is_some_and(|rest| rest.starts_with(' ')) && same(k, &name));
        if !is_weight {
            kept.push(name);
        }
    }
    kept
}

const FVAR: u32 = u32::from_le_bytes(*b"fvar");

fn with_font<R>(family: &str, weight: i32, f: impl FnOnce(HDC) -> R) -> R {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(
            -16, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, 0, &HSTRING::from(family),
        );
        let old = SelectObject(dc, font.into());
        let result = f(dc);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        result
    }
}

/// The file of a font, and which of the fonts in it is meant.
pub fn load(family: &str, weight: i32) -> Option<(Vec<u8>, u32)> {
    const COLLECTION: u32 = u32::from_le_bytes(*b"ttcf");
    with_font(family, weight, |dc| unsafe {
        let read = |table: u32| {
            let size = GetFontData(dc, table, 0, None, 0);
            if size == u32::MAX || size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            (GetFontData(dc, table, 0, Some(data.as_mut_ptr().cast()), size) == size).then_some(data)
        };
        // Windows replaces an unknown font by another one.
        let mut name = [0u16; 64];
        let len = GetTextFaceW(dc, Some(&mut name)).max(1) as usize - 1;
        let found = String::from_utf16_lossy(&name[..len.min(63)]).eq_ignore_ascii_case(family);
        if !found {
            None
        } else if let Some(all) = read(COLLECTION) {
            // Without the tag the data starts at the chosen font, which tells its place.
            let start = all.len() as u32 - GetFontData(dc, 0, 0, None, 0).min(all.len() as u32);
            let number = |at: usize| all.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
            let index = (0..number(8).unwrap_or(0)).find(|i| number(12 + 4 * *i as usize) == Some(start));
            Some((all, index.unwrap_or(0)))
        } else {
            read(0).map(|d| (d, 0))
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_fonts_are_listed_and_loaded() {
        let names = super::families();
        assert!(names.iter().any(|n| n == "Segoe UI") && names.iter().any(|n| n == "Arial"), "{names:?}");
        assert!(!names.iter().any(|n| n == "Wingdings"));
        for name in &names {
            assert!(super::load(name, 400).is_some_and(|(d, _)| d.len() > 1000), "{name}");
        }
        assert!(super::load("No such font", 400).is_none());
    }
}
