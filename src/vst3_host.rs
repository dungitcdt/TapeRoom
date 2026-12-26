//! Hosts VST3 effects. Everything except `Fx::process` must be called on the
//! main thread, which is what the VST3 threading rules demand.

use crate::engine::{Fx, FxContext, MAX_BLOCK};
use crate::model::{from_hex, to_hex};
use crate::i18n::{tr, trf};
use anyhow::{Context, Result, bail, ensure};
use crossbeam_channel::{Receiver, Sender, bounded};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use vst3::Steinberg::Vst::{
    BusDirections_::{kInput, kOutput},
    BusTypes_::kMain,
    IAttributeList_::AttrID,
    MediaTypes_::kAudio,
    ProcessContext_::StatesAndFlags_ as Flags,
    ProcessModes_::{kOffline, kRealtime},
    RestartFlags_ as Restart, SpeakerArr,
    SymbolicSampleSizes_::kSample32,
    *,
};
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
use windows::core::{HSTRING, s};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub path: PathBuf,
    pub cid: String,
    pub name: String,
    pub vendor: String,
    pub category: String,
}

/// Finds plugin files in the standard VST3 folders.
pub fn find_plugins() -> Vec<PathBuf> {
    let mut roots = vec![];
    for (var, sub) in [("CommonProgramFiles", "VST3"), ("LOCALAPPDATA", "Programs\\Common\\VST3")] {
        if let Some(base) = std::env::var_os(var) {
            roots.push(PathBuf::from(base).join(sub));
        }
    }
    let mut found = vec![];
    while let Some(dir) = roots.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("vst3")) {
                found.push(path);
            } else if path.is_dir() {
                roots.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Loads a plugin file and lists its effects. A broken plugin can crash or
/// hang, so this runs in a separate process (see `scan`).
pub fn list_classes(path: &Path) -> Result<Vec<PluginInfo>> {
    let factory = load_factory(path)?;
    let mut found = vec![];
    unsafe {
        let factory2 = factory.cast::<IPluginFactory2>();
        let mut maker = std::mem::zeroed::<PFactoryInfo>();
        factory.getFactoryInfo(&mut maker);
        for i in 0..factory.countClasses() {
            let mut c = std::mem::zeroed::<PClassInfo>();
            if factory.getClassInfo(i, &mut c) != kResultOk || text(&c.category) != "Audio Module Class" {
                continue;
            }
            let mut c2 = std::mem::zeroed::<PClassInfo2>();
            let extended = factory2.as_ref().is_some_and(|f| f.getClassInfo2(i, &mut c2) == kResultOk);
            let category = if extended { text(&c2.subCategories) } else { String::new() };
            // Instruments need MIDI, which TapeRoom does not have.
            if category.split('|').any(|c| c == "Instrument") {
                continue;
            }
            let vendor = Some(text(&c2.vendor)).filter(|v| !v.is_empty()).unwrap_or_else(|| text(&maker.vendor));
            found.push(PluginInfo {
                path: path.into(),
                cid: to_hex(&c.cid.map(|b| b as u8)),
                name: text(&c.name),
                vendor,
                category,
            });
        }
    }
    Ok(found)
}

/// Marks the result line in the scanner's output; plugins may print anything.
pub const SCAN_MARK: &str = "TAPEROOM-SCAN:";

/// Runs `list_classes` in a child process with a time limit.
pub fn scan(path: &Path) -> Result<Vec<PluginInfo>> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--scan-plugin")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn()?;
    let mut pipe = child.stdout.take().context("no output")?;
    let (tx, rx) = bounded(1);
    std::thread::spawn(move || {
        let mut out = vec![];
        let _ = pipe.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    let out = rx.recv_timeout(std::time::Duration::from_secs(90));
    let _ = child.kill();
    let _ = child.wait();
    let out = String::from_utf8_lossy(&out.context(tr("The plugin did not respond"))?).into_owned();
    let line = out.lines().find_map(|l| l.strip_prefix(SCAN_MARK)).context(tr("The plugin crashed while loading"))?;
    serde_json::from_str::<Result<Vec<PluginInfo>, String>>(line)?.map_err(anyhow::Error::msg)
}

fn text(s: &[c_char]) -> String {
    let bytes: Vec<u8> = s.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn load_factory(path: &Path) -> Result<ComPtr<IPluginFactory>> {
    thread_local!(static LOADED: RefCell<HashMap<PathBuf, ComPtr<IPluginFactory>>> = RefCell::default());
    if let Some(f) = LOADED.with_borrow(|l| l.get(path).cloned()) {
        return Ok(f);
    }
    // A plugin is either a DLL or a folder with the DLL inside.
    let dll = if path.is_dir() {
        path.join("Contents/x86_64-win").join(path.file_name().context(tr("bad plugin path"))?)
    } else {
        path.to_path_buf()
    };
    ensure!(dll.exists(), "{}", trf("{} was not found", &[&dll.display()]));
    let factory = unsafe {
        // Modules stay loaded: many plugins crash when unloaded.
        let module = LoadLibraryExW(&HSTRING::from(dll.as_path()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
            .with_context(|| trf("{} could not be loaded", &[&dll.display()]))?;
        if let Some(init) = GetProcAddress(module, s!("InitDll")) {
            let init: extern "system" fn() -> bool = std::mem::transmute(init);
            ensure!(init(), "{}", trf("{} refused to start", &[&path.display()]));
        }
        let get = GetProcAddress(module, s!("GetPluginFactory")).context(tr("This is not a VST3 plugin"))?;
        let get: extern "system" fn() -> *mut IPluginFactory = std::mem::transmute(get);
        ComPtr::from_raw(get()).context(tr("The plugin has no factory"))?
    };
    if let Some(f3) = factory.cast::<IPluginFactory3>() {
        unsafe { f3.setHostContext(host_context()) };
    }
    LOADED.with_borrow_mut(|l| l.insert(path.into(), factory.clone()));
    Ok(factory)
}

fn host_context() -> *mut FUnknown {
    thread_local!(static HOST: ComPtr<IHostApplication> = ComWrapper::new(Host).to_com_ptr().unwrap());
    HOST.with(|h| h.as_ptr().cast())
}

/// Copies a string into a VST3 UTF-16 buffer.
fn put_text(to: &mut [TChar], s: &str) {
    let last = to.len() - 1;
    let len = s.encode_utf16().take(last).zip(to.iter_mut()).map(|(c, t)| *t = c as TChar).count();
    to[len] = 0;
}

struct Host;
impl Class for Host {
    type Interfaces = (IHostApplication,);
}
impl IHostApplicationTrait for Host {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        put_text(unsafe { &mut *name }, "TapeRoom");
        kResultOk
    }

    unsafe fn createInstance(&self, cid: *mut TUID, _iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        unsafe {
            let id = (*cid).map(|b| b as u8);
            *obj = if id == IMessage::IID {
                let ptr = ComWrapper::new(Message::default()).to_com_ptr::<IMessage>().unwrap();
                ptr.into_raw().cast()
            } else if id == IAttributeList::IID {
                let ptr = ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().unwrap();
                ptr.into_raw().cast()
            } else {
                *obj = std::ptr::null_mut();
                return kNoInterface;
            };
        }
        kResultOk
    }
}

/// Messages carry data between the two halves of a plugin.
struct Message {
    id: RefCell<CString>,
    attributes: ComPtr<IAttributeList>,
}
impl Default for Message {
    fn default() -> Self {
        Message { id: RefCell::default(), attributes: ComWrapper::new(Attributes::default()).to_com_ptr().unwrap() }
    }
}
impl Class for Message {
    type Interfaces = (IMessage,);
}
impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }
    unsafe fn setMessageID(&self, id: FIDString) {
        if !id.is_null() {
            *self.id.borrow_mut() = unsafe { CStr::from_ptr(id) }.to_owned();
        }
    }
    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_ptr()
    }
}

enum Attribute {
    Int(i64),
    Float(f64),
    Text(Vec<TChar>),
    Binary(Vec<u8>),
}

#[derive(Default)]
struct Attributes(RefCell<HashMap<CString, Attribute>>);
impl Attributes {
    unsafe fn set(&self, id: AttrID, value: Attribute) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        self.0.borrow_mut().insert(unsafe { CStr::from_ptr(id) }.to_owned(), value);
        kResultOk
    }
    unsafe fn get(&self, id: AttrID, read: impl FnOnce(&Attribute) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        let map = self.0.borrow();
        if map.get(unsafe { CStr::from_ptr(id) }).is_some_and(read) { kResultOk } else { kResultFalse }
    }
}
impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}
impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        unsafe { self.set(id, Attribute::Int(value)) }
    }
    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        unsafe { self.get(id, |a| if let Attribute::Int(v) = a { *value = *v; true } else { false }) }
    }
    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        unsafe { self.set(id, Attribute::Float(value)) }
    }
    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        unsafe { self.get(id, |a| if let Attribute::Float(v) = a { *value = *v; true } else { false }) }
    }
    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        unsafe {
            let len = (0..).take_while(|i| *string.add(*i) != 0).count();
            self.set(id, Attribute::Text(std::slice::from_raw_parts(string, len + 1).to_vec()))
        }
    }
    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: uint32) -> tresult {
        unsafe {
            self.get(id, |a| {
                let (Attribute::Text(v), room @ 1..) = (a, size as usize / 2) else { return false };
                let n = v.len().min(room);
                std::ptr::copy_nonoverlapping(v.as_ptr(), string, n);
                *string.add(n - 1) = 0;
                true
            })
        }
    }
    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        let data = if size == 0 { &[] } else { unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size as usize) } };
        unsafe { self.set(id, Attribute::Binary(data.to_vec())) }
    }
    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        unsafe {
            self.get(id, |a| {
                let Attribute::Binary(v) = a else { return false };
                *data = v.as_ptr().cast();
                *size = v.len() as u32;
                true
            })
        }
    }
}

/// An in-memory `IBStream` for plugin state.
#[derive(Default)]
struct MemoryStream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}
impl Class for MemoryStream {
    type Interfaces = (IBStream,);
}
impl IBStreamTrait for MemoryStream {
    unsafe fn read(&self, buffer: *mut c_void, bytes: int32, done: *mut int32) -> tresult {
        let data = self.data.borrow();
        let pos = self.pos.get().min(data.len());
        let n = (bytes.max(0) as usize).min(data.len() - pos);
        unsafe {
            std::ptr::copy_nonoverlapping(data[pos..].as_ptr(), buffer.cast(), n);
            if !done.is_null() {
                *done = n as i32;
            }
        }
        self.pos.set(pos + n);
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, bytes: int32, done: *mut int32) -> tresult {
        let n = bytes.max(0) as usize;
        let mut data = self.data.borrow_mut();
        let pos = self.pos.get();
        if data.len() < pos + n {
            data.resize(pos + n, 0);
        }
        unsafe {
            std::ptr::copy_nonoverlapping(buffer.cast(), data[pos..].as_mut_ptr(), n);
            if !done.is_null() {
                *done = n as i32;
            }
        }
        self.pos.set(pos + n);
        kResultOk
    }
    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let base = match mode {
            0 => 0,
            1 => self.pos.get() as i64,
            2 => self.data.borrow().len() as i64,
            _ => return kInvalidArgument,
        };
        self.pos.set((base + pos).max(0) as usize);
        unsafe { self.tell(result) }
    }
    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        if !pos.is_null() {
            unsafe { *pos = self.pos.get() as i64 };
        }
        kResultOk
    }
}

fn read_state(get: impl FnOnce(*mut IBStream) -> tresult) -> Option<Vec<u8>> {
    let stream = ComWrapper::new(MemoryStream::default());
    let ok = get(stream.as_com_ref::<IBStream>()?.as_ptr()) == kResultOk;
    let data = stream.data.take();
    (ok && !data.is_empty()).then_some(data)
}

fn write_state(data: &[u8], set: impl FnOnce(*mut IBStream) -> tresult) {
    let stream = ComWrapper::new(MemoryStream { data: RefCell::new(data.to_vec()), pos: Cell::new(0) });
    set(stream.as_com_ref::<IBStream>().unwrap().as_ptr());
}

/// Set when any plugin parameter was changed by hand, so the project needs saving.
pub static EDITED: AtomicBool = AtomicBool::new(false);

type ParamEdit = (ParamID, ParamValue);

/// Receives edits made in the plugin's window.
struct Handler {
    edits: Sender<ParamEdit>,
    restart: Arc<AtomicI32>,
}
impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}
impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        EDITED.store(true, Relaxed);
        let _ = self.edits.try_send((id, value));
        kResultOk
    }
    unsafe fn endEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        self.restart.fetch_or(flags, Relaxed);
        kResultOk
    }
}

const MAX_PARAMS: usize = 128;

/// One parameter's change within a block. Only the newest value is kept.
#[derive(Default)]
struct ParamQueue {
    id: Cell<ParamID>,
    point: Cell<Option<(i32, ParamValue)>>,
}
impl Class for ParamQueue {
    type Interfaces = (IParamValueQueue,);
}
impl IParamValueQueueTrait for ParamQueue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.point.get().is_some() as i32
    }
    unsafe fn getPoint(&self, index: int32, offset: *mut int32, value: *mut ParamValue) -> tresult {
        let (0, Some((o, v))) = (index, self.point.get()) else { return kInvalidArgument };
        unsafe {
            *offset = o;
            *value = v;
        }
        kResultOk
    }
    unsafe fn addPoint(&self, offset: int32, value: ParamValue, index: *mut int32) -> tresult {
        self.point.set(Some((offset, value)));
        if !index.is_null() {
            unsafe { *index = 0 };
        }
        kResultOk
    }
}

/// A preallocated `IParameterChanges`, reused for every block.
struct ParamChanges {
    queues: Vec<ComWrapper<ParamQueue>>,
    used: Cell<usize>,
}
impl ParamChanges {
    fn new() -> ComWrapper<Self> {
        let queues = (0..MAX_PARAMS).map(|_| ComWrapper::new(ParamQueue::default())).collect();
        ComWrapper::new(ParamChanges { queues, used: Cell::new(0) })
    }
    fn queue(&self, id: ParamID) -> Option<usize> {
        let used = self.used.get();
        if let Some(i) = self.queues[..used].iter().position(|q| q.id.get() == id) {
            return Some(i);
        }
        let q = self.queues.get(used)?;
        q.id.set(id);
        q.point.set(None);
        self.used.set(used + 1);
        Some(used)
    }
    fn raw(&self, index: usize) -> *mut IParamValueQueue {
        self.queues[..self.used.get()]
            .get(index)
            .map_or(std::ptr::null_mut(), |q| q.as_com_ref::<IParamValueQueue>().unwrap().as_ptr())
    }
}
impl Class for ParamChanges {
    type Interfaces = (IParameterChanges,);
}
impl IParameterChangesTrait for ParamChanges {
    unsafe fn getParameterCount(&self) -> int32 {
        self.used.get() as i32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.raw(index as usize)
    }
    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        let Some(i) = self.queue(unsafe { *id }) else { return std::ptr::null_mut() };
        if !index.is_null() {
            unsafe { *index = i as i32 };
        }
        self.raw(i)
    }
}

struct NoEvents;
impl Class for NoEvents {
    type Interfaces = (IEventList,);
}
impl IEventListTrait for NoEvents {
    unsafe fn getEventCount(&self) -> int32 {
        0
    }
    unsafe fn getEvent(&self, _: int32, _: *mut Event) -> tresult {
        kResultFalse
    }
    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kResultOk
    }
}

/// Audio buffers for every bus in one direction. The main bus comes first.
struct Buses {
    data: Vec<Vec<f32>>,
    _pointers: Vec<Vec<*mut f32>>,
    raw: Vec<AudioBusBuffers>,
    main: usize,
}
impl Buses {
    fn new(channels: &[usize]) -> Self {
        let mut data: Vec<Vec<f32>> = (0..channels.iter().sum()).map(|_| vec![0.0; MAX_BLOCK]).collect();
        let mut all = data.iter_mut().map(|d| d.as_mut_ptr());
        let mut pointers: Vec<Vec<*mut f32>> = channels.iter().map(|n| all.by_ref().take(*n).collect()).collect();
        let raw = pointers
            .iter_mut()
            .map(|p| AudioBusBuffers {
                numChannels: p.len() as i32,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: p.as_mut_ptr() },
            })
            .collect();
        Buses { data, _pointers: pointers, raw, main: channels.first().copied().unwrap_or(0) }
    }
}

struct Realtime {
    active: bool,
    offline: bool,
    ins: Buses,
    outs: Buses,
    edits: Receiver<ParamEdit>,
    /// Values the plugin reports, such as meters, for its window.
    reports: Sender<ParamEdit>,
    in_changes: ComWrapper<ParamChanges>,
    out_changes: ComWrapper<ParamChanges>,
    in_events: ComWrapper<NoEvents>,
    out_events: ComWrapper<NoEvents>,
    /// Dry signal kept for bypass, delayed like the plugin would.
    dry: Vec<[f32; 2]>,
    dry_at: usize,
}

pub struct Vst3 {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    separate_controller: bool,
    connection: Option<[ComPtr<IConnectionPoint>; 2]>,
    _handler: ComPtr<IComponentHandler>,
    restart: Arc<AtomicI32>,
    reports: Receiver<ParamEdit>,
    /// Values from automation: to the sound, and to the plugin's window.
    moves: [Sender<ParamEdit>; 2],
    pub bypass: AtomicBool,
    latency: AtomicUsize,
    rate: Cell<f64>,
    /// Held by the audio thread while processing (it only ever tries), and by
    /// the main thread while it reconfigures the plugin.
    rt: Mutex<Realtime>,
}

// SAFETY: the audio thread only touches `processor`, the atomics and `rt`, which
// VST3 allows. All other fields are used on the main thread alone.
unsafe impl Send for Vst3 {}
unsafe impl Sync for Vst3 {}

impl Vst3 {
    pub fn load(path: &Path, cid: &str, rate: f64) -> Result<Vst3> {
        let factory = load_factory(path)?;
        let cid: TUID = from_hex(cid)
            .and_then(|v| <[u8; 16]>::try_from(v).ok())
            .context(tr("The plugin id is damaged"))?
            .map(|b| b as c_char);
        unsafe {
            let component: ComPtr<IComponent> = create(&factory, &cid).context(tr("The plugin could not be created"))?;
            ensure!(component.initialize(host_context()) == kResultOk, "{}", tr("The plugin refused to start"));
            let processor = component.cast::<IAudioProcessor>().context(tr("The plugin does not process audio"))?;
            ensure!(processor.canProcessSampleSize(kSample32) == kResultOk, "{}", tr("The plugin cannot process 32-bit audio"));

            // The editing half may be the same object or a separate one.
            let mut separate_controller = false;
            let mut controller = component.cast::<IEditController>();
            if controller.is_none() {
                let mut id: TUID = [0; 16];
                if component.getControllerClassId(&mut id) == kResultOk {
                    controller = create::<IEditController>(&factory, &id)
                        .filter(|c| c.initialize(host_context()) == kResultOk);
                    separate_controller = controller.is_some();
                }
            }
            let (edit_tx, edits) = bounded(4096);
            let (report_tx, reports) = bounded(1024);
            let restart = Arc::new(AtomicI32::new(0));
            let moves = [edit_tx.clone(), report_tx.clone()];
            let handler = ComWrapper::new(Handler { edits: edit_tx, restart: restart.clone() })
                .to_com_ptr::<IComponentHandler>()
                .unwrap();
            let mut connection = None;
            if let Some(c) = &controller {
                c.setComponentHandler(handler.as_ptr());
                if separate_controller
                    && let (Some(a), Some(b)) = (component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>())
                {
                    a.connect(b.as_ptr());
                    b.connect(a.as_ptr());
                    connection = Some([a, b]);
                }
                if let Some(state) = read_state(|s| component.getState(s)) {
                    write_state(&state, |s| c.setComponentState(s));
                }
            }
            let plugin = Vst3 {
                component,
                processor,
                controller,
                separate_controller,
                connection,
                _handler: handler,
                restart,
                reports,
                moves,
                bypass: AtomicBool::new(false),
                latency: AtomicUsize::new(0),
                rate: Cell::new(rate),
                rt: Mutex::new(Realtime {
                    active: false,
                    offline: false,
                    ins: Buses::new(&[]),
                    outs: Buses::new(&[]),
                    edits,
                    reports: report_tx,
                    in_changes: ParamChanges::new(),
                    out_changes: ParamChanges::new(),
                    in_events: ComWrapper::new(NoEvents),
                    out_events: ComWrapper::new(NoEvents),
                    dry: vec![[0.0; 2]; crate::engine::MAX_DELAY],
                    dry_at: 0,
                }),
            };
            plugin.activate(rate, false)?;
            Ok(plugin)
        }
    }

    /// (Re)configures the plugin for a sample rate. The audio thread passes the
    /// signal through untouched in the meantime.
    pub fn activate(&self, rate: f64, offline: bool) -> Result<()> {
        let mut rt = self.rt.lock().unwrap();
        self.deactivate(&mut rt);
        self.rate.set(rate);
        rt.offline = offline;
        unsafe {
            let count = |dir| self.component.getBusCount(kAudio, dir).max(0);
            let (ins, outs) = (count(kInput), count(kOutput));
            ensure!(outs > 0, "{}", tr("The plugin has no audio output"));
            // Ask for stereo; plugins that refuse keep their own layout.
            let mut want_in = vec![SpeakerArr::kStereo; ins as usize];
            let mut want_out = vec![SpeakerArr::kStereo; outs as usize];
            self.processor.setBusArrangements(want_in.as_mut_ptr(), ins, want_out.as_mut_ptr(), outs);
            let mut setup = ProcessSetup {
                processMode: if offline { kOffline } else { kRealtime },
                symbolicSampleSize: kSample32,
                maxSamplesPerBlock: MAX_BLOCK as i32,
                sampleRate: rate,
            };
            self.processor.setupProcessing(&mut setup);
            let layout = |dir, n| -> Vec<usize> {
                (0..n)
                    .map(|i| {
                        let mut bus = std::mem::zeroed::<BusInfo>();
                        self.component.getBusInfo(kAudio, dir, i, &mut bus);
                        let main = i == 0 && bus.busType == kMain;
                        self.component.activateBus(kAudio, dir, i, main as TBool);
                        bus.channelCount.max(0) as usize
                    })
                    .collect()
            };
            rt.ins = Buses::new(&layout(kInput, ins));
            rt.outs = Buses::new(&layout(kOutput, outs));
            ensure!(rt.outs.main > 0, "{}", tr("The plugin has no audio output"));
            ensure!(self.component.setActive(1) == kResultOk, "{}", tr("The plugin could not be activated"));
            // Many plugins answer "not implemented" here, which is fine.
            self.processor.setProcessing(1);
            self.latency.store((self.processor.getLatencySamples() as usize).min(crate::engine::MAX_DELAY - 1), Relaxed);
        }
        rt.active = true;
        Ok(())
    }

    fn deactivate(&self, rt: &mut Realtime) {
        if std::mem::take(&mut rt.active) {
            unsafe {
                self.processor.setProcessing(0);
                self.component.setActive(0);
            }
        }
    }

    /// Main-thread upkeep, once per UI frame. Returns true if latency changed.
    pub fn idle(&self) -> bool {
        let before = self.latency();
        let flags = self.restart.swap(0, Relaxed);
        if flags & (Restart::kLatencyChanged | Restart::kIoChanged | Restart::kReloadComponent) != 0 {
            let offline = self.rt.lock().unwrap().offline;
            if let Err(e) = self.activate(self.rate.get(), offline) {
                eprintln!("plugin restart: {e:#}");
            }
        }
        for (id, value) in self.reports.try_iter() {
            if let Some(c) = &self.controller {
                unsafe { c.setParamNormalized(id, value) };
            }
        }
        self.latency() != before
    }

    /// Settings that can be automated: id and name.
    pub fn params(&self) -> Vec<(u32, String)> {
        let Some(c) = &self.controller else { return vec![] };
        let mut found = vec![];
        for i in 0..unsafe { c.getParameterCount() } {
            unsafe {
                let mut info = std::mem::zeroed::<ParameterInfo>();
                if c.getParameterInfo(i, &mut info) == kResultOk && info.flags & ParameterInfo_::ParameterFlags_::kCanAutomate as i32 != 0 {
                    let end = info.title.iter().position(|c| *c == 0).unwrap_or(info.title.len());
                    let title: Vec<u16> = info.title[..end].iter().map(|c| *c as u16).collect();
                    found.push((info.id, String::from_utf16_lossy(&title)));
                }
            }
        }
        found
    }

    /// Where a setting stands now, from 0 to 1.
    pub fn param(&self, id: u32) -> f32 {
        self.controller.as_ref().map_or(0.0, |c| unsafe { c.getParamNormalized(id) as f32 })
    }

    /// Component and controller state, hex encoded.

    pub fn state(&self) -> (String, String) {
        let component = read_state(|s| unsafe { self.component.getState(s) });
        let controller = self.controller.as_ref().and_then(|c| read_state(|s| unsafe { c.getState(s) }));
        (to_hex(&component.unwrap_or_default()), to_hex(&controller.unwrap_or_default()))
    }

    pub fn set_state(&self, component: &str, controller: &str) {
        if let Some(data) = from_hex(component).filter(|d| !d.is_empty()) {
            write_state(&data, |s| unsafe { self.component.setState(s) });
            if let Some(c) = &self.controller {
                write_state(&data, |s| unsafe { c.setComponentState(s) });
            }
        }
        if let (Some(data), Some(c)) = (from_hex(controller).filter(|d| !d.is_empty()), &self.controller) {
            write_state(&data, |s| unsafe { c.setState(s) });
        }
    }

    pub fn create_view(&self) -> Result<ComPtr<IPlugView>> {
        let controller = self.controller.as_ref().context(tr("This plugin has no window"))?;
        unsafe {
            let view = ComPtr::from_raw(controller.createView(c"editor".as_ptr())).context(tr("This plugin has no window"))?;
            if view.isPlatformTypeSupported(kPlatformTypeHWND) != kResultTrue {
                bail!("{}", tr("This plugin's window does not support Windows"));
            }
            Ok(view)
        }
    }
}

unsafe fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj = std::ptr::null_mut();
    let iid = I::IID;
    unsafe {
        let ok = factory.createInstance(cid.as_ptr(), iid.as_ptr().cast(), &mut obj) == kResultOk;
        ComPtr::from_raw(obj.cast::<I>()).filter(|_| ok)
    }
}

impl Drop for Vst3 {
    fn drop(&mut self) {
        let mut rt = self.rt.lock().unwrap();
        self.deactivate(&mut rt);
        drop(rt);
        unsafe {
            if let Some([a, b]) = &self.connection {
                a.disconnect(b.as_ptr());
                b.disconnect(a.as_ptr());
            }
            if let Some(c) = &self.controller {
                c.setComponentHandler(std::ptr::null_mut());
                if self.separate_controller {
                    c.terminate();
                }
            }
            self.component.terminate();
        }
    }
}

impl Fx for Vst3 {
    fn set_param(&self, id: u32, place: f32) {
        for to in &self.moves {
            let _ = to.try_send((id, place as f64));
        }
    }

    fn latency(&self) -> usize {
        self.latency.load(Relaxed)
    }

    fn process(&self, l: &mut [f32], r: &mut [f32], ctx: &FxContext) {
        let Ok(mut guard) = self.rt.try_lock() else { return };
        let rt = &mut *guard;
        if !rt.active {
            return;
        }
        let n = l.len();
        let bypass = self.bypass.load(Relaxed);
        let (latency, size) = (self.latency(), rt.dry.len());
        let dry_from = rt.dry_at;
        for (i, (l, r)) in l.iter().zip(&*r).enumerate() {
            rt.dry[(dry_from + i) % size] = [*l, *r];
        }
        rt.dry_at = (dry_from + n) % size;

        // The plugin keeps running while bypassed so it resumes seamlessly.
        match rt.ins.main {
            0 => {}
            1 => {
                for (o, (l, r)) in rt.ins.data[0].iter_mut().zip(l.iter().zip(&*r)) {
                    *o = (l + r) * 0.5;
                }
            }
            _ => {
                rt.ins.data[0][..n].copy_from_slice(l);
                rt.ins.data[1][..n].copy_from_slice(r);
            }
        }
        rt.in_changes.used.set(0);
        rt.out_changes.used.set(0);
        while !rt.edits.is_empty() && rt.in_changes.used.get() < MAX_PARAMS {
            let Ok((id, value)) = rt.edits.try_recv() else { break };
            if let Some(q) = rt.in_changes.queue(id) {
                rt.in_changes.queues[q].point.set(Some((0, value)));
            }
        }
        let beats = ctx.pos as f64 / ctx.rate * ctx.bpm / 60.0;
        let bar = ctx.beats_per_bar.max(1) as f64;
        let mut state = Flags::kTempoValid
            | Flags::kTimeSigValid
            | Flags::kProjectTimeMusicValid
            | Flags::kBarPositionValid
            | Flags::kContTimeValid;
        if ctx.playing {
            state |= Flags::kPlaying;
        }
        if ctx.recording {
            state |= Flags::kRecording;
        }
        unsafe {
            let mut context = std::mem::zeroed::<ProcessContext>();
            context.state = state as u32;
            context.sampleRate = ctx.rate;
            context.projectTimeSamples = ctx.pos;
            context.continousTimeSamples = ctx.pos;
            context.projectTimeMusic = beats;
            context.barPositionMusic = (beats / bar).floor() * bar;
            context.tempo = ctx.bpm;
            context.timeSigNumerator = ctx.beats_per_bar as i32;
            context.timeSigDenominator = 4;
            let ptr = |c: &ComWrapper<ParamChanges>| c.as_com_ref::<IParameterChanges>().unwrap().as_ptr();
            let events = |c: &ComWrapper<NoEvents>| c.as_com_ref::<IEventList>().unwrap().as_ptr();
            let mut data = ProcessData {
                processMode: if rt.offline { kOffline } else { kRealtime },
                symbolicSampleSize: kSample32,
                numSamples: n as i32,
                numInputs: rt.ins.raw.len() as i32,
                numOutputs: rt.outs.raw.len() as i32,
                inputs: rt.ins.raw.as_mut_ptr(),
                outputs: rt.outs.raw.as_mut_ptr(),
                inputParameterChanges: ptr(&rt.in_changes),
                outputParameterChanges: ptr(&rt.out_changes),
                inputEvents: events(&rt.in_events),
                outputEvents: events(&rt.out_events),
                processContext: &mut context,
            };
            let ok = self.processor.process(&mut data) == kResultOk;
            for q in &rt.out_changes.queues[..rt.out_changes.used.get()] {
                if let Some((_, value)) = q.point.get() {
                    let _ = rt.reports.try_send((q.id.get(), value));
                }
            }
            if bypass || !ok {
                for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
                    [*l, *r] = rt.dry[(dry_from + i + size - latency) % size];
                }
                return;
            }
        }
        l.copy_from_slice(&rt.outs.data[0][..n]);
        r.copy_from_slice(&rt.outs.data[(rt.outs.main > 1) as usize][..n]);
    }
}

/// Lets a plugin resize the window it lives in.
pub struct Frame(pub Box<dyn Fn(i32, i32)>);
impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}
impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        let (Some(view), Some(rect)) = (unsafe { ComRef::from_raw(view) }, unsafe { size.as_mut() }) else {
            return kInvalidArgument;
        };
        (self.0)(rect.right - rect.left, rect.bottom - rect.top);
        unsafe { view.onSize(rect) }
    }
}
