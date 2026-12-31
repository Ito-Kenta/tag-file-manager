use super::scan::{path_is_under_root, snapshot_tree};
use super::{FsChangeDto, FsChangeKind, FsWatchBatchDto};
use crate::metadata::{MetadataRuntime, MetadataStore};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// Shared contract with the inspector card. Payload is `string[]`.
pub const METADATA_CHANGED_EVENT: &str = "metadata-changed";

const WORKER_IDLE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct WatchSyncBatch {
    pub root: String,
    pub changes: Vec<FsChangeDto>,
    pub overflow: bool,
    pub rescan_required: bool,
    pub generation: u64,
}

impl From<&FsWatchBatchDto> for WatchSyncBatch {
    fn from(value: &FsWatchBatchDto) -> Self {
        Self {
            root: value.root.clone(),
            changes: value.changes.clone(),
            overflow: value.overflow,
            rescan_required: value.rescan_required,
            generation: value.generation,
        }
    }
}

struct QueuedBatch {
    app: AppHandle,
    batch: WatchSyncBatch,
}

static WORKER: OnceLock<Mutex<Option<Sender<QueuedBatch>>>> = OnceLock::new();

/// Queue metadata work off the FSEvents / watch thread. The watch loop must
/// not wait for fingerprinting or SQLite writes.
pub fn schedule_watch_sync(app: &AppHandle, payload: &FsWatchBatchDto) {
    let sender = worker_sender();
    let _ = sender.send(QueuedBatch {
        app: app.clone(),
        batch: WatchSyncBatch::from(payload),
    });
}

fn worker_sender() -> Sender<QueuedBatch> {
    let slot = WORKER.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().expect("watch sync worker lock");
    if let Some(sender) = guard.as_ref() {
        return sender.clone();
    }
    let (tx, rx) = mpsc::channel::<QueuedBatch>();
    thread::Builder::new()
        .name("metadata-watch-sync".into())
        .spawn(move || run_worker(rx))
        .expect("spawn metadata watch sync worker");
    *guard = Some(tx.clone());
    tx
}

fn run_worker(rx: mpsc::Receiver<QueuedBatch>) {
    loop {
        let first = match rx.recv() {
            Ok(item) => item,
            Err(_) => break,
        };
        let mut pending = vec![first];
        loop {
            match rx.recv_timeout(WORKER_IDLE) {
                Ok(item) => pending.push(item),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        process_queued(pending);
    }
}

fn process_queued(pending: Vec<QueuedBatch>) {
    let Some(last) = pending.last() else {
        return;
    };
    let app = last.app.clone();
    let current_generation = super::current_generation(&app);
    let merged = coalesce_batches(
        pending
            .into_iter()
            .filter(|item| item.batch.generation >= current_generation)
            .map(|item| item.batch)
            .collect(),
    );
    if merged.is_empty() {
        return;
    }
    let Some(runtime) = app.try_state::<MetadataRuntime>() else {
        return;
    };
    let Ok(store) = runtime.store() else {
        return;
    };
    for batch in merged {
        if batch.generation < super::current_generation(&app) {
            continue;
        }
        let Ok(changed) = apply_watch_batch(&store, &batch) else {
            continue;
        };
        emit_metadata_changed(&app, &changed);
    }
}

pub fn coalesce_batches(batches: Vec<WatchSyncBatch>) -> Vec<WatchSyncBatch> {
    if batches.is_empty() {
        return Vec::new();
    }
    let mut by_root: HashMap<String, WatchSyncBatch> = HashMap::new();
    for batch in batches {
        by_root
            .entry(batch.root.clone())
            .and_modify(|current| {
                if batch.generation > current.generation {
                    current.generation = batch.generation;
                }
                current.overflow |= batch.overflow;
                current.rescan_required |= batch.rescan_required;
                if current.overflow || current.rescan_required {
                    current.changes.clear();
                } else {
                    current.changes.extend(batch.changes.clone());
                }
            })
            .or_insert(batch);
    }
    by_root.into_values().collect()
}

pub fn apply_watch_batch(
    store: &MetadataStore,
    batch: &WatchSyncBatch,
) -> Result<Vec<String>, crate::error::AppError> {
    if batch.overflow || (batch.rescan_required && batch.changes.is_empty()) {
        return reconcile_root(store, &batch.root);
    }

    let mut changed = BTreeSet::new();
    let mut ordered = batch.changes.clone();
    ordered.sort_by_key(|change| match change.kind {
        FsChangeKind::Moved => 0,
        FsChangeKind::Created => 1,
        FsChangeKind::Modified => 2,
        FsChangeKind::Removed => 3,
    });

    let ignored_inodes = ignored_file_inodes(Path::new(&batch.root));
    for change in ordered {
        if change.kind == FsChangeKind::Removed
            && removed_inode_lives_at_ignored_path(store, &batch.root, &change, &ignored_inodes)?
        {
            continue;
        }
        if change_targets_ignored_path(&batch.root, &change) {
            continue;
        }
        for path in apply_change(store, &change)? {
            changed.insert(path);
        }
    }
    Ok(changed.into_iter().collect())
}

fn change_targets_ignored_path(root: &str, change: &FsChangeDto) -> bool {
    let root = Path::new(root);
    if crate::ignore::is_ignored(root, Path::new(&change.path), change.is_dir) {
        return true;
    }
    change
        .from_path
        .as_deref()
        .is_some_and(|from| crate::ignore::is_ignored(root, Path::new(from), change.is_dir))
}

fn apply_change(
    store: &MetadataStore,
    change: &FsChangeDto,
) -> Result<Vec<String>, crate::error::AppError> {
    match change.kind {
        FsChangeKind::Moved => {
            let mut changed = Vec::new();
            if change.is_dir {
                changed.extend(store.follow_tree(Path::new(&change.path))?);
                if let Some(from) = change.from_path.as_deref() {
                    changed.extend(store.mark_absent_path(from, true)?);
                }
            } else {
                changed.extend(store.follow_existing_at(Path::new(&change.path))?);
                if let Some(from) = change.from_path.as_deref() {
                    changed.extend(store.mark_absent_path(from, false)?);
                }
            }
            Ok(changed)
        }
        FsChangeKind::Created => {
            if change.is_dir {
                store.follow_tree(Path::new(&change.path))
            } else {
                store.follow_existing_at(Path::new(&change.path))
            }
        }
        FsChangeKind::Modified => {
            if change.is_dir {
                Ok(Vec::new())
            } else {
                store.follow_existing_at(Path::new(&change.path))
            }
        }
        FsChangeKind::Removed => store.mark_absent_path(&change.path, change.is_dir),
    }
}

fn reconcile_root(
    store: &MetadataStore,
    root: &str,
) -> Result<Vec<String>, crate::error::AppError> {
    let root_path = crate::metadata::normalize_watch_path(Path::new(root));
    let snapshot = snapshot_tree(&root_path).unwrap_or_default();
    let existing: BTreeSet<String> = snapshot.iter().map(|entry| entry.path.clone()).collect();
    let bound = store.bound_under(&root_path.to_string_lossy())?;
    let snapshot_by_path: std::collections::HashMap<&str, &super::scan::SnapshotEntry> = snapshot
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let mut changed = BTreeSet::new();
    let mut missing_file_ids = BTreeSet::new();
    let ignored_inodes = ignored_file_inodes(&root_path);

    for row in &bound {
        let Some(last_path) = row.last_path.as_deref() else {
            continue;
        };
        // Ignored files stay bound: do not fingerprint them and do not mark
        // them missing just because the current ignore list hides them.
        if crate::ignore::is_ignored(&root_path, Path::new(last_path), false) {
            continue;
        }
        if existing.contains(last_path) || Path::new(last_path).symlink_metadata().is_ok() {
            if snapshot_by_path.get(last_path).is_some_and(|entry| {
                snapshot_identity_matches(row, entry)
                    && crate::fingerprint::volume_id_is_stable_for_path(Path::new(last_path))
            }) {
                continue;
            }
            for path in store.follow_existing_at(Path::new(last_path))? {
                changed.insert(path);
            }
            continue;
        }
        // The visible path is gone, but the same inode may now sit at an
        // ignored name such as photo.tmp. Keep the binding in that case.
        if row
            .file_id
            .is_some_and(|file_id| ignored_inodes.contains_key(&file_id))
        {
            continue;
        }
        if let Some(file_id) = row.file_id {
            missing_file_ids.insert(file_id);
        }
        for path in store.mark_absent_path(last_path, false)? {
            changed.insert(path);
        }
    }

    if !missing_file_ids.is_empty() {
        for entry in snapshot {
            if entry.is_dir {
                continue;
            }
            let Some(inode) = entry.inode else {
                continue;
            };
            if !missing_file_ids.contains(&inode) {
                continue;
            }
            if !path_is_under_root(&root_path, Path::new(&entry.path)) {
                continue;
            }
            if crate::ignore::is_ignored(&root_path, Path::new(&entry.path), entry.is_dir) {
                continue;
            }
            for path in store.follow_existing_at(Path::new(&entry.path))? {
                changed.insert(path);
            }
        }
    }

    Ok(changed.into_iter().collect())
}

/// Collect inodes of ignored files without descending into ignored directories.
fn ignored_file_inodes(root: &Path) -> HashMap<u64, PathBuf> {
    let mut found = HashMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let reader = match fs::read_dir(&dir) {
            Ok(reader) => reader,
            Err(_) => continue,
        };
        for item in reader.flatten() {
            let path = item.path();
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            let is_symlink = meta.file_type().is_symlink();
            let is_dir = meta.is_dir();
            if crate::ignore::is_ignored(root, &path, is_dir) {
                if !is_dir {
                    if let Some(inode) = metadata_inode(&meta) {
                        found.insert(inode, path);
                    }
                }
                continue;
            }
            if is_dir && !is_symlink {
                stack.push(path);
            }
        }
    }
    found
}

fn metadata_inode(meta: &fs::Metadata) -> Option<u64> {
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

fn removed_inode_lives_at_ignored_path(
    store: &MetadataStore,
    root: &str,
    change: &FsChangeDto,
    ignored_inodes: &HashMap<u64, PathBuf>,
) -> Result<bool, crate::error::AppError> {
    if Path::new(&change.path).symlink_metadata().is_ok() {
        return Ok(false);
    }
    let inode = match change.inode {
        Some(inode) => Some(inode),
        None => store.bound_at(&change.path)?.and_then(|row| row.file_id),
    };
    let _ = root;
    Ok(inode.is_some_and(|inode| ignored_inodes.contains_key(&inode)))
}

/// Cheap identity check used only to skip fingerprinting on overflow.
/// Matches PR #3 `path_still_bound` for APFS: file ID and birth time must both
/// be present and equal. Size and mtime are extra guards. Non-APFS volumes
/// never skip, because `path_still_bound` also requires a partial hash.
pub fn snapshot_identity_matches(
    row: &crate::meta_db::FileRecord,
    entry: &super::scan::SnapshotEntry,
) -> bool {
    if entry.is_dir {
        return false;
    }
    let birth_matches = matches!(
        (row.birth_ns, entry.birth_ns),
        (Some(stored), Some(current)) if stored == current
    );
    row.size == entry.size
        && row.modified_ms == entry.modified_ms
        && row.file_id.is_some()
        && row.file_id == entry.inode
        && birth_matches
}

pub fn metadata_changed_payload(paths: &[String]) -> Vec<String> {
    let mut unique: Vec<String> = paths
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    unique.sort();
    unique
}

pub fn should_emit_metadata_changed(paths: &[String]) -> bool {
    !paths.is_empty()
}

fn emit_metadata_changed(app: &AppHandle, paths: &[String]) {
    let payload = metadata_changed_payload(paths);
    if !should_emit_metadata_changed(&payload) {
        return;
    }
    let _ = app.emit(METADATA_CHANGED_EVENT, payload);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::override_file_id_follow;
    use std::fs;
    use tempfile::tempdir;

    fn store() -> (tempfile::TempDir, MetadataStore) {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = MetadataStore::open(&db_path).unwrap();
        (dir, store)
    }

    fn change(path: &Path, kind: FsChangeKind, from: Option<&Path>, is_dir: bool) -> FsChangeDto {
        FsChangeDto {
            path: path.to_string_lossy().into_owned(),
            kind,
            from_path: from.map(|value| value.to_string_lossy().into_owned()),
            inode: None,
            is_dir,
        }
    }

    fn batch(root: &Path, changes: Vec<FsChangeDto>) -> WatchSyncBatch {
        WatchSyncBatch {
            root: root.to_string_lossy().into_owned(),
            changes,
            overflow: false,
            rescan_required: false,
            generation: 1,
        }
    }

    #[test]
    fn watch_move_rebinds_metadata_by_file_id() {
        let _follow = override_file_id_follow(true);
        let (dir, store) = store();
        let original = dir.path().join("before.jpg");
        fs::write(&original, b"same-bytes").unwrap();
        store
            .set_metadata(
                &original,
                vec!["keep".into()],
                Some("note".into()),
                Some(5),
                None,
            )
            .unwrap();

        let renamed = dir.path().join("after.jpg");
        fs::rename(&original, &renamed).unwrap();
        let changed = apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(
                    &renamed,
                    FsChangeKind::Moved,
                    Some(&original),
                    false,
                )],
            ),
        )
        .unwrap();

        let loaded = store.get_metadata(&renamed).unwrap();
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("note"));
        assert!(changed.iter().any(|path| path.ends_with("after.jpg")));
        assert!(changed.iter().any(|path| path.ends_with("before.jpg")));
    }

    #[test]
    fn watch_non_apfs_move_does_not_rebind() {
        let _follow = override_file_id_follow(false);
        let (dir, store) = store();
        let original = dir.path().join("before.bin");
        fs::write(&original, b"same-bytes").unwrap();
        store
            .set_metadata(&original, vec!["keep".into()], None, Some(5), None)
            .unwrap();
        let renamed = dir.path().join("after.bin");
        fs::rename(&original, &renamed).unwrap();

        apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(
                    &renamed,
                    FsChangeKind::Moved,
                    Some(&original),
                    false,
                )],
            ),
        )
        .unwrap();

        let loaded = store.get_metadata(&renamed).unwrap();
        assert!(loaded.tags.is_empty());
        assert!(!loaded.candidates.is_empty());
        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 1);
        let missing = db
            .find_by_id_for_test(loaded.candidates[0].id)
            .unwrap()
            .unwrap();
        assert!(missing.last_path.is_none());
        let stored = db.load_metadata_for_test(missing.id).unwrap();
        assert_eq!(stored.tags, vec!["keep".to_string()]);
    }

    #[test]
    fn watch_delete_keeps_metadata_as_missing() {
        let (dir, store) = store();
        let file = dir.path().join("gone.jpg");
        fs::write(&file, b"photo").unwrap();
        store
            .set_metadata(
                &file,
                vec!["残す".into()],
                Some("note".into()),
                Some(4),
                None,
            )
            .unwrap();
        let before = store.file_row_count().unwrap();
        fs::remove_file(&file).unwrap();

        let changed = apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(&file, FsChangeKind::Removed, None, false)],
            ),
        )
        .unwrap();

        assert_eq!(store.file_row_count().unwrap(), before);
        assert!(changed.iter().any(|path| path.ends_with("gone.jpg")));
        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 1);
        let missing_id = {
            // The original row stays; last_path is cleared.
            let stored = crate::metadata::normalize_watch_path(&file);
            let record = db.find_by_path(&stored.to_string_lossy()).unwrap();
            assert!(record.is_none());
            db.missing_row_count_for_test().unwrap()
        };
        assert_eq!(missing_id, 1);
        let rows = store.bound_under(&dir.path().to_string_lossy()).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn watch_delete_preserves_tags_on_the_missing_row() {
        let (dir, store) = store();
        let file = dir.path().join("gone.jpg");
        fs::write(&file, b"photo").unwrap();
        let saved = store
            .set_metadata(
                &file,
                vec!["残す".into()],
                Some("note".into()),
                Some(4),
                None,
            )
            .unwrap();
        let row_id = {
            let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
            let stored = crate::metadata::normalize_watch_path(&file);
            db.find_by_path(&stored.to_string_lossy())
                .unwrap()
                .unwrap()
                .id
        };
        fs::remove_file(&file).unwrap();
        apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(&file, FsChangeKind::Removed, None, false)],
            ),
        )
        .unwrap();

        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        let missing = db.find_by_id_for_test(row_id).unwrap().unwrap();
        assert!(missing.last_path.is_none());
        let stored = db.load_metadata_for_test(row_id).unwrap();
        assert_eq!(stored.tags, saved.tags);
        assert_eq!(stored.notes.as_deref(), Some("note"));
        assert_eq!(stored.rating, Some(4));
    }

    fn overflow_batch(root: &Path) -> WatchSyncBatch {
        WatchSyncBatch {
            root: root.to_string_lossy().into_owned(),
            changes: Vec::new(),
            overflow: true,
            rescan_required: true,
            generation: 2,
        }
    }

    #[test]
    fn overflow_skips_fingerprint_when_stat_matches() {
        let _follow = override_file_id_follow(true);
        let (dir, store) = store();
        let file = dir.path().join("keep.jpg");
        fs::write(&file, b"same-bytes").unwrap();
        store
            .set_metadata(&file, vec!["keep".into()], None, Some(2), None)
            .unwrap();
        store.reset_follow_fingerprint_count();

        apply_watch_batch(&store, &overflow_batch(dir.path())).unwrap();

        assert_eq!(store.follow_fingerprint_count(), 0);
        assert_eq!(
            store.get_metadata(&file).unwrap().tags,
            vec!["keep".to_string()]
        );
    }

    #[test]
    fn overflow_does_not_skip_fingerprint_on_non_apfs() {
        let _follow = override_file_id_follow(false);
        let (dir, store) = store();
        let file = dir.path().join("keep.jpg");
        fs::write(&file, b"same-bytes").unwrap();
        store
            .set_metadata(&file, vec!["keep".into()], None, Some(2), None)
            .unwrap();
        store.reset_follow_fingerprint_count();

        apply_watch_batch(&store, &overflow_batch(dir.path())).unwrap();

        assert!(store.follow_fingerprint_count() > 0);
        assert_eq!(
            store.get_metadata(&file).unwrap().tags,
            vec!["keep".to_string()]
        );
    }

    #[test]
    fn overflow_recreated_file_with_restored_mtime_is_marked_missing() {
        let _follow = override_file_id_follow(false);
        let (dir, store) = store();
        let file = dir.path().join("reuse.jpg");
        fs::write(&file, b"aaaa").unwrap();
        store
            .set_metadata(&file, vec!["old".into()], None, Some(4), None)
            .unwrap();
        let before = fs::metadata(&file).unwrap();
        let mtime = before.modified().unwrap();
        fs::write(&file, b"bbbb").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        store.reset_follow_fingerprint_count();

        let changed = apply_watch_batch(&store, &overflow_batch(dir.path())).unwrap();

        assert!(store.follow_fingerprint_count() > 0);
        assert!(changed.iter().any(|path| path.ends_with("reuse.jpg")));
        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 1);
    }

    #[test]
    fn snapshot_identity_match_requires_file_id_and_birth() {
        let row = crate::meta_db::FileRecord {
            id: 1,
            last_path: Some("/lib/a.jpg".into()),
            origin_path: Some("/lib/a.jpg".into()),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(20),
            birth_ns: Some(1),
            partial_hash: Some("abc".into()),
            full_hash: None,
            updated_at_ms: 1,
        };
        let entry = super::super::scan::SnapshotEntry {
            path: "/lib/a.jpg".into(),
            inode: Some(10),
            size: 4,
            modified_ms: Some(20),
            birth_ns: Some(1),
            is_dir: false,
        };
        assert!(snapshot_identity_matches(&row, &entry));
        let mut missing_birth = entry.clone();
        missing_birth.birth_ns = None;
        assert!(!snapshot_identity_matches(&row, &missing_birth));
        let mut changed_birth = entry.clone();
        changed_birth.birth_ns = Some(2);
        assert!(!snapshot_identity_matches(&row, &changed_birth));
        let mut changed_size = entry.clone();
        changed_size.size = 5;
        assert!(!snapshot_identity_matches(&row, &changed_size));
    }

    #[test]
    fn overflow_reconcile_marks_missing_and_follows_move() {
        let _follow = override_file_id_follow(true);
        let (dir, store) = store();
        let original = dir.path().join("clip.mov");
        fs::write(&original, b"video-bytes").unwrap();
        store
            .set_metadata(&original, vec!["移動".into()], None, Some(2), None)
            .unwrap();
        let moved = dir.path().join("moved.mov");
        fs::rename(&original, &moved).unwrap();

        let gone = dir.path().join("gone.jpg");
        fs::write(&gone, b"photo").unwrap();
        store
            .set_metadata(&gone, vec!["削除".into()], None, Some(1), None)
            .unwrap();
        fs::remove_file(&gone).unwrap();

        let changed = apply_watch_batch(
            &store,
            &WatchSyncBatch {
                root: dir.path().to_string_lossy().into_owned(),
                changes: Vec::new(),
                overflow: true,
                rescan_required: true,
                generation: 2,
            },
        )
        .unwrap();

        assert_eq!(
            store.get_metadata(&moved).unwrap().tags,
            vec!["移動".to_string()]
        );
        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert!(db.missing_row_count_for_test().unwrap() >= 1);
        assert!(changed.iter().any(|path| path.ends_with("moved.mov")
            || path.ends_with("clip.mov")
            || path.ends_with("gone.jpg")));
    }

    #[cfg(unix)]
    #[test]
    fn delete_marks_missing_through_symlinked_parent() {
        let dir = tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = MetadataStore::open(&db_path).unwrap();
        let file = link.join("gone.jpg");
        fs::write(&file, b"photo").unwrap();
        store
            .set_metadata(&file, vec!["残す".into()], None, Some(3), None)
            .unwrap();
        fs::remove_file(&file).unwrap();

        apply_watch_batch(
            &store,
            &batch(
                &link,
                vec![change(&file, FsChangeKind::Removed, None, false)],
            ),
        )
        .unwrap();

        let db = crate::meta_db::MetaDb::open(&db_path).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 1);
        let stored = crate::metadata::normalize_watch_path(&file);
        assert!(db
            .find_by_path(&stored.to_string_lossy())
            .unwrap()
            .is_none());
    }

    #[test]
    fn watch_sync_does_not_create_rows_for_untracked_files() {
        let (dir, store) = store();
        let file = dir.path().join("fresh.jpg");
        fs::write(&file, b"new").unwrap();
        apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(&file, FsChangeKind::Created, None, false)],
            ),
        )
        .unwrap();
        assert_eq!(store.file_row_count().unwrap(), 0);
    }

    #[test]
    fn metadata_changed_payload_is_a_path_array() {
        let payload =
            metadata_changed_payload(&["/b.jpg".into(), "/a.jpg".into(), "/a.jpg".into()]);
        assert_eq!(payload, vec!["/a.jpg".to_string(), "/b.jpg".to_string()]);
        assert!(should_emit_metadata_changed(&payload));
        assert!(!should_emit_metadata_changed(&[]));
        assert_eq!(METADATA_CHANGED_EVENT, "metadata-changed");
    }

    #[test]
    fn overflow_batches_collapse_to_one_reconcile() {
        let merged = coalesce_batches(vec![
            WatchSyncBatch {
                root: "/lib".into(),
                changes: vec![FsChangeDto {
                    path: "/lib/a.jpg".into(),
                    kind: FsChangeKind::Created,
                    from_path: None,
                    inode: None,
                    is_dir: false,
                }],
                overflow: false,
                rescan_required: false,
                generation: 1,
            },
            WatchSyncBatch {
                root: "/lib".into(),
                changes: Vec::new(),
                overflow: true,
                rescan_required: true,
                generation: 1,
            },
        ]);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].overflow);
        assert!(merged[0].changes.is_empty());
    }

    #[test]
    fn ignored_file_keeps_existing_metadata_and_is_not_marked_missing() {
        let (dir, store) = store();
        let file = dir.path().join("keep-me.jpg");
        fs::write(&file, b"photo").unwrap();
        store
            .set_metadata(
                &file,
                vec!["残す".into()],
                Some("note".into()),
                Some(4),
                None,
            )
            .unwrap();
        let settings = dir.path().join("ignore-patterns.json");
        let _guard = crate::ignore::IgnoreTestGuard::install(
            settings,
            &["keep-me.jpg".into()],
            Some(dir.path()),
        );

        apply_watch_batch(
            &store,
            &batch(
                dir.path(),
                vec![change(&file, FsChangeKind::Removed, None, false)],
            ),
        )
        .unwrap();
        apply_watch_batch(&store, &overflow_batch(dir.path())).unwrap();

        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, vec!["残す".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("note"));
        assert_eq!(loaded.rating, Some(4));
        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 0);
        let stored = crate::metadata::normalize_watch_path(&file);
        let record = db.find_by_path(&stored.to_string_lossy()).unwrap();
        assert!(record.is_some());
        assert_eq!(
            record.unwrap().last_path.as_deref(),
            Some(stored.to_string_lossy().as_ref())
        );
    }

    #[test]
    fn overflow_reconcile_keeps_binding_when_inode_moves_to_ignored_name() {
        let (dir, store) = store();
        let original = dir.path().join("photo.jpg");
        fs::write(&original, b"photo").unwrap();
        store
            .set_metadata(
                &original,
                vec!["残す".into()],
                Some("note".into()),
                Some(3),
                None,
            )
            .unwrap();
        let row_id = {
            let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
            let stored = crate::metadata::normalize_watch_path(&original);
            db.find_by_path(&stored.to_string_lossy())
                .unwrap()
                .unwrap()
                .id
        };
        let settings_dir = tempfile::tempdir().unwrap();
        let _guard = crate::ignore::IgnoreTestGuard::install(
            settings_dir.path().join("ignore-patterns.json"),
            &crate::ignore::default_patterns(),
            Some(dir.path()),
        );

        let ignored = dir.path().join("photo.tmp");
        fs::rename(&original, &ignored).unwrap();
        apply_watch_batch(&store, &overflow_batch(dir.path())).unwrap();

        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 0);
        let record = db.find_by_id_for_test(row_id).unwrap().unwrap();
        assert!(record.last_path.is_some());
        let stored = db.load_metadata_for_test(row_id).unwrap();
        assert_eq!(stored.tags, vec!["残す".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("note"));
        assert_eq!(stored.rating, Some(3));
    }
}
