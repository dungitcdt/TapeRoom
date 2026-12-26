//! Captures the sound of another program (a browser, a media player) through
//! Windows process loopback, and feeds it to the engine as an input. The sound
//! is taken before it reaches any device, so it works while an ASIO driver
//! holds the speakers, as long as the program itself has somewhere to play.

use crate::engine::Link;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::VT_BLOB;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, Ref, implement};

struct Process {
    parent: u32,
    exe: String,
}

fn processes() -> HashMap<u32, Process> {
    let mut all = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            let exe = String::from_utf16_lossy(&e.szExeFile[..len]);
            all.insert(e.th32ProcessID, Process { parent: e.th32ParentProcessID, exe });
            more = Process32NextW(snapshot, &mut e).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    all
}

/// Browsers play sound from a helper process; the capture must target the
/// topmost process of the same program to include all helpers.
fn root(all: &HashMap<u32, Process>, mut pid: u32) -> u32 {
    for _ in 0..32 {
        match all.get(&pid).and_then(|p| Some((p, all.get(&p.parent)?))) {
            Some((p, parent)) if p.parent != pid && parent.exe.eq_ignore_ascii_case(&p.exe) => pid = p.parent,
            _ => break,
        }
    }
    pid
}

/// Processes that have opened a Windows audio device.
fn audio_pids() -> Result<Vec<u32>> {
    let mut pids = vec![];
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..list.GetCount()? {
            let Ok(manager) = list.Item(i).and_then(|d| d.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) else {
                continue;
            };
            let sessions = manager.GetSessionEnumerator()?;
            for s in 0..sessions.GetCount()? {
                let session = sessions.GetSession(s)?.cast::<IAudioSessionControl2>()?;
                pids.extend(session.GetProcessId().ok().filter(|p| *p != 0));
            }
        }
    }
    Ok(pids)
}

fn window_pids() -> Vec<u32> {
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> windows::core::BOOL {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
                let mut pid = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                (*(out.0 as *mut Vec<u32>)).push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut _ as isize));
    }
    pids
}

#[derive(Clone, Debug)]
pub struct App {
    /// File name of the program, such as "chrome.exe".
    pub exe: String,
    /// True if it has an audio stream open right now.
    pub audible: bool,
}

impl App {
    pub fn label(exe: &str) -> String {
        let stem = Path::new(exe).file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut chars = stem.chars();
        chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or(stem)
    }
}

/// Programs worth offering: those with sound first, then those with a window.
pub fn apps() -> Vec<App> {
    let all = processes();
    let me = std::process::id();
    let mut found = BTreeMap::new();
    let audible = audio_pids().unwrap_or_default();
    for (pids, sound) in [(window_pids(), false), (audible, true)] {
        for pid in pids.into_iter().filter(|p| *p != me) {
            if let Some(p) = all.get(&pid) {
                *found.entry(p.exe.clone()).or_insert(false) |= sound;
            }
        }
    }
    let mut apps: Vec<App> = found.into_iter().map(|(exe, audible)| App { exe, audible }).collect();
    apps.sort_by_key(|a| (!a.audible, a.exe.to_lowercase()));
    apps
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LinkState {
    Waiting,
    Connected,
    Failed,
}

/// Follows a program by name: connects when it starts and reconnects if it is
/// restarted.
pub struct AppLink {
    pub exe: String,
    state: Arc<AtomicU8>,
    error: Arc<Mutex<String>>,
    quit: Arc<AtomicBool>,
}

impl AppLink {
    /// Returns the link and the end that the engine reads from.
    pub fn new(exe: &str, rate: u32) -> (AppLink, Box<Link>) {
        let (mut out, input) = rtrb::RingBuffer::new(rate as usize * 2);
        let link = AppLink {
            exe: exe.into(),
            state: Arc::default(),
            error: Arc::default(),
            quit: Arc::default(),
        };
        let (exe, state, error, quit) = (exe.to_string(), link.state.clone(), link.error.clone(), link.quit.clone());
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            while !quit.load(Relaxed) {
                let all = processes();
                if let Some(pid) = all.iter().find(|(_, p)| p.exe.eq_ignore_ascii_case(&exe)).map(|(pid, _)| root(&all, *pid))
                    && let Err(e) = capture(pid, rate, &mut out, &state, &quit)
                {
                    *error.lock().unwrap() = format!("{e:#}");
                    state.store(LinkState::Failed as u8, Relaxed);
                } else {
                    state.store(LinkState::Waiting as u8, Relaxed);
                }
                for _ in 0..10 {
                    if !quit.load(Relaxed) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        });
        (link, Box::new(Link::new(input, rate)))
    }

    pub fn state(&self) -> LinkState {
        match self.state.load(Relaxed) {
            0 => LinkState::Waiting,
            1 => LinkState::Connected,
            _ => LinkState::Failed,
        }
    }

    pub fn error(&self) -> String {
        self.error.lock().unwrap().clone()
    }
}

impl Drop for AppLink {
    fn drop(&mut self) {
        self.quit.store(true, Relaxed);
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct Activated(crossbeam_channel::Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let _ = self.0.send(());
        Ok(())
    }
}
impl IAgileObject_Impl for Activated_Impl {}

/// Closes a handle when dropped.
struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn activate(pid: u32) -> Result<IAudioClient> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            },
        },
    };
    // The blob points at `params`, so the variant must never free it.
    let variant = std::mem::ManuallyDrop::new(PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_BLOB,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    blob: BLOB { cbSize: size_of_val(&params) as u32, pBlobData: (&raw mut params).cast() },
                },
            }),
        },
    });
    unsafe {
        let (ready, done) = crossbeam_channel::bounded(1);
        let handler: IActivateAudioInterfaceCompletionHandler = Activated(ready).into();
        let op = ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*variant),
            &handler,
        )?;
        done.recv_timeout(Duration::from_secs(5)).context("Windows did not answer")?;
        let (mut code, mut client) = (windows::core::HRESULT(0), None);
        op.GetActivateResult(&mut code, &mut client)?;
        code.ok()?;
        Ok(client.context("no audio client")?.cast()?)
    }
}

/// Copies sound until the program ends or the link is dropped.
fn capture(pid: u32, rate: u32, out: &mut rtrb::Producer<f32>, state: &AtomicU8, quit: &AtomicBool) -> Result<()> {
    let client = activate(pid)?;
    let format = WAVEFORMATEX {
        wFormatTag: 3, // 32-bit float
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    unsafe {
        let flags =
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &format, None)?;
        let event = Owned(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(event.0)?;
        let reader: IAudioCaptureClient = client.GetService()?;
        let process = Owned(OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?);
        client.Start()?;
        state.store(LinkState::Connected as u8, Relaxed);
        while !quit.load(Relaxed) {
            // Time out regularly: a silent program sends nothing at all.
            if WaitForSingleObject(event.0, 200) != WAIT_OBJECT_0 {
                if WaitForSingleObject(process.0, 0) == WAIT_OBJECT_0 {
                    break;
                }
                continue;
            }
            while reader.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
                reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let n = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    for _ in 0..n.min(out.slots() / 2 * 2) {
                        let _ = out.push(0.0);
                    }
                } else {
                    // If the engine is not reading, newer sound is dropped whole.
                    let _ = out.push_entire_slice(std::slice::from_raw_parts(data.cast::<f32>(), n));
                }
                reader.ReleaseBuffer(frames)?;
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}
