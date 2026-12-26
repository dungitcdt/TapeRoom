//! Writing finished sound to files: WAV directly, FLAC and MP3 through the
//! encoders built into Windows.

use crate::i18n::{tr, trf};
use crate::media::{self, TICKS, start_media_foundation};
use anyhow::{Context, Result};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{GUID, HSTRING, Interface};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Depth {
    Int16,
    Int24,
    Float32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Wav(Depth),
    /// Lossless, 16 or 24 bits.
    Flac(Depth),
    /// Kilobits per second.
    Mp3(u32),
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav(_) => "wav",
            Format::Flac(_) => "flac",
            Format::Mp3(_) => "mp3",
        }
    }
}

/// The highest sample rate an MP3 can have.
const MP3_RATE: u32 = 48000;

/// Sends samples to one stream of a Media Foundation file.
pub struct Stream {
    pub writer: IMFSinkWriter,
    pub index: u32,
    pub rate: u32,
    pub bytes: usize,
    pending: Vec<u8>,
    done: u64,
}

impl Stream {
    pub fn new(writer: IMFSinkWriter, index: u32, rate: u32, bytes: usize) -> Self {
        Stream { writer, index, rate, bytes, pending: vec![], done: 0 }
    }

    pub fn push(&mut self, frame: [f32; 2]) -> Result<()> {
        for s in frame {
            let s = s.clamp(-1.0, 1.0) as f64;
            match self.bytes {
                2 => self.pending.extend(((s * 32767.0).round() as i16).to_le_bytes()),
                _ => self.pending.extend(&((s * 8388607.0).round() as i32).to_le_bytes()[..3]),
            }
        }
        if self.pending.len() >= self.bytes * 2 * 4096 { self.flush() } else { Ok(()) }
    }

    pub fn flush(&mut self) -> Result<()> {
        let frames = (self.pending.len() / self.bytes / 2) as u64;
        if frames == 0 {
            return Ok(());
        }
        let at = |n: u64| (n as f64 * TICKS / self.rate as f64) as i64;
        let (from, to) = (at(self.done), at(self.done + frames));
        let sample = new_sample(&self.pending, from, to - from)?;
        unsafe { self.writer.WriteSample(self.index, &sample)? };
        self.done += frames;
        self.pending.clear();
        Ok(())
    }
}

pub fn new_sample(bytes: &[u8], time: i64, length: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
        let mut p = std::ptr::null_mut();
        buffer.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(bytes.len() as u32)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        sample.SetSampleTime(time)?;
        sample.SetSampleDuration(length)?;
        Ok(sample)
    }
}

/// Uncompressed stereo as input for an encoder.
pub fn pcm(rate: u32, bytes: u32) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bytes * 8)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, bytes * 2)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * bytes * 2)?;
        t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        Ok(t)
    }
}

/// The variant of a format that suits best: matching rate, stereo, and the
/// wanted number of bits per sample or bytes per second.
pub fn encoder_type(format: &GUID, rate: u32, key: &GUID, wanted: u32) -> Result<IMFMediaType> {
    unsafe {
        let list = MFTranscodeGetAudioOutputAvailableTypes(format, (MFT_ENUM_FLAG_ALL.0 as u32) & !(MFT_ENUM_FLAG_FIELDOFUSE.0 as u32), None)
            .context(tr("Windows has no encoder for this format"))?;
        let mut best: Option<(u32, IMFMediaType)> = None;
        for i in 0..list.GetElementCount()? {
            let t: IMFMediaType = list.GetElement(i)?.cast()?;
            let fits = t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) == Ok(rate) && t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) == Ok(2);
            let off = t.GetUINT32(key).unwrap_or(0).abs_diff(wanted);
            if fits && best.as_ref().is_none_or(|b| off < b.0) {
                best = Some((off, t));
            }
        }
        Ok(best.context(tr("Windows has no encoder for this format"))?.1)
    }
}

enum Writer {
    Wav(hound::WavWriter<BufWriter<File>>, Depth),
    Windows(Stream),
}

impl Writer {
    fn new(path: &Path, format: Format, rate: u32) -> Result<Writer> {
        let failed = || trf("Cannot write {}", &[&path.display()]);
        let (kind, key, wanted, bytes) = match format {
            Format::Wav(depth) => {
                let (bits, sample_format) = match depth {
                    Depth::Int16 => (16, hound::SampleFormat::Int),
                    Depth::Int24 => (24, hound::SampleFormat::Int),
                    Depth::Float32 => (32, hound::SampleFormat::Float),
                };
                let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: bits, sample_format };
                return Ok(Writer::Wav(hound::WavWriter::create(path, spec).with_context(failed)?, depth));
            }
            Format::Flac(Depth::Int16) => (MFAudioFormat_FLAC, MF_MT_AUDIO_BITS_PER_SAMPLE, 16, 2),
            Format::Flac(_) => (MFAudioFormat_FLAC, MF_MT_AUDIO_BITS_PER_SAMPLE, 24, 3),
            Format::Mp3(kbps) => (MFAudioFormat_MP3, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 125, 2),
        };
        start_media_foundation()?;
        unsafe {
            // Without this it writes no faster than the music plays.
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.context("no attributes")?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &attrs).with_context(failed)?;
            let index = writer.AddStream(&encoder_type(&kind, rate, &key, wanted)?)?;
            writer.SetInputMediaType(index, &pcm(rate, bytes)?, None)?;
            writer.BeginWriting()?;
            Ok(Writer::Windows(Stream::new(writer, index, rate, bytes as usize)))
        }
    }

    fn push(&mut self, frame: [f32; 2]) -> Result<()> {
        match self {
            Writer::Windows(s) => return s.push(frame),
            Writer::Wav(file, depth) => {
                for s in frame {
                    let limited = s.clamp(-1.0, 1.0) as f64;
                    match depth {
                        Depth::Float32 => file.write_sample(s)?,
                        Depth::Int24 => file.write_sample((limited * 8388607.0).round() as i32)?,
                        Depth::Int16 => file.write_sample((limited * 32767.0).round() as i32)?,
                    }
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self {
            Writer::Wav(file, _) => file.finalize()?,
            Writer::Windows(mut s) => {
                s.flush()?;
                unsafe { s.writer.Finalize()? };
            }
        }
        Ok(())
    }
}

/// Converts a finished mix (32-bit float stereo WAV). `each` may change every
/// frame on its way and returns false to stop early.
pub fn convert(mix: &Path, to: &Path, format: Format, mut each: impl FnMut(&mut [f32; 2]) -> bool) -> Result<()> {
    let mut reader = hound::WavReader::open(mix)?;
    let rate = reader.spec().sample_rate;
    if matches!(format, Format::Mp3(_)) && rate > MP3_RATE {
        let sound = media::load_audio(mix, MP3_RATE)?;
        let mut writer = Writer::new(to, format, MP3_RATE)?;
        for (l, r) in sound.channels[0].iter().zip(&sound.channels[1]) {
            let mut frame = [*l, *r];
            if !each(&mut frame) {
                break;
            }
            writer.push(frame)?;
        }
        return writer.finish();
    }
    let mut writer = Writer::new(to, format, rate)?;
    let mut samples = reader.samples::<f32>();
    while let (Some(l), Some(r)) = (samples.next(), samples.next()) {
        let mut frame = [l?, r?];
        if !each(&mut frame) {
            break;
        }
        writer.push(frame)?;
    }
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_sounds_like_the_mix() {
        let dir = std::env::temp_dir().join(format!("taperoom-encode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for rate in [44100, 48000, 96000] {
            let mix = dir.join("mix.wav");
            let sine = |i: u32, f: f32| (i as f32 * f * std::f32::consts::TAU / rate as f32).sin() * 0.5;
            let mut w = Writer::new(&mix, Format::Wav(Depth::Float32), rate).unwrap();
            (0..rate * 2).for_each(|i| w.push([sine(i, 440.0), sine(i, 1000.0)]).unwrap());
            w.finish().unwrap();
            for format in [Format::Wav(Depth::Int16), Format::Wav(Depth::Int24), Format::Flac(Depth::Int16), Format::Flac(Depth::Int24), Format::Mp3(320), Format::Mp3(192)] {
                let path = dir.join(format!("out.{}", format.extension()));
                convert(&mix, &path, format, |_| true).unwrap_or_else(|e| panic!("{format:?} at {rate}: {e:#}"));
                let a = media::load_audio(&path, rate).unwrap();
                assert_eq!(a.channels.len(), 2);
                assert!((a.duration() - 2.0).abs() < 0.1, "{format:?} at {rate}: {}", a.duration());
                // Compared by level and pitch: MP3 moves the sound by a few milliseconds.
                for (ch, f) in a.channels.iter().zip([440.0, 1000.0]) {
                    let part = &ch[rate as usize / 2..rate as usize * 3 / 2];
                    let ups = part.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32;
                    let peak = part.iter().fold(0f32, |m, s| m.max(s.abs()));
                    assert!((ups - f).abs() <= 1.0 && (peak - 0.5).abs() < 0.02, "{format:?} at {rate}: {ups} {peak}");
                }
                if format == Format::Flac(Depth::Int24) {
                    for i in 1000..1100 {
                        assert!((a.channels[0][i] - sine(i as u32, 440.0)).abs() < 1e-5);
                    }
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
