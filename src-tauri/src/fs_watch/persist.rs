use super::flags::EVENT_ID_SINCE_NOW;
use super::scan::SnapshotEntry;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static STORE_IO_LOCK: Mutex<()> = Mutex::new(());

pub const MAX_STORED_ROOTS: usize = 8;
pub const SNAPSHOT_INTERVAL_MS: u64 = 5 * 60 * 1000;
pub const EVENT_ID_SAVE_INTERVAL_MS: u64 = 3_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatchCheckpoint {
    pub root: String,
    pub last_event_id: u64,
    pub device_uuid: Option<String>,
    #[serde(default)]
    pub snapshot: Vec<SnapshotEntry>,
    /// Distinguishes "never scanned" from "scanned an empty folder".
    #[serde(default)]
    pub snapshot_taken: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatchStore {
    #[serde(default)]
    pub checkpoints: HashMap<String, WatchCheckpoint>,
    #[serde(default)]
    pub last_root: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanReason {
    MissingCheckpoint,
    RootMismatch,
    UnusableEventId,
    DeviceMismatch,
    HistoryUnavailable,
    EventIdAheadOfCurrent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeDecision {
    ReplayHistory { since_event_id: u64 },
    ScanFallback { reason: ScanReason },
}

pub fn event_id_is_usable(id: u64) -> bool {
    id != 0 && id != EVENT_ID_SINCE_NOW
}

/// Decide whether a saved FSEvents ID can replay history, or a folder scan is required.
pub fn decide_resume(
    checkpoint: Option<&WatchCheckpoint>,
    root: &str,
    device_uuid: Option<&str>,
    current_event_id: Option<u64>,
    history_available: bool,
) -> ResumeDecision {
    let Some(checkpoint) = checkpoint else {
        return ResumeDecision::ScanFallback {
            reason: ScanReason::MissingCheckpoint,
        };
    };
    if checkpoint.root != root {
        return ResumeDecision::ScanFallback {
            reason: ScanReason::RootMismatch,
        };
    }
    if !event_id_is_usable(checkpoint.last_event_id) {
        return ResumeDecision::ScanFallback {
            reason: ScanReason::UnusableEventId,
        };
    }
    if !history_available {
        return ResumeDecision::ScanFallback {
            reason: ScanReason::HistoryUnavailable,
        };
    }
    if let (Some(saved), Some(current)) = (checkpoint.device_uuid.as_deref(), device_uuid) {
        if saved != current {
            return ResumeDecision::ScanFallback {
                reason: ScanReason::DeviceMismatch,
            };
        }
    }
    if let Some(current) = current_event_id {
        if event_id_is_usable(current) && checkpoint.last_event_id > current {
            return ResumeDecision::ScanFallback {
                reason: ScanReason::EventIdAheadOfCurrent,
            };
        }
    }
    ResumeDecision::ReplayHistory {
        since_event_id: checkpoint.last_event_id,
    }
}

pub fn default_store_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.tagfilemanager.app")
            .join("fs-watch.json")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir()
            .join("com.tagfilemanager.app")
            .join("fs-watch.json")
    }
}

pub fn load_store(path: &Path) -> WatchStore {
    let Ok(raw) = fs::read_to_string(path) else {
        return WatchStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Compact JSON. Returns `Ok(false)` when the on-disk bytes already match.
#[cfg(test)]
pub fn save_store(path: &Path, store: &WatchStore) -> io::Result<bool> {
    save_store_with_generation(path, store, 0)
}

fn save_store_with_generation(
    path: &Path,
    store: &WatchStore,
    generation: u64,
) -> io::Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let raw = serde_json::to_vec(store).map_err(|err| io::Error::other(err.to_string()))?;
    if let Ok(existing) = fs::read(path) {
        if existing == raw {
            return Ok(false);
        }
    }
    let tmp = tmp_path_for_generation(path, generation);
    fs::write(&tmp, raw)?;
    fs::rename(&tmp, path)?;
    Ok(true)
}

pub fn tmp_path_for_generation(path: &Path, generation: u64) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fs-watch.json".to_string());
    path.with_file_name(format!("{name}.{generation}.tmp"))
}

/// Lock order is always `runtime` → `STORE_IO_LOCK`.
/// `start_watching` holds the runtime mutex, then calls this to bump generation.
/// Workers take only `STORE_IO_LOCK` while saving, never the runtime mutex.
pub fn bump_generation_under_store_lock(generation: &AtomicU64) -> u64 {
    let _guard = STORE_IO_LOCK.lock().expect("fs-watch store lock");
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

/// Reload the store under a process-wide lock, replace only this root, then write.
/// Generation is checked while the lock is held so a stale worker cannot restore
/// an older snapshot of the whole file. Generation bumps also take this lock,
/// so a switch cannot land between the check and the write.
pub fn merge_save_checkpoint(
    path: &Path,
    checkpoint: WatchCheckpoint,
    generation: &AtomicU64,
    my_generation: u64,
) -> io::Result<bool> {
    let _guard = STORE_IO_LOCK.lock().expect("fs-watch store lock");
    if generation.load(Ordering::SeqCst) != my_generation {
        return Ok(false);
    }
    #[cfg(test)]
    pause_after_generation_check(path);
    let mut store = load_store(path);
    upsert_checkpoint(&mut store, checkpoint);
    save_store_with_generation(path, &store, my_generation)
}

#[cfg(test)]
static AFTER_GENERATION_CHECK: Mutex<Option<(PathBuf, std::sync::Arc<std::sync::Barrier>)>> =
    Mutex::new(None);

#[cfg(test)]
fn pause_after_generation_check(path: &Path) {
    let hook = AFTER_GENERATION_CHECK
        .lock()
        .expect("generation check hook")
        .clone();
    if let Some((hook_path, barrier)) = hook {
        if hook_path == path {
            barrier.wait();
            barrier.wait();
        }
    }
}

#[cfg(test)]
pub fn set_after_generation_check_barrier(
    hook: Option<(PathBuf, std::sync::Arc<std::sync::Barrier>)>,
) {
    *AFTER_GENERATION_CHECK
        .lock()
        .expect("generation check hook") = hook;
}

pub fn generation_is_current(generation: &AtomicU64, my_generation: u64) -> bool {
    generation.load(Ordering::SeqCst) == my_generation
}

pub fn checkpoint_for<'a>(store: &'a WatchStore, root: &str) -> Option<&'a WatchCheckpoint> {
    store.checkpoints.get(root)
}

pub fn upsert_checkpoint(store: &mut WatchStore, checkpoint: WatchCheckpoint) {
    store.last_root = Some(checkpoint.root.clone());
    store
        .checkpoints
        .insert(checkpoint.root.clone(), checkpoint);
    evict_extra_roots(store);
}

fn evict_extra_roots(store: &mut WatchStore) {
    while store.checkpoints.len() > MAX_STORED_ROOTS {
        let victim = store
            .checkpoints
            .keys()
            .find(|key| store.last_root.as_ref() != Some(*key))
            .cloned();
        match victim {
            Some(key) => {
                store.checkpoints.remove(&key);
            }
            None => break,
        }
    }
}

/// After a scan fallback the previous FSEvents ID is no longer a valid cursor.
pub fn event_id_after_scan_fallback(current_event_id: Option<u64>) -> u64 {
    current_event_id.unwrap_or(0)
}

pub fn app_support_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("com.tagfilemanager.app")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join("com.tagfilemanager.app")
    }
}

pub fn app_cache_root() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("com.tagfilemanager.app")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join("com.tagfilemanager.app")
    }
}

pub fn is_app_internal_path(path: &Path) -> bool {
    path_is_under(&app_support_dir(), path) || path_is_under(&app_cache_root(), path)
}

fn path_is_under(base: &Path, path: &Path) -> bool {
    path == base || path.starts_with(base)
}

#[derive(Debug, Clone)]
pub struct PersistClock {
    last_snapshot_ms: u64,
    last_event_save_ms: u64,
    event_id_dirty: bool,
}

impl PersistClock {
    pub fn new(now_ms: u64) -> Self {
        Self {
            last_snapshot_ms: now_ms,
            last_event_save_ms: now_ms,
            event_id_dirty: false,
        }
    }

    pub fn mark_event_id_dirty(&mut self) {
        self.event_id_dirty = true;
    }

    pub fn should_save_event_id(&self, now_ms: u64) -> bool {
        self.event_id_dirty
            && now_ms.saturating_sub(self.last_event_save_ms) >= EVENT_ID_SAVE_INTERVAL_MS
    }

    pub fn should_refresh_snapshot(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.last_snapshot_ms) >= SNAPSHOT_INTERVAL_MS
    }

    pub fn note_event_id_saved(&mut self, now_ms: u64) {
        self.event_id_dirty = false;
        self.last_event_save_ms = now_ms;
    }

    pub fn note_snapshot_saved(&mut self, now_ms: u64) {
        self.last_snapshot_ms = now_ms;
        self.note_event_id_saved(now_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn checkpoint(root: &str, id: u64, uuid: Option<&str>) -> WatchCheckpoint {
        WatchCheckpoint {
            root: root.to_string(),
            last_event_id: id,
            device_uuid: uuid.map(str::to_string),
            snapshot: Vec::new(),
            snapshot_taken: false,
        }
    }

    #[test]
    fn usable_saved_id_replays_history() {
        let saved = checkpoint("/photos", 42, Some("dev-a"));
        let decision = decide_resume(Some(&saved), "/photos", Some("dev-a"), Some(100), true);
        assert_eq!(
            decision,
            ResumeDecision::ReplayHistory { since_event_id: 42 }
        );
    }

    #[test]
    fn missing_zero_or_since_now_ids_fall_back_to_scan() {
        assert_eq!(
            decide_resume(None, "/photos", Some("dev-a"), Some(10), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::MissingCheckpoint
            }
        );
        let zero = checkpoint("/photos", 0, Some("dev-a"));
        assert_eq!(
            decide_resume(Some(&zero), "/photos", Some("dev-a"), Some(10), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::UnusableEventId
            }
        );
        let since_now = checkpoint("/photos", EVENT_ID_SINCE_NOW, Some("dev-a"));
        assert_eq!(
            decide_resume(Some(&since_now), "/photos", Some("dev-a"), Some(10), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::UnusableEventId
            }
        );
    }

    #[test]
    fn discarded_history_device_mismatch_and_wrapped_ids_scan() {
        let saved = checkpoint("/photos", 42, Some("dev-a"));
        assert_eq!(
            decide_resume(Some(&saved), "/photos", Some("dev-a"), Some(100), false),
            ResumeDecision::ScanFallback {
                reason: ScanReason::HistoryUnavailable
            }
        );
        assert_eq!(
            decide_resume(Some(&saved), "/photos", Some("dev-b"), Some(100), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::DeviceMismatch
            }
        );
        assert_eq!(
            decide_resume(Some(&saved), "/photos", Some("dev-a"), Some(10), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::EventIdAheadOfCurrent
            }
        );
        assert_eq!(
            decide_resume(Some(&saved), "/other", Some("dev-a"), Some(100), true),
            ResumeDecision::ScanFallback {
                reason: ScanReason::RootMismatch
            }
        );
    }

    #[test]
    fn save_and_reload_last_event_id_for_resume() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        let mut store = WatchStore::default();
        upsert_checkpoint(&mut store, checkpoint("/photos", 77, Some("uuid-1")));
        save_store(&path, &store).unwrap();

        let loaded = load_store(&path);
        let restored = checkpoint_for(&loaded, "/photos").unwrap();
        assert_eq!(restored.last_event_id, 77);
        assert_eq!(loaded.last_root.as_deref(), Some("/photos"));
        assert_eq!(
            decide_resume(Some(restored), "/photos", Some("uuid-1"), Some(90), true),
            ResumeDecision::ReplayHistory { since_event_id: 77 }
        );
    }

    #[test]
    fn scan_fallback_replaces_stale_event_id_with_current() {
        assert_eq!(event_id_after_scan_fallback(Some(90)), 90);
        assert_eq!(event_id_after_scan_fallback(None), 0);
    }

    #[test]
    fn persist_clock_saves_event_id_every_few_seconds_and_snapshot_every_five_minutes() {
        let mut clock = PersistClock::new(0);
        clock.mark_event_id_dirty();
        assert!(!clock.should_save_event_id(1_000));
        assert!(clock.should_save_event_id(EVENT_ID_SAVE_INTERVAL_MS));
        assert!(!clock.should_refresh_snapshot(SNAPSHOT_INTERVAL_MS - 1));
        assert!(clock.should_refresh_snapshot(SNAPSHOT_INTERVAL_MS));
        clock.note_event_id_saved(EVENT_ID_SAVE_INTERVAL_MS);
        assert!(!clock.should_save_event_id(EVENT_ID_SAVE_INTERVAL_MS + 10));
    }

    #[test]
    fn save_store_skips_identical_bytes_and_caps_root_count() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        let mut store = WatchStore::default();
        upsert_checkpoint(&mut store, checkpoint("/photos", 1, None));
        assert!(save_store(&path, &store).unwrap());
        assert!(!save_store(&path, &store).unwrap());
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains('\n'));

        for i in 0..(MAX_STORED_ROOTS + 3) {
            upsert_checkpoint(
                &mut store,
                checkpoint(&format!("/root-{i}"), i as u64 + 2, None),
            );
        }
        assert!(store.checkpoints.len() <= MAX_STORED_ROOTS);
        assert_eq!(
            store.last_root.as_deref(),
            Some(format!("/root-{}", MAX_STORED_ROOTS + 2).as_str())
        );
    }

    #[test]
    fn app_internal_paths_are_recognized() {
        let support = app_support_dir().join("fs-watch.json");
        let cache = app_cache_root().join("thumbnails").join("x.png");
        assert!(is_app_internal_path(&support));
        assert!(is_app_internal_path(&cache));
        assert!(!is_app_internal_path(Path::new("/photos/a.jpg")));
    }

    #[test]
    fn concurrent_workers_keep_other_roots_when_merging_saves() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        let path_a = path.clone();
        let path_b = path.clone();
        // Shared generation so both writes are current; merge must keep both roots.
        let shared = std::sync::Arc::new(AtomicU64::new(2));
        let shared_a = shared.clone();
        let shared_b = shared.clone();
        let t1 = std::thread::spawn(move || {
            merge_save_checkpoint(
                &path_a,
                checkpoint("/photos/a", 11, None),
                shared_a.as_ref(),
                2,
            )
            .unwrap();
        });
        let t2 = std::thread::spawn(move || {
            merge_save_checkpoint(
                &path_b,
                checkpoint("/photos/b", 22, None),
                shared_b.as_ref(),
                2,
            )
            .unwrap();
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let loaded = load_store(&path);
        assert!(checkpoint_for(&loaded, "/photos/a").is_some());
        assert!(checkpoint_for(&loaded, "/photos/b").is_some());
    }

    #[test]
    fn stale_generation_does_not_rewrite_store_from_old_memory() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        let generation = AtomicU64::new(1);
        merge_save_checkpoint(&path, checkpoint("/photos/a", 1, None), &generation, 1).unwrap();
        generation.store(2, Ordering::SeqCst);
        merge_save_checkpoint(&path, checkpoint("/photos/b", 2, None), &generation, 2).unwrap();
        let wrote = merge_save_checkpoint(&path, checkpoint("/photos/a", 99, None), &generation, 1)
            .unwrap();
        assert!(!wrote);
        let loaded = load_store(&path);
        assert_eq!(
            checkpoint_for(&loaded, "/photos/a").unwrap().last_event_id,
            1
        );
        assert_eq!(
            checkpoint_for(&loaded, "/photos/b").unwrap().last_event_id,
            2
        );
        assert_eq!(
            tmp_path_for_generation(&path, 7)
                .file_name()
                .unwrap()
                .to_string_lossy(),
            "fs-watch.json.7.tmp"
        );
    }

    #[test]
    fn generation_bump_cannot_interleave_between_check_and_write() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        let generation = std::sync::Arc::new(AtomicU64::new(1));
        merge_save_checkpoint(
            &path,
            checkpoint("/photos/a", 1, None),
            generation.as_ref(),
            1,
        )
        .unwrap();

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        set_after_generation_check_barrier(Some((path.clone(), barrier.clone())));

        let path_old = path.clone();
        let gen_old = generation.clone();
        let old = std::thread::spawn(move || {
            merge_save_checkpoint(
                &path_old,
                checkpoint("/photos/a", 11, None),
                gen_old.as_ref(),
                1,
            )
            .unwrap();
        });

        barrier.wait();
        let gen_switch = generation.clone();
        let switch =
            std::thread::spawn(move || bump_generation_under_store_lock(gen_switch.as_ref()));
        // The switch must wait until the in-flight save releases STORE_IO_LOCK.
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(generation.load(Ordering::SeqCst), 1);
        barrier.wait();
        old.join().unwrap();
        let new_generation = switch.join().unwrap();
        assert_eq!(new_generation, 2);
        set_after_generation_check_barrier(None);

        merge_save_checkpoint(
            &path,
            checkpoint("/photos/b", 22, None),
            generation.as_ref(),
            2,
        )
        .unwrap();
        let rolled = merge_save_checkpoint(
            &path,
            checkpoint("/photos/a", 99, None),
            generation.as_ref(),
            1,
        )
        .unwrap();
        assert!(!rolled);

        let loaded = load_store(&path);
        assert_eq!(
            checkpoint_for(&loaded, "/photos/a").unwrap().last_event_id,
            11
        );
        assert_eq!(
            checkpoint_for(&loaded, "/photos/b").unwrap().last_event_id,
            22
        );

        // A→B→A: a later generation for A must keep the newer A checkpoint.
        let gen_a2 = bump_generation_under_store_lock(generation.as_ref());
        merge_save_checkpoint(
            &path,
            checkpoint("/photos/a", 33, None),
            generation.as_ref(),
            gen_a2,
        )
        .unwrap();
        let stale = merge_save_checkpoint(
            &path,
            checkpoint("/photos/a", 11, None),
            generation.as_ref(),
            1,
        )
        .unwrap();
        assert!(!stale);
        assert_eq!(
            checkpoint_for(&load_store(&path), "/photos/a")
                .unwrap()
                .last_event_id,
            33
        );
    }

    #[test]
    fn generation_gate_blocks_old_emit_across_a_b_a_switches() {
        let generation = AtomicU64::new(1);
        assert!(generation_is_current(&generation, 1));
        generation.store(2, Ordering::SeqCst);
        assert!(!generation_is_current(&generation, 1));
        generation.store(3, Ordering::SeqCst);
        assert!(!generation_is_current(&generation, 1));
        assert!(!generation_is_current(&generation, 2));
        assert!(generation_is_current(&generation, 3));
    }

    #[test]
    fn corrupt_store_is_treated_as_missing_history() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("fs-watch.json");
        fs::write(&path, b"{not-json").unwrap();
        let loaded = load_store(&path);
        assert!(loaded.checkpoints.is_empty());
        assert_eq!(
            decide_resume(
                checkpoint_for(&loaded, "/photos"),
                "/photos",
                None,
                None,
                true
            ),
            ResumeDecision::ScanFallback {
                reason: ScanReason::MissingCheckpoint
            }
        );
    }
}
