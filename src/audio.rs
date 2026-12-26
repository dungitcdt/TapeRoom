//! Opens an audio device and runs the engine on it, through ASIO or WASAPI.

use crate::asio::{self, AsioDriver};
use crate::engine::{EngineHandle, Processor, Shared};
use crate::i18n::{tr, trf};
use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Backend {
    Asio,
    Wasapi,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub backend: Backend,
    pub asio_driver: String,
    /// WASAPI device names; empty means the Windows default.
    pub input: String,
    pub output: String,
    /// 0 lets the device decide.
    pub rate: u32,
    pub buffer: u32,
    /// First channel of the ASIO output pair.
    pub out_first: usize,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig {
            backend: Backend::Wasapi,
            asio_driver: String::new(),
            input: String::new(),
            output: String::new(),
            rate: 0,
            buffer: 0,
            out_first: 0,
        }
    }
}

enum Stream {
    Asio(AsioDriver),
    Wasapi { _out: cpal::Stream, _input: Option<cpal::Stream> },
}

pub struct AudioIo {
    stream: Stream,
    pub engine: EngineHandle,
    pub rate: u32,
    pub buffer: u32,
    pub input_names: Vec<String>,
    pub output_names: Vec<String>,
    pub rates: Vec<u32>,
    /// Something the user should know although audio is running.
    pub warning: Option<String>,
    latency: Arc<[AtomicUsize; 2]>,
    lost: Arc<AtomicBool>,
}

pub fn wasapi_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let names = |devices: Vec<cpal::Device>| devices.iter().map(device_name).collect();
    (
        names(host.input_devices().map(Iterator::collect).unwrap_or_default()),
        names(host.output_devices().map(Iterator::collect).unwrap_or_default()),
    )
}

fn explain(e: &cpal::Error) -> String {
    match e.kind() {
        cpal::ErrorKind::DeviceBusy => tr("Another program is using this device, for example through ASIO. Close it or choose another device.").into(),
        _ => e.to_string(),
    }
}

fn device_name(d: &cpal::Device) -> String {
    d.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown device".into())
}

impl AudioIo {
    /// `window` is handed to ASIO drivers as the parent of their dialogs.
    pub fn open(cfg: &AudioConfig, window: *mut c_void, shared: Arc<Shared>) -> Result<AudioIo> {
        match cfg.backend {
            Backend::Asio => Self::open_asio(cfg, window, shared),
            Backend::Wasapi => Self::open_wasapi(cfg, shared),
        }
    }

    fn open_asio(cfg: &AudioConfig, window: *mut c_void, shared: Arc<Shared>) -> Result<AudioIo> {
        let mut driver = AsioDriver::open(&cfg.asio_driver, window)?;
        // Left alone, ASIO4ALL often picks 44100 Hz and converts from the 48000 Hz of the
        // device, which can crackle.
        if cfg.rate == 0 && cfg.asio_driver.to_lowercase().contains("asio4all") {
            let _ = driver.set_rate(48000);
        }
        let mut warning = None;
        if cfg.rate != 0
            && let Err(e) = driver.set_rate(cfg.rate)
        {
            warning = Some(format!("{e:#}"));
        }
        let info = driver.info()?;
        let [min, max, preferred, _] = info.buffer;
        let frames = if cfg.buffer == 0 { preferred } else { (cfg.buffer as i32).clamp(min, max) };
        let (mut processor, engine) = Processor::new(info.rate, shared);
        let audio = Box::new(move |ins: &[Vec<f32>], n: usize, l: &mut [f32], r: &mut [f32]| processor.process(ins, n, l, r));
        let (li, lo) = driver.start(frames, cfg.out_first, audio)?;
        Ok(AudioIo {
            stream: Stream::Asio(driver),
            engine,
            rate: info.rate.round() as u32,
            buffer: frames as u32,
            input_names: info.inputs,
            output_names: info.outputs,
            rates: info.rates,
            warning,
            latency: Arc::new([AtomicUsize::new(li), AtomicUsize::new(lo)]),
            lost: Arc::default(),
        })
    }

    fn open_wasapi(cfg: &AudioConfig, shared: Arc<Shared>) -> Result<AudioIo> {
        let host = cpal::default_host();
        let output = if cfg.output.is_empty() {
            host.default_output_device()
        } else {
            host.output_devices()?.find(|d| device_name(d) == cfg.output)
        }
        .context(tr("The output device was not found"))?;
        let input = if cfg.input.is_empty() {
            host.default_input_device()
        } else {
            host.input_devices()?.find(|d| device_name(d) == cfg.input)
        };
        // Windows converts the rate of outputs but not of inputs, so the input
        // sets the pace.
        let in_cfg = input.as_ref().and_then(|d| d.default_input_config().ok());
        let rate = match &in_cfg {
            Some(c) => c.sample_rate(),
            None => output.default_output_config()?.sample_rate(),
        };
        let buffer_size = if cfg.buffer == 0 { cpal::BufferSize::Default } else { cpal::BufferSize::Fixed(cfg.buffer) };
        let lost = Arc::new(AtomicBool::new(false));
        let latency = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
        let on_error = || {
            let lost = lost.clone();
            move |e: cpal::Error| {
                eprintln!("audio stream: {e}");
                if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
                    lost.store(true, Relaxed);
                }
            }
        };

        let mut warning = None;
        let mut in_channels = 0;
        let mut feed = None;
        let mut in_stream = None;
        if let (Some(device), Some(c)) = (&input, &in_cfg) {
            in_channels = c.channels() as usize;
            let (mut tx, rx) = rtrb::RingBuffer::<f32>::new(rate as usize * in_channels);
            let lat = latency.clone();
            let built = device.build_input_stream(
                cpal::StreamConfig { buffer_size, ..c.config() },
                move |data: &[f32], info: &cpal::InputCallbackInfo| {
                    let t = info.timestamp();
                    let delay = t.callback.saturating_duration_since(t.capture).as_secs_f64();
                    lat[0].store((delay * rate as f64) as usize, Relaxed);
                    let _ = tx.push_entire_slice(data);
                },
                on_error(),
                None,
            );
            match built.and_then(|s| s.play().map(|_| s)) {
                Ok(s) => {
                    in_stream = Some(s);
                    feed = Some(rx);
                }
                Err(e) => {
                    in_channels = 0;
                    warning = Some(trf("The input could not be opened, playback only: {}", &[&explain(&e)]));
                }
            }
        } else {
            warning = Some(tr("No input device was found, playback only").into());
        }

        let (mut processor, engine) = Processor::new(rate as f64, shared);
        const MAX: usize = 8192;
        let mut ins = vec![vec![0f32; MAX]; in_channels];
        let (mut l, mut r) = (vec![0f32; MAX], vec![0f32; MAX]);
        let lat = latency.clone();
        let mut primed = false;
        let mut largest = 0;
        let out_stream = output.build_output_stream(
            cpal::StreamConfig { channels: 2, sample_rate: rate, buffer_size },
            move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                let t = info.timestamp();
                let ahead = t.playback.saturating_duration_since(t.callback).as_secs_f64();
                let mut waiting = 0;
                for out in data.chunks_mut(MAX * 2) {
                    let n = out.len() / 2;
                    if let Some(rx) = &mut feed {
                        // Input and output are separate clocks. A small reserve
                        // absorbs jitter, and is rebuilt if it runs dry or grows.
                        largest = largest.max(n);
                        let reserve = largest + rate as usize / 200;
                        let mut have = rx.slots() / in_channels;
                        if have > reserve * 3 || !primed && have > reserve {
                            let skip = (have - reserve) * in_channels;
                            if let Ok(c) = rx.read_chunk(skip) {
                                c.commit_all();
                            }
                            have = reserve;
                        }
                        primed = if primed { have >= n } else { have >= reserve };
                        if primed && let Ok(chunk) = rx.read_chunk(n * in_channels) {
                            let (a, b) = chunk.as_slices();
                            for (i, s) in a.iter().chain(b).enumerate() {
                                ins[i % in_channels][i / in_channels] = *s;
                            }
                            chunk.commit_all();
                            waiting = have;
                        } else {
                            ins.iter_mut().for_each(|c| c[..n].fill(0.0));
                        }
                    }
                    processor.process(&ins, n, &mut l[..n], &mut r[..n]);
                    for (f, (l, r)) in out.chunks_exact_mut(2).zip(l.iter().zip(&r)) {
                        f[0] = l.clamp(-1.0, 1.0);
                        f[1] = r.clamp(-1.0, 1.0);
                    }
                }
                lat[1].store((ahead * rate as f64) as usize + waiting, Relaxed);
            },
            on_error(),
            None,
        )
        .map_err(|e| anyhow::anyhow!(explain(&e)))?;
        out_stream.play()?;
        let buffer = out_stream.buffer_size().unwrap_or(cfg.buffer);
        Ok(AudioIo {
            stream: Stream::Wasapi { _out: out_stream, _input: in_stream },
            engine,
            rate,
            buffer,
            input_names: (0..in_channels).map(|c| format!("Input {}", c + 1)).collect(),
            output_names: vec!["Left".into(), "Right".into()],
            rates: vec![],
            warning,
            latency,
            lost,
        })
    }

    /// Input and output latency of the device, in samples.
    pub fn latency(&self) -> [usize; 2] {
        [self.latency[0].load(Relaxed), self.latency[1].load(Relaxed)]
    }

    /// True once the device disappeared or its driver asked for a restart.
    pub fn needs_reopen(&self) -> bool {
        self.lost.load(Relaxed)
            || matches!(self.stream, Stream::Asio(_)) && asio::RESET_REQUESTED.swap(false, Relaxed)
    }

    pub fn control_panel(&self) {
        if let Stream::Asio(d) = &self.stream {
            d.control_panel();
        }
    }
}
