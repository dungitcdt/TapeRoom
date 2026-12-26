//! Direct access to ASIO drivers (ASIO4ALL and the ones interface makers ship).
//! ASIO drivers are COM objects listed in the registry, so no SDK is needed.
//! See the ASIO 2.3 documentation for the calling rules followed here.

use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail, ensure};
use std::ffi::{CStr, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::*};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSIDFromString, CoGetClassObject, IClassFactory};
use windows::Win32::System::Registry::*;
use windows::core::{GUID, HRESULT, HSTRING, PCWSTR, PWSTR};

type AsioError = i32;

/// `IASIO`. Every method uses the ordinary x64 calling convention.
#[repr(C)]
struct Vtbl {
    query_interface: unsafe extern "system" fn(*mut Raw, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut Raw) -> u32,
    release: unsafe extern "system" fn(*mut Raw) -> u32,
    init: unsafe extern "system" fn(*mut Raw, *mut c_void) -> i32,
    get_driver_name: unsafe extern "system" fn(*mut Raw, *mut c_char),
    get_driver_version: unsafe extern "system" fn(*mut Raw) -> i32,
    get_error_message: unsafe extern "system" fn(*mut Raw, *mut c_char),
    start: unsafe extern "system" fn(*mut Raw) -> AsioError,
    stop: unsafe extern "system" fn(*mut Raw) -> AsioError,
    get_channels: unsafe extern "system" fn(*mut Raw, *mut i32, *mut i32) -> AsioError,
    get_latencies: unsafe extern "system" fn(*mut Raw, *mut i32, *mut i32) -> AsioError,
    get_buffer_size: unsafe extern "system" fn(*mut Raw, *mut i32, *mut i32, *mut i32, *mut i32) -> AsioError,
    can_sample_rate: unsafe extern "system" fn(*mut Raw, f64) -> AsioError,
    get_sample_rate: unsafe extern "system" fn(*mut Raw, *mut f64) -> AsioError,
    set_sample_rate: unsafe extern "system" fn(*mut Raw, f64) -> AsioError,
    get_clock_sources: unsafe extern "system" fn(*mut Raw, *mut c_void, *mut i32) -> AsioError,
    set_clock_source: unsafe extern "system" fn(*mut Raw, i32) -> AsioError,
    get_sample_position: unsafe extern "system" fn(*mut Raw, *mut c_void, *mut c_void) -> AsioError,
    get_channel_info: unsafe extern "system" fn(*mut Raw, *mut ChannelInfo) -> AsioError,
    create_buffers: unsafe extern "system" fn(*mut Raw, *mut BufferInfo, i32, i32, *const Callbacks) -> AsioError,
    dispose_buffers: unsafe extern "system" fn(*mut Raw) -> AsioError,
    control_panel: unsafe extern "system" fn(*mut Raw) -> AsioError,
    future: unsafe extern "system" fn(*mut Raw, i32, *mut c_void) -> AsioError,
    output_ready: unsafe extern "system" fn(*mut Raw) -> AsioError,
}

#[repr(C)]
struct Raw {
    vtbl: *const Vtbl,
}

#[repr(C)]
struct ChannelInfo {
    channel: i32,
    is_input: i32,
    is_active: i32,
    group: i32,
    sample_type: i32,
    name: [c_char; 32],
}

#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct BufferInfo {
    is_input: i32,
    channel: i32,
    buffers: [*mut c_void; 2],
}

#[repr(C)]
struct Callbacks {
    buffer_switch: extern "system" fn(i32, i32),
    sample_rate_changed: extern "system" fn(f64),
    message: extern "system" fn(i32, i32, *mut c_void, *mut f64) -> i32,
    buffer_switch_time_info: extern "system" fn(*mut c_void, i32, i32) -> *mut c_void,
}

pub struct DriverEntry {
    pub name: String,
    clsid: GUID,
}

/// Lists the installed 64-bit drivers.
pub fn drivers() -> Vec<DriverEntry> {
    let mut found = vec![];
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, windows::core::w!("SOFTWARE\\ASIO"), None, KEY_READ, &mut root).is_err() {
            return found;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            let key = PCWSTR(name.as_ptr());
            let read = |value: PCWSTR| {
                let mut buf = [0u16; 256];
                let mut size = 512u32;
                RegGetValueW(root, key, value, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
                    .is_ok()
                    .then(|| PCWSTR(buf.as_ptr()).to_string().unwrap_or_default())
            };
            let Some(clsid) = read(windows::core::w!("CLSID")) else { continue };
            if let Ok(clsid) = CLSIDFromString(&HSTRING::from(clsid)) {
                let label = read(windows::core::w!("Description")).filter(|s| !s.is_empty());
                found.push(DriverEntry { name: label.unwrap_or_else(|| key.to_string().unwrap_or_default()), clsid });
            }
        }
        let _ = RegCloseKey(root);
    }
    found
}

pub struct AsioInfo {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// min, max, preferred, step (-1: powers of two)
    pub buffer: [i32; 4],
    pub rates: Vec<u32>,
    pub rate: f64,
}

/// Called with input channels, the frame count, and the two output buffers.
pub type AudioFn = Box<dyn FnMut(&[Vec<f32>], usize, &mut [f32], &mut [f32]) + Send>;

struct Running {
    driver: *mut Raw,
    frames: usize,
    inputs: Vec<([*mut c_void; 2], i32)>,
    outputs: [([*mut c_void; 2], i32); 2],
    in_buf: Vec<Vec<f32>>,
    out_buf: [Vec<f32>; 2],
    output_ready: bool,
    audio: AudioFn,
}

/// ASIO callbacks carry no user data, and a process can only run one driver.
static RUNNING: AtomicPtr<Running> = AtomicPtr::new(std::ptr::null_mut());
static IN_CALLBACK: AtomicBool = AtomicBool::new(false);
/// Set when the driver asks to be reopened, for example after its panel changed.
pub static RESET_REQUESTED: AtomicBool = AtomicBool::new(false);

pub struct AsioDriver {
    raw: *mut Raw,
    running: bool,
    // The driver keeps pointers to these until the buffers are disposed.
    callbacks: Box<Callbacks>,
}

macro_rules! call {
    ($self:expr, $method:ident $(, $arg:expr)*) => {
        ((*(*$self.raw).vtbl).$method)($self.raw $(, $arg)*)
    };
}

impl AsioDriver {
    /// Must be called on, and stay on, a single-threaded-apartment COM thread.
    pub fn open(name: &str, window: *mut c_void) -> Result<AsioDriver> {
        let entry = drivers().into_iter().find(|d| d.name == name).with_context(|| trf("{} is not installed", &[&name]))?;
        unsafe {
            // By convention the interface id of an ASIO driver is its class id.
            let factory: IClassFactory = CoGetClassObject(&entry.clsid, CLSCTX_INPROC_SERVER, None)
                .with_context(|| trf("{} could not be loaded", &[&name]))?;
            let mut raw = std::ptr::null_mut();
            let create = windows::core::Interface::vtable(&factory).CreateInstance;
            create(windows::core::Interface::as_raw(&factory), std::ptr::null_mut(), &entry.clsid, &mut raw)
                .ok()
                .with_context(|| trf("{} could not be started", &[&name]))?;
            let driver = AsioDriver {
                raw: raw.cast(),
                running: false,
                callbacks: Box::new(Callbacks { buffer_switch, sample_rate_changed, message, buffer_switch_time_info }),
            };
            if call!(driver, init, window) == 0 {
                bail!("{name}: {}", driver.error_text(tr("the driver could not start. Is the device in use?")));
            }
            Ok(driver)
        }
    }

    fn error_text(&self, fallback: &str) -> String {
        let mut text = [0 as c_char; 256];
        unsafe {
            call!(self, get_error_message, text.as_mut_ptr());
            text[255] = 0;
            let text = CStr::from_ptr(text.as_ptr()).to_string_lossy();
            if text.trim().is_empty() { fallback.into() } else { text.trim().into() }
        }
    }

    fn check(&self, code: AsioError, what: &str) -> Result<()> {
        ensure!(code == 0, "{what} ({code}): {}", self.error_text(tr("the driver gave no reason")));
        Ok(())
    }

    fn channel(&self, channel: i32, is_input: bool) -> Result<(String, i32)> {
        let mut info = ChannelInfo {
            channel,
            is_input: is_input as i32,
            is_active: 0,
            group: 0,
            sample_type: 0,
            name: [0; 32],
        };
        self.check(unsafe { call!(self, get_channel_info, &mut info) }, tr("Cannot read channel information"))?;
        info.name[31] = 0;
        let name = unsafe { CStr::from_ptr(info.name.as_ptr()) }.to_string_lossy().into_owned();
        Ok((name, info.sample_type))
    }

    pub fn info(&self) -> Result<AsioInfo> {
        unsafe {
            let (mut i, mut o) = (0, 0);
            self.check(call!(self, get_channels, &mut i, &mut o), tr("Cannot read the channel count"))?;
            let mut b = [0; 4];
            let [min, max, preferred, step] = &mut b;
            self.check(call!(self, get_buffer_size, min, max, preferred, step), tr("Cannot read the buffer size"))?;
            let mut rate = 0.0;
            call!(self, get_sample_rate, &mut rate);
            let rates = [44100, 48000, 88200, 96000, 176400, 192000]
                .into_iter()
                .filter(|r| call!(self, can_sample_rate, *r as f64) == 0)
                .collect();
            let names = |n, input| (0..n).map(|c| Ok(self.channel(c, input)?.0)).collect::<Result<Vec<_>>>();
            Ok(AsioInfo { inputs: names(i, true)?, outputs: names(o, false)?, buffer: b, rates, rate })
        }
    }

    pub fn set_rate(&self, rate: u32) -> Result<()> {
        let code = unsafe { call!(self, set_sample_rate, rate as f64) };
        self.check(code, &trf("{} Hz is not available", &[&rate]))
    }

    /// Starts streaming all inputs and the output pair beginning at `out_first`.
    /// Returns the input and output latency in samples.
    pub fn start(&mut self, frames: i32, out_first: usize, audio: AudioFn) -> Result<(usize, usize)> {
        let info = self.info()?;
        ensure!(!info.outputs.is_empty(), "{}", tr("The device has no outputs"));
        let last = info.outputs.len() - 1;
        let outs = [out_first.min(last), (out_first + 1).min(last)];
        let mut buffers: Vec<BufferInfo> = (0..info.inputs.len())
            .map(|c| (1, c))
            // A mono output is opened once and shared by both sides.
            .chain((0..1 + (outs[0] != outs[1]) as usize).map(|i| (0, outs[i])))
            .map(|(is_input, c)| BufferInfo { is_input, channel: c as i32, buffers: [std::ptr::null_mut(); 2] })
            .collect();
        unsafe {
            let code =
                call!(self, create_buffers, buffers.as_mut_ptr(), buffers.len() as i32, frames, &*self.callbacks);
            self.check(code, tr("The driver refused this buffer size"))?;
            let started = (|| {
                let n = info.inputs.len();
                let mut ports = vec![];
                for b in &buffers {
                    let ty = self.channel(b.channel, b.is_input != 0)?.1;
                    ensure!(sample_size(ty).is_some(), "{}", trf("The driver uses an unsupported sample format ({})", &[&ty]));
                    ports.push((b.buffers, ty));
                }
                let running = Box::new(Running {
                    driver: self.raw,
                    frames: frames as usize,
                    inputs: ports[..n].to_vec(),
                    outputs: [ports[n], *ports.last().unwrap()],
                    in_buf: vec![vec![0.0; frames as usize]; n],
                    out_buf: [vec![0.0; frames as usize], vec![0.0; frames as usize]],
                    output_ready: call!(self, output_ready) == 0,
                    audio,
                });
                RESET_REQUESTED.store(false, Relaxed);
                RUNNING.store(Box::into_raw(running), Release);
                self.check(call!(self, start), tr("The device did not start"))?;
                let (mut i, mut o) = (0, 0);
                call!(self, get_latencies, &mut i, &mut o);
                Ok((i.max(0) as usize, o.max(0) as usize))
            })();
            self.running = true;
            if started.is_err() {
                self.stop();
            }
            started
        }
    }

    pub fn stop(&mut self) {
        if !std::mem::take(&mut self.running) {
            return;
        }
        unsafe {
            call!(self, stop);
            let old = RUNNING.swap(std::ptr::null_mut(), AcqRel);
            // Some drivers let one last callback finish after stop returns.
            while IN_CALLBACK.load(Acquire) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            call!(self, dispose_buffers);
            if !old.is_null() {
                drop(Box::from_raw(old));
            }
        }
    }

    pub fn control_panel(&self) {
        unsafe { call!(self, control_panel) };
    }
}

impl Drop for AsioDriver {
    fn drop(&mut self) {
        self.stop();
        unsafe { call!(self, release) };
    }
}

extern "system" fn buffer_switch(index: i32, _direct: i32) {
    if IN_CALLBACK.swap(true, AcqRel) {
        return;
    }
    let running = RUNNING.load(Acquire);
    if let Some(r) = unsafe { running.as_mut() } {
        let n = r.frames;
        for (buf, (ptrs, ty)) in r.in_buf.iter_mut().zip(&r.inputs) {
            unsafe { read_samples(ptrs[index as usize & 1], *ty, buf) };
        }
        let [l, rr] = &mut r.out_buf;
        (r.audio)(&r.in_buf, n, l, rr);
        let mono = r.outputs[0].0[0] == r.outputs[1].0[0];
        if mono {
            l.iter_mut().zip(&*rr).for_each(|(l, r)| *l = (*l + r) * 0.5);
        }
        for (buf, (ptrs, ty)) in r.out_buf.iter().zip(&r.outputs).take(if mono { 1 } else { 2 }) {
            unsafe { write_samples(ptrs[index as usize & 1], *ty, buf) };
        }
        if r.output_ready {
            unsafe { ((*(*r.driver).vtbl).output_ready)(r.driver) };
        }
    }
    IN_CALLBACK.store(false, Release);
}

extern "system" fn buffer_switch_time_info(time: *mut c_void, index: i32, direct: i32) -> *mut c_void {
    buffer_switch(index, direct);
    time
}

extern "system" fn sample_rate_changed(_: f64) {
    RESET_REQUESTED.store(true, Relaxed);
}

extern "system" fn message(selector: i32, value: i32, _: *mut c_void, _: *mut f64) -> i32 {
    match selector {
        // Which of these messages are understood?
        1 => matches!(value, 1..=6) as i32,
        // ASIO version
        2 => 2,
        // Reset request, buffer size change, latency change
        3 | 4 | 6 => {
            RESET_REQUESTED.store(true, Relaxed);
            1
        }
        // Resync: the driver dropped samples and has already recovered.
        5 => 1,
        _ => 0,
    }
}

fn sample_size(ty: i32) -> Option<usize> {
    match ty {
        16 => Some(2),
        17 => Some(3),
        18 | 19 | 24..=27 => Some(4),
        20 => Some(8),
        _ => None,
    }
}

/// Right-aligned formats keep 16, 18, 20 or 24 bits in a 32-bit word.
fn int32_scale(ty: i32) -> f32 {
    match ty {
        24 => 32768.0,
        25 => 131072.0,
        26 => 524288.0,
        27 => 8388608.0,
        _ => 2147483648.0,
    }
}

unsafe fn read_samples(ptr: *const c_void, ty: i32, out: &mut [f32]) {
    unsafe {
        for (i, o) in out.iter_mut().enumerate() {
            *o = match ty {
                16 => *ptr.cast::<i16>().add(i) as f32 / 32768.0,
                17 => {
                    let b = *ptr.cast::<[u8; 3]>().add(i);
                    (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8388608.0
                }
                19 => *ptr.cast::<f32>().add(i),
                20 => *ptr.cast::<f64>().add(i) as f32,
                _ => *ptr.cast::<i32>().add(i) as f32 / int32_scale(ty),
            };
        }
    }
}

unsafe fn write_samples(ptr: *mut c_void, ty: i32, data: &[f32]) {
    unsafe {
        for (i, s) in data.iter().enumerate() {
            let s = s.clamp(-1.0, 1.0);
            match ty {
                16 => *ptr.cast::<i16>().add(i) = (s * 32767.0) as i16,
                17 => {
                    let b = ((s * 8388607.0) as i32).to_le_bytes();
                    *ptr.cast::<[u8; 3]>().add(i) = [b[0], b[1], b[2]];
                }
                19 => *ptr.cast::<f32>().add(i) = s,
                20 => *ptr.cast::<f64>().add(i) = s as f64,
                // `as` saturates, so full scale cannot wrap around.
                _ => *ptr.cast::<i32>().add(i) = (s as f64 * (int32_scale(ty) as f64 - 1.0)) as i32,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_formats_round_trip() {
        for ty in [16, 17, 18, 19, 20, 24, 25, 26, 27] {
            let data = [0.0, 0.5, -0.5, 1.0, -1.0, 1.5];
            let mut raw = [0u64; 6];
            let mut back = [0f32; 6];
            unsafe {
                write_samples(raw.as_mut_ptr().cast(), ty, &data);
                read_samples(raw.as_ptr().cast(), ty, &mut back);
            }
            for (a, b) in data.iter().zip(back) {
                assert!((a.clamp(-1.0, 1.0) - b).abs() < 1e-4, "type {ty}: {a} became {b}");
            }
        }
    }

    #[test]
    fn structs_match_the_driver_abi() {
        assert_eq!(size_of::<BufferInfo>(), 24);
        assert_eq!(size_of::<ChannelInfo>(), 52);
        assert_eq!(size_of::<Vtbl>(), 24 * 8);
    }
}
