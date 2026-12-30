mod batch;
mod flags;
#[cfg(target_os = "macos")]
mod macos;
mod persist;
mod scan;

use crate::folder::canonicalize_existing;
use batch::{
    kind_from_item_flags, pair_renames, EventBatcher, FlushedBatch, FsChangeDto, RenameHint,
    DEFAULT_MAX_PATHS,
};
use flags::{classify_flags, EventClass, FLAG_ITEM_RENAMED};
use persist::{
    checkpoint_for, decide_resume, default_store_path, load_store, save_store, upsert_checkpoint,
    ResumeDecision, WatchCheckpoint,
};
use scan::{diff_snapshots, filter_under_root, path_is_under_root, snapshot_tree};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Tauri event name. The frontend card will subscribe; this module only emits.
pub const FS_WATCH_EVENT: &str = "fs-watch-changes";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FsChangeKind {
    Created,
    Modified,
    Moved,
    Removed,
}

#[derive(Debug, Clone)]
pub struct RawFsEvent {
    pub path: PathBuf,
    pub flags: u32,
    pub event_id: u64,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsWatchBatchDto {
    pub root: String,
    pub changes: Vec<FsChangeDto>,
    pub last_event_id: u64,
    pub overflow: bool,
    pub rescan_required: bool,
    pub source: String,
}

pub struct FsWatchState {
    inner: Mutex<WatchRuntime>,
}

struct WatchRuntime {
    store_path: PathBuf,
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl FsWatchState {
    fn new() -> Self {
        Self {
            inner: Mutex::new(WatchRuntime {
                store_path: default_store_path(),
                stop: None,
                worker: None,
            }),
        }
    }
}

pub fn install(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(FsWatchState::new());
    Ok(())
}

pub fn on_root_selected(app: &AppHandle, root: &Path) {
    let Some(state) = app.try_state::<FsWatchState>() else {
        return;
    };
    let canonical = match canonicalize_existing(root) {
        Ok(path) => path,
        Err(_) => return,
    };
    if !canonical.is_dir() {
        return;
    }
    start_watching(app.clone(), &state, canonical);
}

fn start_watching(app: AppHandle, state: &FsWatchState, root: PathBuf) {
    let mut runtime = state.inner.lock().expect("fs watch lock");
    stop_runtime(&mut runtime);

    let store_path = runtime.store_path.clone();
    let (stop_tx, stop_rx) = mpsc::channel();
    runtime.stop = Some(stop_tx);
    runtime.worker = Some(thread::spawn(move || {
        run_watch_loop(app, root, store_path, stop_rx);
    }));
}

fn stop_runtime(runtime: &mut WatchRuntime) {
    if let Some(stop) = runtime.stop.take() {
        let _ = stop.send(());
    }
    if let Some(worker) = runtime.worker.take() {
        let _ = worker.join();
    }
}

fn run_watch_loop(app: AppHandle, root: PathBuf, store_path: PathBuf, stop_rx: mpsc::Receiver<()>) {
    let root_str = root.to_string_lossy().into_owned();
    let mut store = load_store(&store_path);
    let checkpoint = checkpoint_for(&store, &root_str).cloned();
    let device_uuid = current_device_uuid(&root);
    let current_id = platform_current_event_id();
    let history_ok = platform_history_available();
    let decision = decide_resume(
        checkpoint.as_ref(),
        &root_str,
        device_uuid.as_deref(),
        current_id,
        history_ok,
    );

    let (event_tx, event_rx) = mpsc::channel::<Vec<RawFsEvent>>();
    let session = start_platform_session(&root, since_when_for(&decision), event_tx);

    let mut snapshot = checkpoint
        .as_ref()
        .map(|c| c.snapshot.clone())
        .unwrap_or_default();
    let mut last_event_id = checkpoint.as_ref().map(|c| c.last_event_id).unwrap_or(0);
    if !persist::event_id_is_usable(last_event_id) {
        if let Some(current) = current_id {
            last_event_id = current;
        }
    }

    let mut batcher = EventBatcher::new();
    let mut source = "live".to_string();
    let mut awaiting_history = matches!(decision, ResumeDecision::ReplayHistory { .. });
    let mut force_scan =
        matches!(decision, ResumeDecision::ScanFallback { .. }) || session.is_err();
    let started = Instant::now();

    if session.is_err() {
        force_scan = true;
    }

    if force_scan {
        source = "scan".to_string();
        emit_scan_diff(&app, &root, &snapshot, last_event_id, "scan");
        if let Ok(next) = snapshot_tree(&root) {
            snapshot = next;
        }
        persist_progress(
            &store_path,
            &mut store,
            &root_str,
            last_event_id,
            device_uuid.clone(),
            snapshot.clone(),
        );
        force_scan = false;
    }

    loop {
        if stop_rx.try_recv().is_ok() {
            flush_and_emit(
                &app,
                &root,
                &mut batcher,
                &mut last_event_id,
                &source,
                false,
            );
            if let Ok(next) = snapshot_tree(&root) {
                snapshot = next;
            }
            persist_progress(
                &store_path,
                &mut store,
                &root_str,
                last_event_id,
                device_uuid.clone(),
                snapshot,
            );
            break;
        }

        let timeout = batcher
            .millis_until_flush(now_ms(&started))
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_millis(200));

        match event_rx.recv_timeout(timeout) {
            Ok(events) => {
                ingest_events(
                    &root,
                    events,
                    &mut batcher,
                    &mut awaiting_history,
                    &mut force_scan,
                    &mut source,
                    now_ms(&started),
                );
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                // Stream ended; keep the worker alive until stop so a later
                // root switch can still persist the snapshot.
                thread::sleep(Duration::from_millis(200));
            }
        }

        if force_scan {
            flush_and_emit(&app, &root, &mut batcher, &mut last_event_id, &source, true);
            emit_scan_diff(&app, &root, &snapshot, last_event_id, "scan");
            if let Ok(next) = snapshot_tree(&root) {
                snapshot = next;
            }
            persist_progress(
                &store_path,
                &mut store,
                &root_str,
                last_event_id,
                device_uuid.clone(),
                snapshot.clone(),
            );
            force_scan = false;
            source = "live".to_string();
            awaiting_history = false;
        } else if batcher.should_flush(now_ms(&started)) {
            let overflow = flush_and_emit(
                &app,
                &root,
                &mut batcher,
                &mut last_event_id,
                &source,
                false,
            );
            if overflow {
                emit_scan_diff(&app, &root, &snapshot, last_event_id, "scan");
            }
            if let Ok(next) = snapshot_tree(&root) {
                snapshot = next;
            }
            persist_progress(
                &store_path,
                &mut store,
                &root_str,
                last_event_id,
                device_uuid.clone(),
                snapshot.clone(),
            );
            if !awaiting_history {
                source = "live".to_string();
            }
        }
    }

    stop_platform_session(session);
}

fn since_when_for(decision: &ResumeDecision) -> u64 {
    match decision {
        ResumeDecision::ReplayHistory { since_event_id } => *since_event_id,
        ResumeDecision::ScanFallback { .. } => flags::EVENT_ID_SINCE_NOW,
    }
}

fn ingest_events(
    root: &Path,
    events: Vec<RawFsEvent>,
    batcher: &mut EventBatcher,
    awaiting_history: &mut bool,
    force_scan: &mut bool,
    source: &mut String,
    now_ms: u64,
) {
    let mut hints = Vec::new();
    for event in events {
        batcher.note_event_id(event.event_id, now_ms);
        match classify_flags(event.flags) {
            EventClass::HistoryDone => {
                *awaiting_history = false;
                *source = "live".to_string();
            }
            EventClass::RootChanged | EventClass::MustScan => {
                *force_scan = true;
                batcher.mark_overflow(now_ms);
            }
            EventClass::Ignore => {}
            EventClass::Item => {
                if *awaiting_history {
                    *source = "history".to_string();
                }
                if event.path.as_os_str().is_empty() || !path_is_under_root(root, &event.path) {
                    continue;
                }
                let exists = fs::symlink_metadata(&event.path).is_ok();
                let inode = if exists { inode_of(&event.path) } else { None };
                let renamed = event.flags & FLAG_ITEM_RENAMED != 0;
                hints.push(RenameHint {
                    path: event.path.to_string_lossy().into_owned(),
                    kind: kind_from_item_flags(event.flags, exists),
                    renamed,
                    exists,
                    inode,
                    is_dir: flags::item_is_dir(event.flags)
                        || (event.is_dir && !flags::item_is_file(event.flags)),
                    event_id: event.event_id,
                });
            }
        }
    }

    for change in pair_renames(hints) {
        if path_is_under_root(root, Path::new(&change.path)) {
            batcher.push(change, now_ms);
        }
    }
}

fn flush_and_emit(
    app: &AppHandle,
    root: &Path,
    batcher: &mut EventBatcher,
    last_event_id: &mut u64,
    source: &str,
    rescan_required: bool,
) -> bool {
    let Some(batch) = batcher.flush() else {
        return false;
    };
    if batch.last_event_id > *last_event_id {
        *last_event_id = batch.last_event_id;
    }
    emit_batch(app, root, batch, source, rescan_required)
}

fn emit_batch(
    app: &AppHandle,
    root: &Path,
    batch: FlushedBatch,
    source: &str,
    rescan_required: bool,
) -> bool {
    if batch.changes.is_empty() && !batch.overflow && !rescan_required {
        return false;
    }
    let overflow = batch.overflow;
    let payload = FsWatchBatchDto {
        root: root.to_string_lossy().into_owned(),
        changes: filter_under_root(root, batch.changes)
            .into_iter()
            .map(FsChangeDto::from)
            .collect(),
        last_event_id: batch.last_event_id,
        overflow,
        rescan_required: rescan_required || overflow,
        source: source.to_string(),
    };
    let _ = app.emit(FS_WATCH_EVENT, payload);
    overflow
}

fn emit_scan_diff(
    app: &AppHandle,
    root: &Path,
    previous: &[scan::SnapshotEntry],
    last_event_id: u64,
    source: &str,
) {
    let Ok(current) = snapshot_tree(root) else {
        let payload = FsWatchBatchDto {
            root: root.to_string_lossy().into_owned(),
            changes: Vec::new(),
            last_event_id,
            overflow: true,
            rescan_required: true,
            source: source.to_string(),
        };
        let _ = app.emit(FS_WATCH_EVENT, payload);
        return;
    };

    if previous.is_empty() {
        // First watch of this root: remember the tree, do not flood the UI
        // with a create event for every existing file.
        return;
    }

    let mut changes = diff_snapshots(previous, &current);
    let overflow = changes.len() > DEFAULT_MAX_PATHS;
    if overflow {
        changes.clear();
    }
    if changes.is_empty() && !overflow {
        return;
    }
    let payload = FsWatchBatchDto {
        root: root.to_string_lossy().into_owned(),
        changes: changes.into_iter().map(FsChangeDto::from).collect(),
        last_event_id,
        overflow,
        rescan_required: overflow,
        source: source.to_string(),
    };
    let _ = app.emit(FS_WATCH_EVENT, payload);
}

fn persist_progress(
    store_path: &Path,
    store: &mut persist::WatchStore,
    root: &str,
    last_event_id: u64,
    device_uuid: Option<String>,
    snapshot: Vec<scan::SnapshotEntry>,
) {
    upsert_checkpoint(
        store,
        WatchCheckpoint {
            root: root.to_string(),
            last_event_id,
            device_uuid,
            snapshot,
        },
    );
    let _ = save_store(store_path, store);
}

fn now_ms(started: &Instant) -> u64 {
    started.elapsed().as_millis() as u64
}

fn inode_of(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn current_device_uuid(root: &Path) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        macos::device_uuid_for_root(root)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = root;
        None
    }
}

fn platform_current_event_id() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        macos::current_event_id()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn platform_history_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::history_available()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
fn start_platform_session(
    root: &Path,
    since_when: u64,
    tx: mpsc::Sender<Vec<RawFsEvent>>,
) -> Result<macos::FsEventsSession, String> {
    debug_assert_eq!(
        flags::STREAM_CREATE_FLAGS & flags::CREATE_FLAG_FILE_EVENTS,
        flags::CREATE_FLAG_FILE_EVENTS
    );
    macos::FsEventsSession::start(root.to_path_buf(), since_when, tx)
}

#[cfg(not(target_os = "macos"))]
fn start_platform_session(
    _root: &Path,
    _since_when: u64,
    _tx: mpsc::Sender<Vec<RawFsEvent>>,
) -> Result<(), String> {
    let _ = flags::STREAM_CREATE_FLAGS
        | flags::CREATE_FLAG_FILE_EVENTS
        | flags::CREATE_FLAG_WATCH_ROOT
        | flags::CREATE_FLAG_USE_CF_TYPES
        | flags::CREATE_FLAG_NO_DEFER
        | flags::FLAG_ITEM_IS_FILE
        | flags::FLAG_ITEM_IS_SYMLINK;
    Err("FSEvents is only available on macOS".into())
}

#[cfg(target_os = "macos")]
fn stop_platform_session(session: Result<macos::FsEventsSession, String>) {
    if let Ok(session) = session {
        session.stop();
    }
}

#[cfg(not(target_os = "macos"))]
fn stop_platform_session(session: Result<(), String>) {
    let _ = session;
}

#[cfg(test)]
mod tests {
    use super::*;
    use persist::{event_id_is_usable, ScanReason};
    use tempfile::tempdir;

    #[test]
    fn resume_plan_is_exported_for_event_id_roundtrip() {
        assert!(event_id_is_usable(9));
        assert!(!event_id_is_usable(0));
        let saved = WatchCheckpoint {
            root: "/library".into(),
            last_event_id: 15,
            device_uuid: Some("disk".into()),
            snapshot: Vec::new(),
        };
        assert_eq!(
            decide_resume(Some(&saved), "/library", Some("disk"), Some(20), true),
            ResumeDecision::ReplayHistory { since_event_id: 15 }
        );
        assert_eq!(
            decide_resume(Some(&saved), "/library", Some("disk"), Some(20), false),
            ResumeDecision::ScanFallback {
                reason: ScanReason::HistoryUnavailable
            }
        );
    }

    #[test]
    fn watch_loop_helpers_limit_events_to_the_selected_root() {
        let dir = tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let inside = root.join("a.jpg");
        fs::write(&inside, b"x").unwrap();
        assert!(path_is_under_root(&root, &inside));
        assert!(!path_is_under_root(&root, Path::new("/tmp")));
    }
}
