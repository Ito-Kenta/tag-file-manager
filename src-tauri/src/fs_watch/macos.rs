use super::flags::{classify_flags, item_is_dir, EventClass, STREAM_CREATE_FLAGS};
use super::RawFsEvent;
use core_foundation::array::CFArray;
use core_foundation::base::TCFType;
use core_foundation::runloop::{kCFRunLoopDefaultMode, CFRunLoop};
use core_foundation::string::CFString;
use core_foundation::uuid::CFUUID;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

type FSEventStreamRef = *mut c_void;
type FSEventStreamEventId = u64;
type FSEventStreamEventFlags = u32;
type CFAllocatorRef = *const c_void;
type CFArrayRef = *const c_void;
type CFRunLoopRef = *mut c_void;
type CFStringRef = *const c_void;
type CFUUIDRef = *const c_void;
type CFIndex = isize;

#[repr(C)]
struct FSEventStreamContext {
    version: CFIndex,
    info: *mut c_void,
    retain: Option<extern "C" fn(*const c_void) -> *const c_void>,
    release: Option<extern "C" fn(*const c_void)>,
    copy_description: Option<extern "C" fn(*const c_void) -> CFStringRef>,
}

type FSEventStreamCallback = extern "C" fn(
    stream_ref: FSEventStreamRef,
    info: *mut c_void,
    num_events: usize,
    event_paths: *mut c_void,
    event_flags: *const FSEventStreamEventFlags,
    event_ids: *const FSEventStreamEventId,
);

#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn FSEventStreamCreate(
        allocator: CFAllocatorRef,
        callback: FSEventStreamCallback,
        context: *mut FSEventStreamContext,
        paths_to_watch: CFArrayRef,
        since_when: FSEventStreamEventId,
        latency: f64,
        flags: u32,
    ) -> FSEventStreamRef;
    fn FSEventStreamScheduleWithRunLoop(
        stream: FSEventStreamRef,
        run_loop: CFRunLoopRef,
        mode: CFStringRef,
    );
    fn FSEventStreamStart(stream: FSEventStreamRef) -> u8;
    fn FSEventStreamStop(stream: FSEventStreamRef);
    fn FSEventStreamInvalidate(stream: FSEventStreamRef);
    fn FSEventStreamRelease(stream: FSEventStreamRef);
    fn FSEventsGetCurrentEventId() -> FSEventStreamEventId;
    fn FSEventsCopyUUIDForDevice(dev: i32) -> CFUUIDRef;
}

struct CallbackState {
    tx: SyncSender<Vec<RawFsEvent>>,
    overflow: Arc<AtomicBool>,
}

pub struct FsEventsSession {
    stop_tx: Sender<()>,
    join: Option<JoinHandle<()>>,
}

impl FsEventsSession {
    pub fn start(
        root: PathBuf,
        since_when: u64,
        tx: SyncSender<Vec<RawFsEvent>>,
        overflow: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let (stop_tx, stop_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("fs-events".into())
            .spawn(move || {
                run_stream_thread(root, since_when, tx, overflow, stop_rx, ready_tx);
            })
            .map_err(|err| err.to_string())?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                stop_tx,
                join: Some(join),
            }),
            Ok(Err(err)) => {
                let _ = join.join();
                Err(err)
            }
            Err(_) => {
                let _ = stop_tx.send(());
                let _ = join.join();
                Err("FSEvents stream did not start".into())
            }
        }
    }

    pub fn stop(mut self) {
        let _ = self.stop_tx.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for FsEventsSession {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(());
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn current_event_id() -> Option<u64> {
    let id = unsafe { FSEventsGetCurrentEventId() };
    if id == 0 {
        None
    } else {
        Some(id)
    }
}

pub fn device_uuid_for_root(root: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(root).ok()?;
    let uuid_ref = unsafe { FSEventsCopyUUIDForDevice(meta.dev() as i32) };
    if uuid_ref.is_null() {
        return None;
    }
    let uuid = unsafe { CFUUID::wrap_under_create_rule(uuid_ref as _) };
    Some(uuid_bytes_to_string(&uuid))
}

fn uuid_bytes_to_string(uuid: &CFUUID) -> String {
    let bytes = unsafe { core_foundation::uuid::CFUUIDGetUUIDBytes(uuid.as_concrete_TypeRef()) };
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes.byte0,
        bytes.byte1,
        bytes.byte2,
        bytes.byte3,
        bytes.byte4,
        bytes.byte5,
        bytes.byte6,
        bytes.byte7,
        bytes.byte8,
        bytes.byte9,
        bytes.byte10,
        bytes.byte11,
        bytes.byte12,
        bytes.byte13,
        bytes.byte14,
        bytes.byte15
    )
}

pub fn history_available() -> bool {
    current_event_id().is_some()
}

fn run_stream_thread(
    root: PathBuf,
    since_when: u64,
    tx: SyncSender<Vec<RawFsEvent>>,
    overflow: Arc<AtomicBool>,
    stop_rx: mpsc::Receiver<()>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) {
    let path = match root.to_str() {
        Some(path) => path,
        None => {
            let _ = ready_tx.send(Err("root path is not valid UTF-8".into()));
            return;
        }
    };

    let cf_path = CFString::new(path);
    let paths = CFArray::from_CFTypes(&[cf_path.as_CFType()]);
    let state = Box::new(CallbackState { tx, overflow });
    let info = Box::into_raw(state);

    let mut context = FSEventStreamContext {
        version: 0,
        info: info as *mut c_void,
        retain: None,
        release: None,
        copy_description: None,
    };

    let stream = unsafe {
        FSEventStreamCreate(
            std::ptr::null(),
            fs_events_callback,
            &mut context,
            paths.as_concrete_TypeRef() as CFArrayRef,
            since_when,
            0.25,
            STREAM_CREATE_FLAGS,
        )
    };
    if stream.is_null() {
        unsafe {
            drop(Box::from_raw(info));
        }
        let _ = ready_tx.send(Err("FSEventStreamCreate failed".into()));
        return;
    }

    let run_loop = CFRunLoop::get_current();
    unsafe {
        FSEventStreamScheduleWithRunLoop(
            stream,
            run_loop.as_concrete_TypeRef() as CFRunLoopRef,
            kCFRunLoopDefaultMode as CFStringRef,
        );
        if FSEventStreamStart(stream) == 0 {
            FSEventStreamInvalidate(stream);
            FSEventStreamRelease(stream);
            drop(Box::from_raw(info));
            let _ = ready_tx.send(Err("FSEventStreamStart failed".into()));
            return;
        }
    }

    let _ = ready_tx.send(Ok(()));

    let run_loop_ref = run_loop.as_concrete_TypeRef();
    unsafe {
        CFRetain(run_loop_ref as *const c_void);
    }
    let run_loop_ptr = run_loop_ref as usize;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_flag_thread = stop_flag.clone();
    let stop_join = thread::spawn(move || {
        let _ = stop_rx.recv();
        stop_flag_thread.store(true, Ordering::SeqCst);
        unsafe {
            CFRunLoopWakeUp(run_loop_ptr as CFRunLoopRef);
        }
    });

    loop {
        CFRunLoop::run_in_mode(
            unsafe { kCFRunLoopDefaultMode },
            Duration::from_millis(200),
            false,
        );
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }
    }

    let _ = stop_join.join();

    unsafe {
        FSEventStreamStop(stream);
        FSEventStreamInvalidate(stream);
        FSEventStreamRelease(stream);
        CFRelease(run_loop_ptr as *const c_void);
        drop(Box::from_raw(info));
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFRunLoopWakeUp(rl: CFRunLoopRef);
    fn CFRetain(cf: *const c_void) -> *const c_void;
    fn CFRelease(cf: *const c_void);
}

extern "C" fn fs_events_callback(
    _stream_ref: FSEventStreamRef,
    info: *mut c_void,
    num_events: usize,
    event_paths: *mut c_void,
    event_flags: *const FSEventStreamEventFlags,
    event_ids: *const FSEventStreamEventId,
) {
    if info.is_null() || event_paths.is_null() || num_events == 0 {
        return;
    }
    let state = unsafe { &*(info as *const CallbackState) };
    let array = unsafe { CFArray::<*const c_void>::wrap_under_get_rule(event_paths as _) };
    let mut batch = Vec::with_capacity(num_events);
    for index in 0..num_events {
        let flags = unsafe { *event_flags.add(index) };
        let event_id = unsafe { *event_ids.add(index) };
        let class = classify_flags(flags);
        if class == EventClass::HistoryDone {
            batch.push(RawFsEvent {
                path: PathBuf::new(),
                flags,
                event_id,
                is_dir: false,
            });
            continue;
        }
        let path = cf_array_string(&array, index as CFIndex).unwrap_or_default();
        batch.push(RawFsEvent {
            path: PathBuf::from(path),
            flags,
            event_id,
            is_dir: item_is_dir(flags),
        });
    }
    if state.tx.try_send(batch).is_err() {
        state.overflow.store(true, Ordering::SeqCst);
    }
}

fn cf_array_string(array: &CFArray<*const c_void>, index: CFIndex) -> Option<String> {
    let value = array.get(index)?;
    let ptr = *value;
    if ptr.is_null() {
        return None;
    }
    let cf_string = unsafe { CFString::wrap_under_get_rule(ptr as _) };
    Some(cf_string.to_string())
}
