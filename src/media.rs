//! Reading audio and video files. WAV is parsed directly; everything else goes
//! through Media Foundation, the decoder built into Windows.
//!
//! Audio is decoded completely into memory, off the UI thread, so playback
//! never waits for a decoder.

use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail, ensure};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, HSTRING};

pub const PEAK_SIZES: [usize; 2] = [256, 8192];

pub struct AudioSource {
    /// One or two channels, resampled to the engine rate.
    pub channels: Vec<Vec<f32>>,
    pub rate: u32,
    /// (min, max) per `PEAK_SIZES` samples, over all channels.
    peaks: [Vec<[f32; 2]>; 2],
}

impl AudioSource {
    pub fn new(channels: Vec<Vec<f32>>, rate: u32) -> Self {
        let [fine, coarse] = PEAK_SIZES;
        let mut peaks = [vec![], vec![]];
        peaks[0] = vec![[f32::MAX, f32::MIN]; channels[0].len().div_ceil(fine)];
        for ch in &channels {
            for (p, chunk) in peaks[0].iter_mut().zip(ch.chunks(fine)) {
                *p = widen(*p, min_max(chunk));
            }
        }
        peaks[1] = peaks[0].chunks(coarse / fine).map(|c| c.iter().copied().reduce(widen).unwrap()).collect();
        AudioSource { channels, rate, peaks }
    }

    pub fn duration(&self) -> f64 {
        self.channels[0].len() as f64 / self.rate as f64
    }

    /// Lowest and highest sample in a range, for drawing.
    pub fn range(&self, from: usize, to: usize) -> Option<[f32; 2]> {
        let to = to.max(from + 1).min(self.channels[0].len());
        if from >= to {
            return None;
        }
        for (level, size) in PEAK_SIZES.iter().enumerate().rev() {
            if to - from >= size * 2 {
                let p = &self.peaks[level];
                return p[from / size..(to / size).min(p.len())].iter().copied().reduce(widen);
            }
        }
        self.channels.iter().map(|c| min_max(&c[from..to])).reduce(widen)
    }
}

fn min_max(s: &[f32]) -> [f32; 2] {
    s.iter().fold([f32::MAX, f32::MIN], |[lo, hi], v| [lo.min(*v), hi.max(*v)])
}

pub fn widen(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// Loads a file and converts it to `rate`. Blocking; call from a worker thread.
pub fn load_audio(path: &Path, rate: u32) -> Result<AudioSource> {
    let is_wav = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    let direct = if is_wav { read_wav(path).ok() } else { None };
    let (interleaved, ch, src_rate) = match direct {
        Some(a) => a,
        None => decode_audio(path)?,
    };
    ensure!(!interleaved.is_empty(), "{}", trf("{} contains no audio", &[&path.display()]));
    let channels = split_channels(&interleaved, ch);
    drop(interleaved);
    // Each channel is resampled on its own core.
    let channels = std::thread::scope(|s| {
        let jobs: Vec<_> = channels.into_iter().map(|c| s.spawn(move || resample(c, src_rate, rate))).collect();
        jobs.into_iter().map(|j| j.join().expect("resampler panicked")).collect()
    });
    Ok(AudioSource::new(channels, rate))
}

/// Mono and stereo pass through; surround is folded down to stereo.
fn split_channels(data: &[f32], ch: usize) -> Vec<Vec<f32>> {
    if ch <= 2 {
        return (0..ch).map(|c| data.iter().skip(c).step_by(ch).copied().collect()).collect();
    }
    let side = |c: usize| {
        data.chunks_exact(ch)
            .map(|f| {
                let center = f[2];
                // Order is L R C LFE then left/right pairs. LFE is dropped.
                let rear: f32 = (4 + c..ch).step_by(2).map(|i| f[i]).sum();
                (f[c] + 0.707 * (center + rear)) * 0.6
            })
            .collect()
    };
    vec![side(0), side(1)]
}

fn read_wav(path: &Path) -> Result<(Vec<f32>, usize, u32)> {
    let file = std::fs::read(path)?;
    ensure!(file.len() > 12 && &file[..4] == b"RIFF" && &file[8..12] == b"WAVE", "not a WAV file");
    let u16_at = |p: usize| u16::from_le_bytes([file[p], file[p + 1]]);
    let u32_at = |p: usize| u32::from_le_bytes(file[p..p + 4].try_into().unwrap());
    let mut format = None;
    let mut at = 12;
    while at + 8 <= file.len() {
        let body = at + 8;
        let size = u32_at(at + 4) as usize;
        match &file[at..at + 4] {
            b"fmt " if size >= 16 && body + size <= file.len() => {
                let mut tag = u16_at(body);
                if tag == 0xFFFE && size >= 26 {
                    tag = u16_at(body + 24);
                }
                format = Some((tag, u16_at(body + 2) as usize, u32_at(body + 4), u16_at(body + 14)));
            }
            b"data" => {
                let (tag, ch, rate, bits) = format.context("WAV has no format")?;
                ensure!(ch > 0 && rate > 0, "WAV has an invalid format");
                // A crashed recording has a stale size; take what is there.
                let end = body.saturating_add(size).min(file.len());
                let data = &file[body..end];
                let samples: Vec<f32> = match (tag, bits) {
                    (3, 32) => data.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect(),
                    (1, 16) => {
                        data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
                    }
                    (1, 24) => data
                        .chunks_exact(3)
                        .map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8388608.0)
                        .collect(),
                    (1, 32) => data
                        .chunks_exact(4)
                        .map(|b| i32::from_le_bytes(b.try_into().unwrap()) as f32 / 2147483648.0)
                        .collect(),
                    _ => bail!("unusual WAV format"),
                };
                return Ok((samples, ch, rate));
            }
            _ => {}
        }
        at = body.saturating_add(size).saturating_add(size & 1);
    }
    bail!("WAV has no data")
}

/// Band-limited resampling with a windowed sinc kept in a phase table.
pub fn resample(input: Vec<f32>, from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return input;
    }
    const PHASES: usize = 512;
    let ratio = to as f64 / from as f64;
    let cutoff = ratio.min(1.0) * 0.97;
    let half = (24.0 / cutoff).ceil() as usize;
    let taps = half * 2;
    let mut table = vec![0f32; (PHASES + 1) * taps];
    for (p, row) in table.chunks_exact_mut(taps).enumerate() {
        let frac = p as f64 / PHASES as f64;
        for (i, w) in row.iter_mut().enumerate() {
            let x = i as f64 - (half as f64 - 1.0) - frac;
            let sinc = if x.abs() < 1e-9 {
                cutoff
            } else {
                (std::f64::consts::PI * x * cutoff).sin() / (std::f64::consts::PI * x)
            };
            let u = (x / half as f64).clamp(-1.0, 1.0) * std::f64::consts::PI;
            *w = (sinc * (0.42 + 0.5 * u.cos() + 0.08 * (2.0 * u).cos())) as f32;
        }
        // Equal gain at every phase, otherwise the table adds a faint whine.
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|w| *w /= sum);
    }
    let out_len = (input.len() as f64 * ratio).round() as usize;
    let mut padded = vec![0f32; half - 1];
    padded.extend_from_slice(&input);
    padded.resize(padded.len() + taps + 1, 0.0);
    drop(input);
    (0..out_len)
        .map(|n| {
            let t = n as f64 * from as f64 / to as f64;
            let base = t as usize;
            let phase = (t - base as f64) * PHASES as f64;
            let row = phase as usize;
            let mix = (phase - row as f64) as f32;
            let src = &padded[base..base + taps];
            let (a, b) = (&table[row * taps..][..taps], &table[(row + 1) * taps..][..taps]);
            // Eight running sums let the compiler use SIMD.
            let mut acc = [0f32; 8];
            for ((s, a), b) in src.chunks_exact(8).zip(a.chunks_exact(8)).zip(b.chunks_exact(8)) {
                for i in 0..8 {
                    acc[i] += s[i] * (a[i] + (b[i] - a[i]) * mix);
                }
            }
            let rest = taps / 8 * 8;
            let tail: f32 = (rest..taps).map(|i| src[i] * (a[i] + (b[i] - a[i]) * mix)).sum();
            acc.iter().sum::<f32>() + tail
        })
        .collect()
}

pub const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const END: u32 = MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;

/// Media Foundation counts time in units of 100 ns.
pub const TICKS: f64 = 1e7;

pub fn start_media_foundation() -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).context(tr("Windows media support is not available"))
    }
}

pub fn open(path: &Path, video: bool) -> Result<IMFSourceReader> {
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs: IMFAttributes = attrs.context("no attributes")?;
        if video {
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        }
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path), &attrs)
            .with_context(|| trf("Windows cannot open {}", &[&path.display()]))?;
        reader.SetStreamSelection(ALL, false)?;
        reader
            .SetStreamSelection(if video { VIDEO } else { AUDIO }, true)
            .with_context(|| { let p = path.display(); if video { trf("{} has no video track", &[&p]) } else { trf("{} has no audio track", &[&p]) } })?;
        Ok(reader)
    }
}

pub fn set_output(reader: &IMFSourceReader, stream: u32, major: GUID, sub: GUID, size: Option<u64>) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &major)?;
        t.SetGUID(&MF_MT_SUBTYPE, &sub)?;
        if let Some(size) = size {
            t.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
        }
        reader.SetCurrentMediaType(stream, None, &t)?;
        Ok(reader.GetCurrentMediaType(stream)?)
    }
}

pub struct Sample {
    pub time: i64,
    pub data: Option<IMFSample>,
    pub end: bool,
}

pub fn read(reader: &IMFSourceReader, stream: u32) -> Result<Sample> {
    let (mut flags, mut time, mut data) = (0u32, 0i64, None);
    unsafe {
        reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut data))?;
    }
    Ok(Sample { time, data, end: flags & END != 0 })
}

pub fn with_bytes<T>(sample: &IMFSample, f: impl FnOnce(&[u8]) -> T) -> Result<T> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        let out = f(std::slice::from_raw_parts(ptr, len as usize));
        buffer.Unlock()?;
        Ok(out)
    }
}

fn decode_audio(path: &Path) -> Result<(Vec<f32>, usize, u32)> {
    start_media_foundation()?;
    let reader = open(path, false)?;
    let t = set_output(&reader, AUDIO, MFMediaType_Audio, MFAudioFormat_Float, None)
        .context(tr("Windows has no decoder for this audio format"))?;
    let (ch, rate) = unsafe { (t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize, t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?) };
    let mut out = Vec::new();
    if let Some(d) = duration(&reader) {
        out.reserve((d * rate as f64) as usize * ch + 65536);
    }
    let mut first = true;
    loop {
        let s = read(&reader, AUDIO)?;
        if let Some(data) = &s.data {
            if first && s.time > 0 {
                // Audio that starts late in a video must stay in sync with it.
                out.resize((s.time as f64 / TICKS * rate as f64).round() as usize * ch, 0.0);
            }
            first = false;
            with_bytes(data, |b| out.extend(b.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()))))?;
        }
        if s.end {
            return Ok((out, ch, rate));
        }
    }
}

fn duration(reader: &IMFSourceReader) -> Option<f64> {
    unsafe {
        let v = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok()?;
        Some(u64::try_from(&v).ok()? as f64 / TICKS)
    }
}

pub struct VideoInfo {
    pub duration: f64,
    pub has_audio: bool,
}

pub fn probe_video(path: &Path) -> Result<VideoInfo> {
    start_media_foundation()?;
    let reader = open(path, true)?;
    set_output(&reader, VIDEO, MFMediaType_Video, MFVideoFormat_RGB32, None)
        .context(tr("Windows has no decoder for this video format"))?;
    let duration = duration(&reader).context(tr("The length of this video is unknown"))?;
    let has_audio = unsafe { reader.GetNativeMediaType(AUDIO, 0).is_ok() };
    Ok(VideoInfo { duration, has_audio })
}

#[derive(Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    pub time: f64,
}

/// Reads frames near a requested time, seeking only when that is cheaper.
pub struct VideoReader {
    reader: IMFSourceReader,
    width: usize,
    height: usize,
    stride: i32,
    last: i64,
    current: Option<(i64, IMFSample)>,
    next: Option<(i64, IMFSample)>,
    ended: bool,
}

impl VideoReader {
    pub fn open(path: &Path) -> Result<Self> {
        start_media_foundation()?;
        let reader = open(path, true)?;
        let split = |v: u64| ((v >> 32) as u32, v as u32);
        let full = set_output(&reader, VIDEO, MFMediaType_Video, MFVideoFormat_RGB32, None)
            .context(tr("Windows has no decoder for this video format"))?;
        let (w, h) = split(unsafe { full.GetUINT64(&MF_MT_FRAME_SIZE)? });
        // A preview needs no more than this, and small frames are much faster.
        let scale = (960.0 / w.max(h) as f64).min(1.0);
        let even = |v: u32| ((v as f64 * scale / 2.0).round() as u64 * 2).max(2);
        let small = even(w) << 32 | even(h);
        let t = set_output(&reader, VIDEO, MFMediaType_Video, MFVideoFormat_RGB32, Some(small)).unwrap_or(full);
        let (w, h) = split(unsafe { t.GetUINT64(&MF_MT_FRAME_SIZE)? });
        let stride = unsafe { t.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.map_or(w as i32 * 4, |s| s as i32);
        let last = duration(&reader).map_or(i64::MAX, |d| (d * TICKS) as i64 - 1);
        Ok(VideoReader {
            last,
            reader,
            width: w as usize,
            height: h as usize,
            stride,
            current: None,
            next: None,
            ended: false,
        })
    }

    /// The frame visible at `t` seconds, or `None` if it is already showing.
    pub fn frame_at(&mut self, t: f64) -> Result<Option<Frame>> {
        // Windows refuses to seek past the end.
        let want = ((t * TICKS) as i64).min(self.last).max(0);
        let shown = self.current.as_ref().map(|c| c.0);
        let far = 2 * TICKS as i64;
        if shown.is_none_or(|c| want < c) || self.next.as_ref().is_some_and(|n| want > n.0 + far) {
            unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(want))? };
            (self.current, self.next, self.ended) = (None, None, false);
        }
        loop {
            if self.next.is_none() && !self.ended {
                let s = read(&self.reader, VIDEO)?;
                self.ended = s.end;
                self.next = s.data.map(|d| (s.time, d));
                if self.next.is_none() {
                    continue;
                }
            }
            match &self.next {
                Some(n) if n.0 <= want || self.current.is_none() => self.current = self.next.take(),
                _ => break,
            }
        }
        match &self.current {
            Some((time, sample)) if Some(*time) != shown => Ok(Some(self.convert(*time, sample)?)),
            _ => Ok(None),
        }
    }

    fn convert(&self, time: i64, sample: &IMFSample) -> Result<Frame> {
        let (w, h) = (self.width, self.height);
        let stride = self.stride.unsigned_abs() as usize;
        with_bytes(sample, |b| {
            ensure!(b.len() >= stride * (h - 1) + w * 4, "video frame is too short");
            let mut rgba = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                let row = if self.stride < 0 { h - 1 - y } else { y };
                for p in b[row * stride..][..w * 4].chunks_exact(4) {
                    rgba.extend_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
            Ok(Frame { width: w, height: h, rgba, time: time as f64 / TICKS })
        })?
    }
}

#[derive(Default)]
struct Mailbox {
    want: Option<f64>,
    frame: Option<Frame>,
    error: Option<String>,
    quit: bool,
}

/// Decodes on its own thread. Only the newest request counts, so a slow decoder
/// skips frames instead of falling behind.
pub struct VideoPlayer {
    pub path: PathBuf,
    mail: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl VideoPlayer {
    pub fn new(path: PathBuf, notify: impl Fn() + Send + 'static) -> Self {
        let mail = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let (shared, file) = (mail.clone(), path.clone());
        std::thread::spawn(move || {
            let (lock, wake) = &*shared;
            let run = || -> Result<()> {
                let mut reader = VideoReader::open(&file)?;
                loop {
                    let mut m = lock.lock().unwrap();
                    while m.want.is_none() && !m.quit {
                        m = wake.wait(m).unwrap();
                    }
                    if m.quit {
                        return Ok(());
                    }
                    let want = m.want.take().unwrap();
                    drop(m);
                    if let Some(frame) = reader.frame_at(want)? {
                        lock.lock().unwrap().frame = Some(frame);
                        notify();
                    }
                }
            };
            if let Err(e) = run() {
                lock.lock().unwrap().error = Some(format!("{e:#}"));
                notify();
            }
        });
        VideoPlayer { path, mail }
    }

    pub fn request(&self, t: f64) {
        self.mail.0.lock().unwrap().want = Some(t);
        self.mail.1.notify_one();
    }

    pub fn take_frame(&self) -> Option<Frame> {
        self.mail.0.lock().unwrap().frame.take()
    }

    pub fn take_error(&self) -> Option<String> {
        self.mail.0.lock().unwrap().error.take()
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.mail.0.lock().unwrap().quit = true;
        self.mail.1.notify_one();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("taperoom-{}-{name}", std::process::id()))
    }

    fn sine(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        (0..(rate as f64 * secs) as usize)
            .map(|i| (std::f64::consts::TAU * freq * i as f64 / rate as f64).sin() as f32 * 0.5)
            .collect()
    }

    #[test]
    fn resampling_is_clean() {
        for (from, to) in [(44100, 48000), (48000, 44100), (96000, 48000)] {
            let out = resample(sine(1000.0, from, 1.0), from, to);
            let ideal = sine(1000.0, to, 1.0);
            assert_eq!(out.len(), ideal.len());
            let worst = out[200..out.len() - 200]
                .iter()
                .zip(&ideal[200..])
                .fold(0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(worst < 1e-3, "{from}->{to}: {worst}");
        }
    }

    #[test]
    fn reads_every_wav_depth() {
        for (bits, fmt) in [
            (16, hound::SampleFormat::Int),
            (24, hound::SampleFormat::Int),
            (32, hound::SampleFormat::Int),
            (32, hound::SampleFormat::Float),
        ] {
            let path = temp(&format!("{bits}{fmt:?}.wav"));
            let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: bits, sample_format: fmt };
            let mut w = hound::WavWriter::create(&path, spec).unwrap();
            for v in [0.5f32, -0.25, 0.0, 0.75] {
                match fmt {
                    hound::SampleFormat::Float => w.write_sample(v).unwrap(),
                    _ => w.write_sample((v as f64 * (1i64 << (bits - 1)) as f64) as i32).unwrap(),
                }
            }
            w.finalize().unwrap();
            let a = load_audio(&path, 48000).unwrap();
            std::fs::remove_file(&path).unwrap();
            assert_eq!(a.channels, [vec![0.5, 0.0], vec![-0.25, 0.75]], "{bits} {fmt:?}");
        }
    }

    #[test]
    fn peaks_match_samples() {
        let mut s = vec![0.0; 100_000];
        s[50_000] = 0.9;
        s[70_000] = -0.8;
        let a = AudioSource::new(vec![s], 48000);
        assert_eq!(a.range(0, 100_000), Some([-0.8, 0.9]));
        assert_eq!(a.range(49_990, 50_010), Some([0.0, 0.9]));
        assert_eq!(a.range(0, 40_000), Some([0.0, 0.0]));
        assert_eq!(a.range(100_000, 100_100), None);
    }

    /// Encodes an MP4 whose top half is red, bottom half blue, and whose green
    /// level rises with time, with a 1 kHz tone that starts at 1 second.
    pub fn make_mp4(path: &Path, rotation: u32) {
        const W: u32 = 640;
        const H: u32 = 360;
        start_media_foundation().unwrap();
        unsafe {
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None).unwrap();
            let video = |sub: &GUID| {
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
                t.SetUINT64(&MF_MT_FRAME_SIZE, (W as u64) << 32 | H as u64).unwrap();
                t.SetUINT64(&MF_MT_FRAME_RATE, 25 << 32 | 1).unwrap();
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1).unwrap();
                t.SetUINT32(&MF_MT_INTERLACE_MODE, 2).unwrap();
                t
            };
            let vout = video(&MFVideoFormat_H264);
            vout.SetUINT32(&MF_MT_AVG_BITRATE, 2_000_000).unwrap();
            vout.SetUINT32(&MF_MT_VIDEO_ROTATION, rotation).unwrap();
            let v = writer.AddStream(&vout).unwrap();
            let vin = video(&MFVideoFormat_RGB32);
            vin.SetUINT32(&MF_MT_DEFAULT_STRIDE, W * 4).unwrap();
            writer.SetInputMediaType(v, &vin, None).unwrap();
            let audio = |sub: &GUID| {
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 44100).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).unwrap();
                t
            };
            let aout = audio(&MFAudioFormat_AAC);
            aout.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 20000).unwrap();
            let a = writer.AddStream(&aout).unwrap();
            let ain = audio(&MFAudioFormat_PCM);
            ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4).unwrap();
            ain.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 44100 * 4).unwrap();
            writer.SetInputMediaType(a, &ain, None).unwrap();
            writer.BeginWriting().unwrap();
            let put = |stream, time: i64, dur: i64, bytes: &[u8]| {
                let b = MFCreateMemoryBuffer(bytes.len() as u32).unwrap();
                let mut p = std::ptr::null_mut();
                b.Lock(&mut p, None, None).unwrap();
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
                b.Unlock().unwrap();
                b.SetCurrentLength(bytes.len() as u32).unwrap();
                let s = MFCreateSample().unwrap();
                s.AddBuffer(&b).unwrap();
                s.SetSampleTime(time).unwrap();
                s.SetSampleDuration(dur).unwrap();
                writer.WriteSample(stream, &s).unwrap();
            };
            for f in 0..100i64 {
                let g = (f * 2) as u8;
                let px: Vec<u8> =
                    (0..H).flat_map(|y| if y < H / 2 { [0, g, 255, 0] } else { [255, g, 0, 0] }.repeat(W as usize)).collect();
                put(v, f * 400_000, 400_000, &px);
                let pcm: Vec<u8> = (0..1764)
                    .flat_map(|i| {
                        let n = f * 1764 + i;
                        let on = n >= 44100;
                        let s = (n as f64 * 1000.0 * std::f64::consts::TAU / 44100.0).sin() * 16000.0;
                        let b = (if on { s as i16 } else { 0 }).to_le_bytes();
                        [b[0], b[1], b[0], b[1]]
                    })
                    .collect();
                put(a, f * 400_000, 400_000, &pcm);
            }
            writer.Finalize().unwrap();
        }
    }

    /// Prints how fast files load:
    /// `cargo test --release decode_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn decode_speed() {
        const SECS: usize = 300;
        start_media_foundation().unwrap();
        let one = sine(440.0, 44100, 1.0);
        let pcm: Vec<i16> = one.iter().flat_map(|v| [(v * 32767.0) as i16; 2]).collect();
        let wav = temp("speed.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for _ in 0..SECS {
            pcm.iter().for_each(|s| w.write_sample(*s).unwrap());
        }
        w.finalize().unwrap();
        let m4a = temp("speed.m4a");
        unsafe {
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(m4a.as_path()), None, None).unwrap();
            let audio = |sub: &GUID, bytes: u32| {
                let t = MFCreateMediaType().unwrap();
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).unwrap();
                t.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, 44100).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).unwrap();
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes).unwrap();
                t
            };
            let stream = writer.AddStream(&audio(&MFAudioFormat_AAC, 24000)).unwrap();
            let input = audio(&MFAudioFormat_PCM, 176400);
            input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4).unwrap();
            writer.SetInputMediaType(stream, &input, None).unwrap();
            writer.BeginWriting().unwrap();
            for s in 0..SECS as i64 {
                let bytes = pcm.len() as u32 * 2;
                let buffer = MFCreateMemoryBuffer(bytes).unwrap();
                let mut p = std::ptr::null_mut();
                buffer.Lock(&mut p, None, None).unwrap();
                std::ptr::copy_nonoverlapping(pcm.as_ptr() as *const u8, p, bytes as usize);
                buffer.Unlock().unwrap();
                buffer.SetCurrentLength(bytes).unwrap();
                let sample = MFCreateSample().unwrap();
                sample.AddBuffer(&buffer).unwrap();
                sample.SetSampleTime(s * 10_000_000).unwrap();
                sample.SetSampleDuration(10_000_000).unwrap();
                writer.WriteSample(stream, &sample).unwrap();
            }
            writer.Finalize().unwrap();
        }
        for path in [&wav, &m4a] {
            for rate in [44100, 48000] {
                let t = std::time::Instant::now();
                let a = load_audio(path, rate).unwrap();
                let took = t.elapsed();
                assert!((a.duration() - SECS as f64).abs() < 0.2);
                println!("{} to {rate} Hz: {took:?}, {:.0}x real time", path.extension().unwrap().to_string_lossy(), SECS as f64 / took.as_secs_f64());
            }
            std::fs::remove_file(path).unwrap();
        }
    }

    /// Writes a sample video for trying the app by hand:
    /// `TAPEROOM_VIDEO=x.mp4 cargo test sample_video -- --ignored`
    #[test]
    #[ignore]
    fn sample_video() {
        make_mp4(Path::new(&std::env::var_os("TAPEROOM_VIDEO").unwrap()), 0);
    }

    pub fn pixel(f: &Frame, x: f64, y: f64) -> [u8; 3] {
        let i = ((y * f.height as f64) as usize * f.width + (x * f.width as f64) as usize) * 4;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
    }

    #[test]
    fn video_frames_seek_and_audio_in_sync() {
        let path = temp("test.mp4");
        make_mp4(&path, 0);
        let info = probe_video(&path).unwrap();
        assert!(info.has_audio && (info.duration - 4.0).abs() < 0.1, "{}", info.duration);
        let mut r = VideoReader::open(&path).unwrap();
        for t in [0.0, 1.02, 1.06, 3.5, 0.5, 3.9, 9.0] {
            let f = r.frame_at(t).unwrap().unwrap();
            assert!((f.time - (t.min(3.96) * 25.0).floor() / 25.0).abs() < 0.002, "asked {t}, got {}", f.time);
            let (top, bottom) = (pixel(&f, 0.5, 0.2), pixel(&f, 0.5, 0.8));
            assert!(top[0] > 180 && top[2] < 80, "top {top:?} at {t}");
            assert!(bottom[2] > 180 && bottom[0] < 80, "bottom {bottom:?} at {t}");
        }
        assert!(r.frame_at(9.0).unwrap().is_none(), "same frame is not sent twice");
        let a = load_audio(&path, 48000).unwrap();
        let onset = a.channels[0].iter().position(|s| s.abs() > 0.1).unwrap() as f64 / 48000.0;
        assert!((onset - 1.0).abs() < 0.03, "tone starts at {onset}");
        drop(r);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn phone_video_is_upright() {
        let path = temp("rotated.mp4");
        make_mp4(&path, 90);
        let f = VideoReader::open(&path).unwrap().frame_at(0.0).unwrap().unwrap();
        std::fs::remove_file(&path).unwrap();
        println!("{}x{} left {:?} right {:?}", f.width, f.height, pixel(&f, 0.2, 0.5), pixel(&f, 0.8, 0.5));
        assert!(f.height > f.width);
        // The red and blue halves must now be side by side.
        assert_ne!(pixel(&f, 0.2, 0.5)[0] > 128, pixel(&f, 0.8, 0.5)[0] > 128);
    }
}
