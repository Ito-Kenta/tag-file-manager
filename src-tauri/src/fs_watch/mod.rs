mod batch;
mod flags;
#[cfg(target_os = "macos")]
mod macos;
pub(crate) mod persist;
mod scan;
mod sync;

use crate::folder::canonicalize_existing;
use batch::{
    kind_from_item_flags, EventBatcher, FlushedBatch, FsChangeDto, PendingChange, RenameHint,
    DEFAULT_MAX_PATHS,
};
use flags::{classify_flags, EventClass, FLAG_ITEM_RENAMED};
use persist::{
    checkpoint_for, decide_resume, default_store_path, event_id_after_scan_fallback,
    generation_is_current, is_app_internal_path, load_store, merge_save_checkpoint, PersistClock,
    ResumeDecision, WatchCheckpoint,
};
use scan::{
    diff_snapshots, filter_ignored_changes, filter_under_root, path_is_under_root, snapshot_tree,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_QUEUE_CAP: usize = 128;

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
    pub generation: u64,
}

pub struct FsWatchState {
    inner: Mutex<WatchRuntime>,
}

struct WatchRuntime {
    store_path: PathBuf,
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
    generation: Arc<AtomicU64>,
}

impl FsWatchState {
    fn new() -> Self {
        Self {
            inner: Mutex::new(WatchRuntime {
                store_path: default_store_path(),
                stop: None,
                worker: None,
                generation: Arc::new(AtomicU64::new(0)),
            }),
        }
    }
}

pub fn install(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    app.manage(FsWatchState::new());
    Ok(())
}

pub fn current_generation(app: &AppHandle) -> u64 {
    app.try_state::<FsWatchState>()
        .map(|state| {
            state
                .inner
                .lock()
                .expect("fs watch lock")
                .generation
                .load(Ordering::SeqCst)
        })
        .unwrap_or(0)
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
    crate::ignore::set_watch_root(Some(canonical.clone()));
    start_watching(app.clone(), &state, canonical);
}

fn start_watching(app: AppHandle, state: &FsWatchState, root: PathBuf) {
    let mut runtime = state.inner.lock().expect("fs watch lock");
    stop_runtime(&mut runtime);

    let store_path = runtime.store_path.clone();
    let generation = runtime.generation.clone();
    // Generation bumps do not take STORE_IO_LOCK, so a root switch never waits
    // for an in-flight save. Saves take STORE_IO_LOCK and then re-check generation.
    let my_generation = generation.fetch_add(1, Ordering::SeqCst) + 1;
    let (stop_tx, stop_rx) = mpsc::channel();
    runtime.stop = Some(stop_tx);
    runtime.worker = Some(thread::spawn(move || {
        run_watch_loop(app, root, store_path, stop_rx, generation, my_generation);
    }));
}

/// Ask the previous watcher to stop and return immediately. Joining would
/// stall the UI thread for as long as the old worker takes to exit.
fn stop_runtime(runtime: &mut WatchRuntime) {
    if let Some(stop) = runtime.stop.take() {
        let _ = stop.send(());
    }
    let _ = runtime.worker.take();
}

fn run_watch_loop(
    app: AppHandle,
    root: PathBuf,
    store_path: PathBuf,
    stop_rx: mpsc::Receiver<()>,
    generation: Arc<AtomicU64>,
    my_generation: u64,
) {
    let root_str = root.to_string_lossy().into_owned();
    let store = load_store(&store_path);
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

    let (event_tx, event_rx) = mpsc::sync_channel::<Vec<RawFsEvent>>(EVENT_QUEUE_CAP);
    let queue_overflow = Arc::new(AtomicBool::new(false));
    let session = start_platform_session(
        &root,
        since_when_for(&decision),
        event_tx,
        queue_overflow.clone(),
    );

    let mut snapshot = checkpoint
        .as_ref()
        .map(|c| c.snapshot.clone())
        .unwrap_or_default();
    let mut snapshot_taken = checkpoint
        .as_ref()
        .map(|c| c.snapshot_taken)
        .unwrap_or(false);
    let mut last_event_id = checkpoint.as_ref().map(|c| c.last_event_id).unwrap_or(0);
    let scan_fallback = matches!(decision, ResumeDecision::ScanFallback { .. }) || session.is_err();
    if scan_fallback {
        last_event_id = event_id_after_scan_fallback(current_id);
    } else if !persist::event_id_is_usable(last_event_id) {
        if let Some(current) = current_id {
            last_event_id = current;
        }
    }

    let mut batcher = EventBatcher::new();
    let mut source = "live".to_string();
    let mut awaiting_history = matches!(decision, ResumeDecision::ReplayHistory { .. });
    let mut force_scan = scan_fallback;
    let started = Instant::now();
    let mut persist_clock = PersistClock::new(0);

    if force_scan {
        source = "scan".to_string();
        emit_scan_diff(
            &app,
            &root,
            &snapshot,
            snapshot_taken,
            last_event_id,
            "scan",
            EmitGuard {
                generation: generation.as_ref(),
                my_generation,
            },
        );
        if let Ok(next) = snapshot_tree(&root) {
            snapshot = next;
            snapshot_taken = true;
        }
        persist_checkpoint(PersistRequest {
            store_path: &store_path,
            root: &root_str,
            last_event_id,
            device_uuid: device_uuid.clone(),
            snapshot: snapshot.clone(),
            snapshot_taken,
            generation: generation.as_ref(),
            my_generation,
        });
        persist_clock.note_snapshot_saved(now_ms(&started));
        force_scan = false;
    } else if !snapshot_taken {
        if let Ok(next) = snapshot_tree(&root) {
            snapshot = next;
            snapshot_taken = true;
        }
        persist_checkpoint(PersistRequest {
            store_path: &store_path,
            root: &root_str,
            last_event_id,
            device_uuid: device_uuid.clone(),
            snapshot: snapshot.clone(),
            snapshot_taken,
            generation: generation.as_ref(),
            my_generation,
        });
        persist_clock.note_snapshot_saved(now_ms(&started));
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
                EmitGuard {
                    generation: generation.as_ref(),
                    my_generation,
                },
            );
            persist_checkpoint(PersistRequest {
                store_path: &store_path,
                root: &root_str,
                last_event_id,
                device_uuid: device_uuid.clone(),
                snapshot,
                snapshot_taken,
                generation: generation.as_ref(),
                my_generation,
            });
            break;
        }

        if queue_overflow.swap(false, Ordering::SeqCst) {
            force_scan = true;
            batcher.mark_overflow(now_ms(&started));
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
                thread::sleep(Duration::from_millis(200));
            }
        }

        let now = now_ms(&started);
        if force_scan {
            flush_and_emit(
                &app,
                &root,
                &mut batcher,
                &mut last_event_id,
                &source,
                true,
                EmitGuard {
                    generation: generation.as_ref(),
                    my_generation,
                },
            );
            emit_scan_diff(
                &app,
                &root,
                &snapshot,
                snapshot_taken,
                last_event_id,
                "scan",
                EmitGuard {
                    generation: generation.as_ref(),
                    my_generation,
                },
            );
            if let Ok(next) = snapshot_tree(&root) {
                snapshot = next;
                snapshot_taken = true;
            }
            persist_checkpoint(PersistRequest {
                store_path: &store_path,
                root: &root_str,
                last_event_id,
                device_uuid: device_uuid.clone(),
                snapshot: snapshot.clone(),
                snapshot_taken,
                generation: generation.as_ref(),
                my_generation,
            });
            persist_clock.note_snapshot_saved(now);
            force_scan = false;
            source = "live".to_string();
            awaiting_history = false;
        } else if batcher.should_flush(now) {
            let overflow = flush_and_emit(
                &app,
                &root,
                &mut batcher,
                &mut last_event_id,
                &source,
                false,
                EmitGuard {
                    generation: generation.as_ref(),
                    my_generation,
                },
            );
            persist_clock.mark_event_id_dirty();
            if overflow {
                force_scan = true;
            } else if persist_clock.should_refresh_snapshot(now) {
                if let Ok(next) = snapshot_tree(&root) {
                    snapshot = next;
                    snapshot_taken = true;
                }
                persist_checkpoint(PersistRequest {
                    store_path: &store_path,
                    root: &root_str,
                    last_event_id,
                    device_uuid: device_uuid.clone(),
                    snapshot: snapshot.clone(),
                    snapshot_taken,
                    generation: generation.as_ref(),
                    my_generation,
                });
                persist_clock.note_snapshot_saved(now);
            } else if persist_clock.should_save_event_id(now) {
                persist_checkpoint(PersistRequest {
                    store_path: &store_path,
                    root: &root_str,
                    last_event_id,
                    device_uuid: device_uuid.clone(),
                    snapshot: snapshot.clone(),
                    snapshot_taken,
                    generation: generation.as_ref(),
                    my_generation,
                });
                persist_clock.note_event_id_saved(now);
            }
            if !awaiting_history {
                source = "live".to_string();
            }
        } else if persist_clock.should_save_event_id(now) {
            persist_checkpoint(PersistRequest {
                store_path: &store_path,
                root: &root_str,
                last_event_id,
                device_uuid: device_uuid.clone(),
                snapshot: snapshot.clone(),
                snapshot_taken,
                generation: generation.as_ref(),
                my_generation,
            });
            persist_clock.note_event_id_saved(now);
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
    let mut coalesced: BTreeMap<PathBuf, RawFsEvent> = BTreeMap::new();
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
                if event.path.as_os_str().is_empty()
                    || !path_is_under_root(root, &event.path)
                    || is_app_internal_path(&event.path)
                {
                    continue;
                }
                coalesced.insert(event.path.clone(), event);
            }
        }
    }

    for event in coalesced.into_values() {
        let renamed = event.flags & FLAG_ITEM_RENAMED != 0;
        let (exists, inode) = if renamed {
            stat_for_rename(&event.path)
        } else {
            (event.flags & flags::FLAG_ITEM_REMOVED == 0, None)
        };
        let hint = RenameHint {
            path: event.path.to_string_lossy().into_owned(),
            kind: kind_from_item_flags(event.flags, exists),
            renamed,
            exists,
            inode,
            is_dir: flags::item_is_dir(event.flags)
                || (event.is_dir && !flags::item_is_file(event.flags)),
            event_id: event.event_id,
        };
        if renamed {
            batcher.push_rename(hint, now_ms);
        } else {
            batcher.push(
                PendingChange {
                    path: hint.path,
                    kind: hint.kind,
                    from_path: None,
                    inode: hint.inode,
                    is_dir: hint.is_dir,
                    event_id: hint.event_id,
                },
                now_ms,
            );
        }
    }
}

fn stat_for_rename(path: &Path) -> (bool, Option<u64>) {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                (true, Some(meta.ino()))
            }
            #[cfg(not(unix))]
            {
                let _ = meta;
                (true, None)
            }
        }
        Err(_) => (false, None),
    }
}

#[cfg(test)]
pub fn try_enqueue_events(
    tx: &SyncSender<Vec<RawFsEvent>>,
    overflow: &AtomicBool,
    batch: Vec<RawFsEvent>,
) -> bool {
    match tx.try_send(batch) {
        Ok(()) => true,
        Err(_) => {
            overflow.store(true, Ordering::SeqCst);
            false
        }
    }
}

struct EmitGuard<'a> {
    generation: &'a AtomicU64,
    my_generation: u64,
}

fn flush_and_emit(
    app: &AppHandle,
    root: &Path,
    batcher: &mut EventBatcher,
    last_event_id: &mut u64,
    source: &str,
    rescan_required: bool,
    guard: EmitGuard<'_>,
) -> bool {
    let Some(batch) = batcher.flush() else {
        return false;
    };
    if batch.last_event_id > *last_event_id {
        *last_event_id = batch.last_event_id;
    }
    emit_batch(app, root, batch, source, rescan_required, guard)
}

fn emit_batch(
    app: &AppHandle,
    root: &Path,
    batch: FlushedBatch,
    source: &str,
    rescan_required: bool,
    guard: EmitGuard<'_>,
) -> bool {
    if batch.changes.is_empty() && !batch.overflow && !rescan_required {
        return false;
    }
    if !generation_is_current(guard.generation, guard.my_generation) {
        return false;
    }
    let overflow = batch.overflow;
    let payload = FsWatchBatchDto {
        root: root.to_string_lossy().into_owned(),
        changes: filter_ignored_changes(root, filter_under_root(root, batch.changes))
            .into_iter()
            .map(FsChangeDto::from)
            .collect(),
        last_event_id: batch.last_event_id,
        overflow,
        rescan_required: rescan_required || overflow,
        source: source.to_string(),
        generation: guard.my_generation,
    };
    if !generation_is_current(guard.generation, guard.my_generation) {
        return false;
    }
    let _ = app.emit(FS_WATCH_EVENT, payload.clone());
    sync::schedule_watch_sync(app, &payload);
    overflow
}

pub fn should_emit_scan_diff(snapshot_taken: bool) -> bool {
    snapshot_taken
}

fn emit_scan_diff(
    app: &AppHandle,
    root: &Path,
    previous: &[scan::SnapshotEntry],
    snapshot_taken: bool,
    last_event_id: u64,
    source: &str,
    guard: EmitGuard<'_>,
) {
    let Ok(current) = snapshot_tree(root) else {
        if !generation_is_current(guard.generation, guard.my_generation) {
            return;
        }
        let payload = FsWatchBatchDto {
            root: root.to_string_lossy().into_owned(),
            changes: Vec::new(),
            last_event_id,
            overflow: true,
            rescan_required: true,
            source: source.to_string(),
            generation: guard.my_generation,
        };
        if generation_is_current(guard.generation, guard.my_generation) {
            let _ = app.emit(FS_WATCH_EVENT, payload.clone());
            sync::schedule_watch_sync(app, &payload);
        }
        return;
    };

    if !should_emit_scan_diff(snapshot_taken) {
        // First watch of this root, including an empty folder: remember the
        // tree and do not flood the UI with a create for every existing file.
        return;
    }

    let mut changes = filter_ignored_changes(root, diff_snapshots(previous, &current));
    let overflow = changes.len() > DEFAULT_MAX_PATHS;
    if overflow {
        changes.clear();
    }
    if changes.is_empty() && !overflow {
        return;
    }
    if !generation_is_current(guard.generation, guard.my_generation) {
        return;
    }
    let payload = FsWatchBatchDto {
        root: root.to_string_lossy().into_owned(),
        changes: changes.into_iter().map(FsChangeDto::from).collect(),
        last_event_id,
        overflow,
        rescan_required: overflow,
        source: source.to_string(),
        generation: guard.my_generation,
    };
    if !generation_is_current(guard.generation, guard.my_generation) {
        return;
    }
    let _ = app.emit(FS_WATCH_EVENT, payload.clone());
    sync::schedule_watch_sync(app, &payload);
}

struct PersistRequest<'a> {
    store_path: &'a Path,
    root: &'a str,
    last_event_id: u64,
    device_uuid: Option<String>,
    snapshot: Vec<scan::SnapshotEntry>,
    snapshot_taken: bool,
    generation: &'a AtomicU64,
    my_generation: u64,
}

fn persist_checkpoint(req: PersistRequest<'_>) {
    let _ = merge_save_checkpoint(
        req.store_path,
        WatchCheckpoint {
            root: req.root.to_string(),
            last_event_id: req.last_event_id,
            device_uuid: req.device_uuid,
            snapshot: req.snapshot,
            snapshot_taken: req.snapshot_taken,
        },
        req.generation,
        req.my_generation,
    );
}

fn now_ms(started: &Instant) -> u64 {
    started.elapsed().as_millis() as u64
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
    tx: SyncSender<Vec<RawFsEvent>>,
    overflow: Arc<AtomicBool>,
) -> Result<macos::FsEventsSession, String> {
    debug_assert_eq!(
        flags::STREAM_CREATE_FLAGS & flags::CREATE_FLAG_FILE_EVENTS,
        flags::CREATE_FLAG_FILE_EVENTS
    );
    macos::FsEventsSession::start(root.to_path_buf(), since_when, tx, overflow)
}

#[cfg(not(target_os = "macos"))]
fn start_platform_session(
    _root: &Path,
    _since_when: u64,
    _tx: SyncSender<Vec<RawFsEvent>>,
    _overflow: Arc<AtomicBool>,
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
            snapshot_taken: true,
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

    #[test]
    fn root_switch_does_not_join_the_previous_worker() {
        let mut runtime = WatchRuntime {
            store_path: default_store_path(),
            stop: None,
            worker: None,
            generation: Arc::new(AtomicU64::new(0)),
        };
        let (stop_tx, stop_rx) = mpsc::channel();
        runtime.stop = Some(stop_tx);
        runtime.worker = Some(thread::spawn(move || {
            let _ = stop_rx.recv();
            thread::sleep(Duration::from_secs(2));
        }));
        let started = Instant::now();
        stop_runtime(&mut runtime);
        assert!(started.elapsed() < Duration::from_millis(300));
    }

    #[test]
    fn empty_folder_first_watch_is_not_treated_as_already_scanned() {
        assert!(!should_emit_scan_diff(false));
        assert!(should_emit_scan_diff(true));
    }

    #[test]
    fn bounded_event_queue_overflows_instead_of_growing() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let overflow = AtomicBool::new(false);
        assert!(try_enqueue_events(&tx, &overflow, Vec::new()));
        assert!(!try_enqueue_events(&tx, &overflow, Vec::new()));
        assert!(overflow.load(Ordering::SeqCst));
    }

    #[test]
    fn stale_generation_cannot_emit_after_root_switch() {
        let generation = AtomicU64::new(1);
        assert!(generation_is_current(&generation, 1));
        generation.store(2, Ordering::SeqCst);
        assert!(!generation_is_current(&generation, 1));
        generation.store(3, Ordering::SeqCst);
        assert!(!generation_is_current(&generation, 1));
        assert!(generation_is_current(&generation, 3));
        let payload = FsWatchBatchDto {
            root: "/photos/a".into(),
            changes: Vec::new(),
            last_event_id: 1,
            overflow: false,
            rescan_required: false,
            source: "live".into(),
            generation: 3,
        };
        assert_eq!(payload.generation, 3);
    }

    #[test]
    fn app_internal_events_are_excluded_from_watch_paths() {
        let internal = persist::app_support_dir().join("fs-watch.json");
        assert!(is_app_internal_path(&internal));
        assert!(!is_app_internal_path(Path::new("/photos/a.jpg")));
    }

    #[test]
    fn rename_to_ignored_name_pairs_before_ignore_and_keeps_metadata() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = crate::metadata::MetadataStore::open(&db_path).unwrap();
        let original = dir.path().join("photo.jpg");
        fs::write(&original, b"photo").unwrap();
        store
            .set_metadata(
                &original,
                vec!["残す".into()],
                Some("note".into()),
                Some(5),
                None,
            )
            .unwrap();
        let row_id = {
            let db = crate::meta_db::MetaDb::open(&db_path).unwrap();
            let stored = crate::metadata::normalize_watch_path(&original);
            db.find_by_path(&stored.to_string_lossy())
                .unwrap()
                .unwrap()
                .id
        };

        let settings_dir = tempdir().unwrap();
        let _guard = crate::ignore::IgnoreTestGuard::install(
            settings_dir.path().join("ignore-patterns.json"),
            &crate::ignore::default_patterns(),
            Some(dir.path()),
        );

        let ignored = dir.path().join("photo.tmp");
        fs::rename(&original, &ignored).unwrap();

        let mut batcher = EventBatcher::new();
        let mut awaiting_history = false;
        let mut force_scan = false;
        let mut source = "live".to_string();
        ingest_events(
            dir.path(),
            vec![
                RawFsEvent {
                    path: original.clone(),
                    flags: flags::FLAG_ITEM_RENAMED | flags::FLAG_ITEM_IS_FILE,
                    event_id: 11,
                    is_dir: false,
                },
                RawFsEvent {
                    path: ignored.clone(),
                    flags: flags::FLAG_ITEM_RENAMED | flags::FLAG_ITEM_IS_FILE,
                    event_id: 12,
                    is_dir: false,
                },
            ],
            &mut batcher,
            &mut awaiting_history,
            &mut force_scan,
            &mut source,
            0,
        );
        let flushed = batcher.flush().expect("rename batch");
        assert!(
            flushed
                .changes
                .iter()
                .any(|change| change.path.ends_with("photo.tmp")),
            "ignored rename destination must survive until pairing: {:?}",
            flushed.changes
        );

        let visible = filter_ignored_changes(dir.path(), flushed.changes);
        assert!(!visible
            .iter()
            .any(|change| change.path.ends_with("photo.tmp")));
        sync::apply_watch_batch(
            &store,
            &sync::WatchSyncBatch {
                root: dir.path().to_string_lossy().into_owned(),
                changes: visible.into_iter().map(FsChangeDto::from).collect(),
                overflow: false,
                rescan_required: false,
                generation: 1,
            },
        )
        .unwrap();

        let db = crate::meta_db::MetaDb::open(&db_path).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 0);
        let record = db.find_by_id_for_test(row_id).unwrap().unwrap();
        assert!(record.last_path.is_some());
        let stored = db.load_metadata_for_test(row_id).unwrap();
        assert_eq!(stored.tags, vec!["残す".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("note"));
        assert_eq!(stored.rating, Some(5));
    }
}
