use super::flags::EVENT_ID_SINCE_NOW;
use super::scan::SnapshotEntry;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatchCheckpoint {
    pub root: String,
    pub last_event_id: u64,
    pub device_uuid: Option<String>,
    #[serde(default)]
    pub snapshot: Vec<SnapshotEntry>,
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

pub fn save_store(path: &Path, store: &WatchStore) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_vec_pretty(store).map_err(|err| io::Error::other(err.to_string()))?;
    fs::write(&tmp, raw)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn checkpoint_for<'a>(store: &'a WatchStore, root: &str) -> Option<&'a WatchCheckpoint> {
    store.checkpoints.get(root)
}

pub fn upsert_checkpoint(store: &mut WatchStore, checkpoint: WatchCheckpoint) {
    store.last_root = Some(checkpoint.root.clone());
    store
        .checkpoints
        .insert(checkpoint.root.clone(), checkpoint);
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
