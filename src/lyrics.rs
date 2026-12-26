//! The words of a song and when each line is sung.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Seconds on the timeline. A line that has none yet is not shown while the music plays.
    pub time: Option<f64>,
    /// An empty line with a time is a pause.
    pub text: String,
}

/// The last line is taken away after this many seconds, as nothing follows it.
const LAST: f64 = 10.0;

/// What to show at a moment, as places in the list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub now: Option<usize>,
    /// The next line with words, and the seconds until it begins.
    pub next: Option<(usize, f64)>,
}

pub fn shown(lines: &[Line], t: f64) -> Shown {
    let timed = || lines.iter().enumerate().filter_map(|(i, l)| l.time.map(|at| (i, at)));
    let now = timed().filter(|(_, at)| *at <= t).max_by(|a, b| a.1.total_cmp(&b.1));
    let later = timed().filter(|(_, at)| *at > t).min_by(|a, b| a.1.total_cmp(&b.1));
    let words = |i: usize| !lines[i].text.trim().is_empty();
    Shown {
        now: now.filter(|(i, at)| words(*i) && (later.is_some() || t - at < LAST)).map(|(i, _)| i),
        next: timed().filter(|(i, at)| *at > t && words(*i)).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, at)| (i, at - t)),
    }
}

/// Gives a line its time. Lines that would then be out of order lose theirs.
pub fn set_time(lines: &mut [Line], i: usize, t: f64) {
    for (n, l) in lines.iter_mut().enumerate() {
        if l.time.is_some_and(|at| (n < i && at > t) || (n > i && at <= t)) {
            l.time = None;
        }
    }
    lines[i].time = Some(t);
}

/// The first line with words from `from` on.
pub fn with_words(lines: &[Line], from: usize) -> Option<usize> {
    (from..lines.len()).find(|i| !lines[*i].text.trim().is_empty())
}

/// Moves all lines, but none in front of the beginning.
pub fn shift(lines: &mut [Line], by: f64) {
    let first = lines.iter().filter_map(|l| l.time).fold(f64::MAX, f64::min);
    for t in lines.iter_mut().filter_map(|l| l.time.as_mut()) {
        *t += by.max(-first);
    }
}

pub fn text(lines: &[Line]) -> String {
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
}

/// Takes over an edited text. Lines that are still the same keep their times.
pub fn set_text(lines: &mut Vec<Line>, text: &str) {
    let new: Vec<&str> = if text.is_empty() { vec![] } else { text.split('\n').map(|l| l.trim_end_matches('\r')).collect() };
    let same = |a: &Line, b: &&str| a.text == *b;
    let head = lines.iter().zip(&new).take_while(|(a, b)| same(a, b)).count();
    let most = lines.len().min(new.len()) - head;
    let tail = lines.iter().rev().zip(new.iter().rev()).take(most).take_while(|(a, b)| same(a, b)).count();
    // With as many lines as before, only words were changed.
    let equal = lines.len() == new.len();
    let old = std::mem::take(lines);
    *lines = new.iter().enumerate().map(|(i, text)| {
        let time = if i < head || equal {
            old[i].time
        } else if i >= new.len() - tail {
            old[old.len() - (new.len() - i)].time
        } else {
            None
        };
        Line { time, text: text.to_string() }
    }).collect();
}

/// `mm:ss`, with a fraction after a point or a colon.
fn read_time(s: &str) -> Option<f64> {
    let (m, s) = s.trim().split_once(':')?;
    let seconds: f64 = s.replacen(':', ".", 1).parse().ok()?;
    Some(m.parse::<u32>().ok()? as f64 * 60.0 + seconds).filter(|t| t.is_finite() && *t >= 0.0)
}

/// Reads an LRC file, or plain text with one line of words in each line.
pub fn read(bytes: &[u8]) -> Vec<Line> {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|b| f([b[0], b[1]])).collect::<Vec<_>>());
    let text = match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let mut offset = 0.0;
    // With the time to sort by: lines without one stay behind the line before them.
    let mut found: Vec<(f64, Line)> = vec![];
    let mut last = 0.0;
    'lines: for line in text.lines() {
        let mut rest = line.trim();
        let mut times = vec![];
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(t) = read_time(tag) {
                times.push(t);
            } else if let Some((name, value)) = tag.split_once(':').filter(|(n, _)| n.chars().all(|c| c.is_ascii_alphabetic() || c == '#')) {
                // Such as the title and the artist.
                if name.eq_ignore_ascii_case("offset") {
                    offset = value.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
                }
                continue 'lines;
            } else {
                break;
            }
            rest = after.trim_start();
        }
        let text = without_word_times(rest);
        if times.is_empty() {
            found.push((last, Line { time: None, text: text.clone() }));
        }
        // A chorus has a time for each time it is sung.
        for t in times {
            last = t;
            found.push((t, Line { time: Some(t), text: text.clone() }));
        }
    }
    if found.iter().any(|(_, l)| l.time.is_some()) {
        found.retain(|(_, l)| l.time.is_some() || !l.text.is_empty());
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut lines: Vec<Line> = found.into_iter().map(|(_, l)| l).collect();
    while lines.last().is_some_and(|l| l.time.is_none() && l.text.is_empty()) {
        lines.pop();
    }
    for t in lines.iter_mut().filter_map(|l| l.time.as_mut()) {
        *t = (*t - offset).max(0.0);
    }
    lines
}

/// Some files have a time in front of every word, such as `<00:12.30>`.
fn without_word_times(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match rest[1..].split_once('>') {
            Some((tag, after)) if read_time(tag).is_some() => rest = after,
            _ => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

pub fn write(lines: &[Line]) -> String {
    let mut out = String::new();
    for l in lines {
        if let Some(t) = l.time {
            let c = (t * 100.0).round() as u64;
            out += &format!("[{:02}:{:02}.{:02}]", c / 6000, c / 100 % 60, c % 100);
        }
        out += &l.text;
        out += "\r\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_files_are_read_and_written() {
        let file = "\u{feff}[ti:Bài hát]\n[00:12.30]Câu một\r\n[00:20.5][01:00:25] <00:20.50>Điệp <00:21.00>khúc\n[00:30.00]\n[Chorus]\n";
        let lines = read(file.as_bytes());
        let expected = [(Some(12.3), "Câu một"), (Some(20.5), "Điệp khúc"), (Some(30.0), ""), (None, "[Chorus]"), (Some(60.25), "Điệp khúc")];
        assert_eq!(lines.iter().map(|l| (l.time, l.text.as_str())).collect::<Vec<_>>(), expected);
        let again = read(write(&lines).as_bytes());
        assert_eq!(again, lines);
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("[offset:500]\n[00:01.00]Mưa".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(read(&wide), [Line { time: Some(0.5), text: "Mưa".into() }]);
        // Plain text keeps its empty lines.
        assert_eq!(text(&read(b"a\n\nb < c\n\n")), "a\n\nb < c");
        assert!(read(b"").is_empty());
    }

    #[test]
    fn the_right_line_is_shown() {
        let lines = read(b"[00:10.00]one\n[00:14.00]\n[00:20.00]two\nlater\n");
        assert_eq!(shown(&lines, 5.0), Shown { now: None, next: Some((0, 5.0)) });
        assert_eq!(shown(&lines, 10.0), Shown { now: Some(0), next: Some((2, 10.0)) });
        assert_eq!(shown(&lines, 15.0), Shown { now: None, next: Some((2, 5.0)) });
        assert_eq!(shown(&lines, 25.0), Shown { now: Some(2), next: None });
        assert_eq!(shown(&lines, 31.0), Shown::default());
    }

    #[test]
    fn times_stay_with_their_lines() {
        let mut lines = read(b"[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n");
        let times = |l: &[Line]| l.iter().map(|l| l.time).collect::<Vec<_>>();
        set_text(&mut lines, "a\nnew\nb\nc");
        assert_eq!(times(&lines), [Some(1.0), None, Some(2.0), Some(3.0)]);
        set_text(&mut lines, "a\nnew\nB!\nc");
        assert_eq!(times(&lines), [Some(1.0), None, Some(2.0), Some(3.0)]);
        set_text(&mut lines, "a\nc");
        assert_eq!(times(&lines), [Some(1.0), Some(3.0)]);
        // The third is sung again before the time of the second.
        set_text(&mut lines, "a\nc\nd");
        set_time(&mut lines, 2, 2.0);
        assert_eq!(times(&lines), [Some(1.0), None, Some(2.0)]);
        shift(&mut lines, -5.0);
        assert_eq!(times(&lines), [Some(0.0), None, Some(1.0)]);
        set_text(&mut lines, "");
        assert!(lines.is_empty() && text(&lines).is_empty());
    }
}
