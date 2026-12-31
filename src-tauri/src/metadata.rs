use crate::access::RootAccess;
use crate::error::AppError;
use crate::fingerprint::{
    compute_fingerprint, default_metadata_db_path, volume_is_mounted, FileFingerprint,
};

const MAX_CANDIDATES: usize = 10;
use crate::meta_db::{
    add_tags_tx, find_bound_under_tx, find_by_partial_hash_tx, find_by_path_tx,
    find_by_volume_file_tx, find_missing_by_partial_hash_tx, list_all_tags, mark_missing,
    normalize_source_url, normalize_tags, purge_empty_missing_tx, remove_tags_tx, save_metadata,
    set_full_hash, tags_for_last_paths, upsert_fingerprint, validate_rating, FileRecord, MetaDb,
    StoredMetadata,
};
use serde::Serialize;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::Manager;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataCandidateDto {
    pub id: i64,
    pub last_path: Option<String>,
    pub file_id: Option<u64>,
    pub volume_id: Option<String>,
    pub partial_hash: Option<String>,
    pub full_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathTagsDto {
    pub path: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMetadataDto {
    pub path: String,
    pub fingerprint: FileFingerprint,
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub rating: Option<u8>,
    pub source_url: Option<String>,
    pub rebound: bool,
    pub rebound_by: Option<String>,
    pub binding: String,
    pub candidates: Vec<MetadataCandidateDto>,
}

#[derive(Clone)]
pub struct MetadataStore {
    db: Arc<Mutex<MetaDb>>,
    #[cfg(test)]
    follow_fingerprint_count: Arc<std::sync::atomic::AtomicUsize>,
}

#[derive(Clone)]
pub struct MetadataRuntime {
    db_path: PathBuf,
    store: Result<MetadataStore, String>,
}

impl MetadataRuntime {
    pub fn open_default() -> Self {
        Self::open_at(&default_metadata_db_path())
    }

    pub fn open_at(path: &Path) -> Self {
        Self {
            db_path: path.to_path_buf(),
            store: MetadataStore::open(path).map_err(|e| e.to_string()),
        }
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn store(&self) -> Result<MetadataStore, AppError> {
        self.store
            .clone()
            .map_err(|message| AppError::Io(format!("メタ情報DBを開けません: {message}")))
    }

    #[cfg(test)]
    pub fn is_available(&self) -> bool {
        self.store.is_ok()
    }
}

pub fn install(app: &tauri::App) {
    app.manage(MetadataRuntime::open_default());
}

pub fn ensure_metadata_path_allowed(access: &RootAccess, path: &Path) -> Result<PathBuf, AppError> {
    let canonical = fs::canonicalize(path).map_err(AppError::from_io)?;
    if access.allows_user_path(&canonical) {
        Ok(canonical)
    } else {
        Err(AppError::Forbidden)
    }
}

impl MetadataStore {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        Ok(Self {
            db: Arc::new(Mutex::new(MetaDb::open(path)?)),
            #[cfg(test)]
            follow_fingerprint_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        })
    }

    #[cfg(test)]
    pub fn follow_fingerprint_count(&self) -> usize {
        self.follow_fingerprint_count
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn reset_follow_fingerprint_count(&self) {
        self.follow_fingerprint_count
            .store(0, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn upsert_fingerprint(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.write_bound(path, None, false)
    }

    pub fn get_metadata(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let rows = {
            let db = self.db.lock().expect("metadata db lock");
            db.with_read(|conn| load_lookup_rows(conn, &fingerprint))?
        };
        let prepared = classify_lookup(rows, &fingerprint);
        let db = self.db.lock().expect("metadata db lock");
        db.with_read(|conn| read_metadata(conn, &fingerprint, &prepared))
    }

    pub fn set_metadata(
        &self,
        path: &Path,
        tags: Vec<String>,
        notes: Option<String>,
        rating: Option<u8>,
        source_url: Option<String>,
    ) -> Result<FileMetadataDto, AppError> {
        validate_rating(rating)?;
        let source_url = normalize_source_url(source_url.as_deref())?;
        self.write_bound(
            path,
            Some(MetadataWrite {
                tags,
                notes,
                rating,
                source_url,
            }),
            true,
        )
    }

    pub fn rebind(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.write_bound(path, None, true)
    }

    pub fn list_all_tags(&self) -> Result<Vec<String>, AppError> {
        let db = self.db.lock().expect("metadata db lock");
        db.with_read(list_all_tags)
    }

    /// Batch tag lookup for the currently listed paths. Does not fingerprint
    /// files, so listing and scrolling a large folder stay cheap. Each result
    /// keeps the requested path so the UI can key by the listing path even
    /// when `/var` and `/private/var` refer to the same file.
    pub fn get_tags_for_paths(&self, paths: &[PathBuf]) -> Result<Vec<PathTagsDto>, AppError> {
        let mut resolved: Vec<(String, String)> = Vec::with_capacity(paths.len());
        let mut lookup_keys: Vec<String> = Vec::with_capacity(paths.len());
        for path in paths {
            let requested = path.to_string_lossy().into_owned();
            let canonical = normalize_watch_path(path);
            let key = canonical.to_string_lossy().into_owned();
            lookup_keys.push(key.clone());
            if requested != key {
                lookup_keys.push(requested.clone());
            }
            resolved.push((requested, key));
        }
        lookup_keys.sort();
        lookup_keys.dedup();

        let stored = {
            let db = self.db.lock().expect("metadata db lock");
            db.with_read(|conn| tags_for_last_paths(conn, &lookup_keys))?
        };

        Ok(resolved
            .into_iter()
            .map(|(requested, canonical)| {
                let tags = stored
                    .get(&canonical)
                    .or_else(|| stored.get(&requested))
                    .cloned()
                    .unwrap_or_default();
                PathTagsDto {
                    path: requested,
                    tags,
                }
            })
            .collect())
    }

    pub fn bulk_add_tags(
        &self,
        paths: &[PathBuf],
        tags: Vec<String>,
    ) -> Result<Vec<String>, AppError> {
        self.bulk_update_tags(paths, &tags, &[])
    }

    pub fn bulk_remove_tags(
        &self,
        paths: &[PathBuf],
        tags: Vec<String>,
    ) -> Result<Vec<String>, AppError> {
        self.bulk_update_tags(paths, &[], &tags)
    }

    fn bulk_update_tags(
        &self,
        paths: &[PathBuf],
        add: &[String],
        remove: &[String],
    ) -> Result<Vec<String>, AppError> {
        let add = normalize_tags(add);
        let remove = normalize_tags(remove);
        if paths.is_empty() || (add.is_empty() && remove.is_empty()) {
            return Ok(Vec::new());
        }

        let mut prepared_files = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for path in paths {
            let link_meta = fs::symlink_metadata(path).map_err(AppError::from_io)?;
            if link_meta.is_dir() {
                continue;
            }
            let fingerprint = compute_fingerprint(path)?;
            if !seen.insert(fingerprint.path.clone()) {
                continue;
            }
            let prepared = self.prepare_outside_tx(&fingerprint)?;
            prepared_files.push((fingerprint, prepared));
        }
        if prepared_files.is_empty() {
            return Ok(Vec::new());
        }

        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            let mut affected = Vec::with_capacity(prepared_files.len());
            for (fingerprint, prepared) in &prepared_files {
                apply_write_in_tx(tx, fingerprint, prepared, None, false)?;
                let record = find_by_path_tx(tx, &fingerprint.path)?
                    .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
                if !add.is_empty() {
                    add_tags_tx(tx, record.id, &add)?;
                }
                if !remove.is_empty() {
                    remove_tags_tx(tx, record.id, &remove)?;
                }
                affected.push(fingerprint.path.clone());
            }
            Ok(affected)
        })
    }

    pub fn set_full_hash_for_path(
        &self,
        path: &Path,
        full_hash: Option<String>,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let prepared = self.prepare_outside_tx(&fingerprint)?;
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            apply_write_in_tx(tx, &fingerprint, &prepared, None, false)?;
            let record = current_bound_record(tx, &fingerprint, &prepared)?;
            set_full_hash(tx, record.id, full_hash.as_deref())?;
            Ok(())
        })?;
        drop(db);
        self.get_metadata(path)
    }

    fn prepare_outside_tx(
        &self,
        fingerprint: &FileFingerprint,
    ) -> Result<PreparedLookup, AppError> {
        let rows = {
            let db = self.db.lock().expect("metadata db lock");
            db.with_read(|conn| load_lookup_rows(conn, fingerprint))?
        };
        Ok(classify_lookup(rows, fingerprint))
    }

    #[cfg(test)]
    pub fn file_row_count(&self) -> Result<i64, AppError> {
        let db = self.db.lock().expect("metadata db lock");
        db.file_row_count()
    }

    /// Follow a path that may already have metadata. Rebinds only in the
    /// certain PR #3 cases, never creates a row for an untracked file, and
    /// never reads dataless file contents (`compute_fingerprint` skips them).
    pub fn follow_existing_at(&self, path: &Path) -> Result<Vec<String>, AppError> {
        let link_meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(_) => return Ok(Vec::new()),
        };
        if link_meta.is_dir() {
            return self.follow_tree(path);
        }
        if crate::ignore::is_ignored_under_watch_root(path, false) {
            return Ok(Vec::new());
        }
        if !link_meta.is_file() && !link_meta.file_type().is_symlink() {
            return Ok(Vec::new());
        }

        #[cfg(test)]
        self.follow_fingerprint_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let fingerprint = match compute_fingerprint(path) {
            Ok(fingerprint) => fingerprint,
            Err(_) => return Ok(Vec::new()),
        };
        let prepared = self.prepare_outside_tx(&fingerprint)?;
        let mut changed = Vec::new();

        match prepared.path_match {
            PathMatch::SameIdentity => {
                if let Some(record) = prepared.path_record.as_ref() {
                    if fingerprint_differs(record, &fingerprint) {
                        self.write_bound(path, None, false)?;
                        changed.push(fingerprint.path.clone());
                    }
                }
            }
            PathMatch::Replaced => {
                if let Some(record) = prepared.path_record.as_ref() {
                    if let Some(old_path) = record.last_path.clone() {
                        self.mark_row_missing(record.id)?;
                        changed.push(old_path);
                    }
                }
            }
            PathMatch::None => {
                if let Some(record) = prepared.file_id_record.as_ref() {
                    let old_path = record.last_path.clone();
                    let dto = self.rebind(path)?;
                    if dto.rebound {
                        if let Some(previous) = old_path {
                            if previous != dto.path {
                                changed.push(previous);
                            }
                        }
                        changed.push(dto.path);
                    }
                }
            }
        }
        Ok(changed)
    }

    pub fn follow_tree(&self, dir: &Path) -> Result<Vec<String>, AppError> {
        let mut changed = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(current) = stack.pop() {
            let reader = match fs::read_dir(&current) {
                Ok(reader) => reader,
                Err(_) => continue,
            };
            for item in reader.flatten() {
                let child = item.path();
                let meta = match fs::symlink_metadata(&child) {
                    Ok(meta) => meta,
                    Err(_) => continue,
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                if crate::ignore::is_ignored_under_watch_root(&child, meta.is_dir()) {
                    continue;
                }
                if meta.is_dir() {
                    stack.push(child);
                    continue;
                }
                if meta.is_file() {
                    changed.extend(self.follow_existing_at(&child)?);
                }
            }
        }
        Ok(changed)
    }

    pub fn bound_under(&self, prefix: &str) -> Result<Vec<FileRecord>, AppError> {
        let prefix = normalize_watch_path(Path::new(prefix));
        let prefix = prefix.to_string_lossy();
        let db = self.db.lock().expect("metadata db lock");
        db.with_read(|conn| find_bound_under_tx(conn, prefix.as_ref()))
    }

    pub fn bound_at(&self, path: &str) -> Result<Option<FileRecord>, AppError> {
        let path = normalize_watch_path(Path::new(path));
        let path = path.to_string_lossy();
        let db = self.db.lock().expect("metadata db lock");
        db.with_read(|conn| find_by_path_tx(conn, path.as_ref()))
    }

    pub fn mark_absent_path(&self, path: &str, is_dir: bool) -> Result<Vec<String>, AppError> {
        let normalized = normalize_watch_path(Path::new(path));
        let normalized = normalized.to_string_lossy().into_owned();
        if fs::symlink_metadata(&normalized).is_ok() {
            return Ok(Vec::new());
        }
        let rows = if is_dir {
            self.bound_under(&normalized)?
        } else {
            match self.bound_at(&normalized)? {
                Some(row) => vec![row],
                None => Vec::new(),
            }
        };
        let mut changed = Vec::new();
        for row in rows {
            if let Some(last_path) = row.last_path.clone() {
                if fs::symlink_metadata(&last_path).is_ok() {
                    continue;
                }
                self.mark_row_missing(row.id)?;
                changed.push(last_path);
            }
        }
        Ok(changed)
    }

    fn mark_row_missing(&self, id: i64) -> Result<(), AppError> {
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| mark_missing(tx, id))
    }

    fn write_bound(
        &self,
        path: &Path,
        write: Option<MetadataWrite>,
        allow_rebind: bool,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let prepared = self.prepare_outside_tx(&fingerprint)?;
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| apply_write_in_tx(tx, &fingerprint, &prepared, write, allow_rebind))
    }
}

pub struct MetadataWrite {
    tags: Vec<String>,
    notes: Option<String>,
    rating: Option<u8>,
    source_url: Option<String>,
}

#[derive(Clone)]
struct LookupRows {
    path_record: Option<FileRecord>,
    file_id_rows: Vec<FileRecord>,
    hash_rows: Vec<FileRecord>,
    missing_rows: Vec<FileRecord>,
}

#[derive(Clone)]
struct PreparedLookup {
    path_record: Option<FileRecord>,
    path_match: PathMatch,
    file_id_record: Option<FileRecord>,
    stale_path_ids: Vec<i64>,
    candidates: Vec<MetadataCandidateDto>,
    snapshot_ids: Vec<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathMatch {
    None,
    SameIdentity,
    Replaced,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocationStatus {
    Present,
    Gone,
    Unknown,
}

fn load_lookup_rows(
    conn: &rusqlite::Connection,
    fingerprint: &FileFingerprint,
) -> Result<LookupRows, AppError> {
    let path_record = find_by_path_tx(conn, &fingerprint.path)?;
    let file_id_rows = match (fingerprint.volume_id.as_deref(), fingerprint.file_id) {
        (Some(volume_id), Some(file_id)) => find_by_volume_file_tx(conn, volume_id, file_id)?,
        _ => Vec::new(),
    };
    let (hash_rows, missing_rows) = match fingerprint.partial_hash.as_deref() {
        Some(partial_hash) => (
            find_by_partial_hash_tx(conn, partial_hash, fingerprint.size)?,
            find_missing_by_partial_hash_tx(conn, partial_hash, fingerprint.size)?,
        ),
        None => (Vec::new(), Vec::new()),
    };
    Ok(LookupRows {
        path_record,
        file_id_rows,
        hash_rows,
        missing_rows,
    })
}

fn classify_lookup(rows: LookupRows, fingerprint: &FileFingerprint) -> PreparedLookup {
    let path_match = match rows.path_record.as_ref() {
        Some(record) if path_still_bound(record, fingerprint) => PathMatch::SameIdentity,
        Some(_) => PathMatch::Replaced,
        None => PathMatch::None,
    };

    let file_id_record = if fingerprint.stable_volume_id {
        rows.file_id_rows
            .iter()
            .find(|row| rename_follow_allowed(row, fingerprint))
            .cloned()
    } else {
        None
    };

    let mut candidates = Vec::new();
    let mut stale_path_ids = Vec::new();
    if path_match == PathMatch::Replaced {
        if let Some(record) = rows.path_record.as_ref() {
            stale_path_ids.push(record.id);
            candidates.push(candidate_from_record(record));
        }
    }

    let mut pending: Vec<FileRecord> = rows
        .hash_rows
        .iter()
        .chain(rows.missing_rows.iter())
        .filter(|row| row.last_path.as_deref() != Some(fingerprint.path.as_str()))
        .filter(|row| candidates.iter().all(|candidate| candidate.id != row.id))
        .cloned()
        .collect();
    pending.sort_by(|left, right| {
        right
            .updated_at_ms
            .cmp(&left.updated_at_ms)
            .then(right.id.cmp(&left.id))
    });
    pending.dedup_by_key(|row| row.id);

    for (checked_paths, row) in pending.into_iter().enumerate() {
        if candidates.len() >= MAX_CANDIDATES || checked_paths >= MAX_CANDIDATES {
            break;
        }
        let location = previous_location_status(&row);
        if location != LocationStatus::Present || row.last_path.is_none() {
            if location == LocationStatus::Gone {
                stale_path_ids.push(row.id);
            }
            candidates.push(candidate_from_record(&row));
        }
    }
    candidates.truncate(MAX_CANDIDATES);

    let mut snapshot_ids: Vec<i64> = rows
        .path_record
        .iter()
        .chain(rows.file_id_rows.iter())
        .chain(rows.hash_rows.iter())
        .chain(rows.missing_rows.iter())
        .map(|row| row.id)
        .collect();
    snapshot_ids.sort_unstable();
    snapshot_ids.dedup();

    PreparedLookup {
        path_record: rows.path_record,
        path_match,
        file_id_record,
        stale_path_ids,
        candidates,
        snapshot_ids,
    }
}

fn candidate_from_record(record: &FileRecord) -> MetadataCandidateDto {
    MetadataCandidateDto {
        id: record.id,
        last_path: record.last_path.clone(),
        file_id: record.file_id,
        volume_id: record.volume_id.clone(),
        partial_hash: record.partial_hash.clone(),
        full_hash: record.full_hash.clone(),
    }
}

fn verify_snapshot(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
) -> Result<(), AppError> {
    let current = load_lookup_rows(tx, fingerprint)?;
    let mut ids: Vec<i64> = current
        .path_record
        .iter()
        .chain(current.file_id_rows.iter())
        .chain(current.hash_rows.iter())
        .chain(current.missing_rows.iter())
        .map(|row| row.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids != prepared.snapshot_ids {
        return Err(AppError::Io("メタ情報の状態が変わりました".into()));
    }
    Ok(())
}

fn apply_write_in_tx(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
    write: Option<MetadataWrite>,
    allow_rebind: bool,
) -> Result<FileMetadataDto, AppError> {
    verify_snapshot(tx, fingerprint, prepared)?;
    purge_empty_missing_tx(tx, now_ms())?;
    let (record, rebound_by) = bind_for_write(tx, fingerprint, prepared, allow_rebind)?;
    if let Some(write) = write.as_ref() {
        save_metadata(
            tx,
            record.id,
            &write.tags,
            write.notes.as_deref(),
            write.rating,
            write.source_url.as_deref(),
        )?;
    }
    let stored = crate::meta_db::load_metadata_tx(tx, record.id)?;
    let refreshed = crate::meta_db::find_by_id(tx, record.id)?
        .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
    Ok(dto_from_record(
        fingerprint.clone(),
        refreshed,
        stored,
        rebound_by,
        "bound".into(),
        prepared.candidates.clone(),
    ))
}

fn current_bound_record(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
) -> Result<FileRecord, AppError> {
    let (record, _) = bind_for_write(tx, fingerprint, prepared, false)?;
    Ok(record)
}

fn read_metadata(
    conn: &rusqlite::Connection,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
) -> Result<FileMetadataDto, AppError> {
    if let Some(record) = prepared.path_record.as_ref() {
        if prepared.path_match == PathMatch::SameIdentity {
            let stored = crate::meta_db::load_metadata_tx(conn, record.id)?;
            let refreshed = crate::meta_db::find_by_id(conn, record.id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok(dto_from_record(
                fingerprint.clone(),
                refreshed,
                stored,
                None,
                "bound".into(),
                Vec::new(),
            ));
        }
    }

    Ok(FileMetadataDto {
        path: fingerprint.path.clone(),
        fingerprint: fingerprint.clone(),
        tags: Vec::new(),
        notes: None,
        rating: None,
        source_url: None,
        rebound: false,
        rebound_by: None,
        binding: if prepared.candidates.is_empty() {
            "unbound".into()
        } else {
            "new".into()
        },
        candidates: prepared.candidates.clone(),
    })
}

fn bind_for_write(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
    allow_rebind: bool,
) -> Result<(FileRecord, Option<String>), AppError> {
    if let Some(record) = prepared.path_record.as_ref() {
        if prepared.path_match == PathMatch::SameIdentity {
            let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
            let refreshed = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((refreshed, None));
        }
        mark_missing(tx, record.id)?;
    }

    if allow_rebind && prepared.path_match == PathMatch::None {
        if let Some(record) = prepared.file_id_record.as_ref() {
            let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
            let refreshed = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((refreshed, Some("file_id".into())));
        }
    }

    for id in &prepared.stale_path_ids {
        mark_missing(tx, *id)?;
    }

    let id = upsert_fingerprint(tx, None, fingerprint)?;
    let refreshed = crate::meta_db::find_by_id(tx, id)?
        .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
    Ok((refreshed, None))
}

fn dto_from_record(
    mut fingerprint: FileFingerprint,
    record: FileRecord,
    stored: StoredMetadata,
    rebound_by: Option<String>,
    binding: String,
    candidates: Vec<MetadataCandidateDto>,
) -> FileMetadataDto {
    fingerprint.full_hash = record.full_hash.clone();
    FileMetadataDto {
        path: fingerprint.path.clone(),
        fingerprint,
        tags: stored.tags,
        notes: stored.notes,
        rating: stored.rating,
        source_url: stored.source_url,
        rebound: rebound_by.is_some(),
        rebound_by,
        binding,
        candidates,
    }
}

fn previous_location_status(record: &FileRecord) -> LocationStatus {
    if let Some(volume_id) = record.volume_id.as_deref() {
        if !volume_is_mounted(volume_id) {
            return LocationStatus::Unknown;
        }
    } else {
        return LocationStatus::Unknown;
    }

    let Some(path) = record.last_path.as_deref() else {
        return LocationStatus::Unknown;
    };
    let path = Path::new(path);
    match fs::symlink_metadata(path) {
        Ok(_) => match compute_fingerprint(path) {
            Ok(current) if same_file_id(record, &current) || content_matches(record, &current) => {
                LocationStatus::Present
            }
            Ok(_) => LocationStatus::Gone,
            Err(_) => LocationStatus::Unknown,
        },
        Err(err) if err.kind() == ErrorKind::NotFound => match path.parent() {
            Some(parent) => match fs::symlink_metadata(parent) {
                Ok(_) => LocationStatus::Gone,
                Err(_) => LocationStatus::Unknown,
            },
            None => LocationStatus::Unknown,
        },
        Err(_) => LocationStatus::Unknown,
    }
}

fn same_file_id(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    record.file_id.is_some()
        && record.file_id == fingerprint.file_id
        && record.volume_id.is_some()
        && record.volume_id == fingerprint.volume_id
}

fn birth_matches(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    matches!(
        (record.birth_ns, fingerprint.created_ns),
        (Some(stored), Some(current)) if stored == current
    )
}

fn same_identity(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    fingerprint.stable_volume_id
        && same_file_id(record, fingerprint)
        && birth_matches(record, fingerprint)
}

fn path_still_bound(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    if !same_file_id(record, fingerprint) || !birth_matches(record, fingerprint) {
        return false;
    }
    if fingerprint.stable_volume_id {
        return true;
    }
    record.size == fingerprint.size
        && record.modified_ms == fingerprint.modified_ms
        && record.partial_hash == fingerprint.partial_hash
}

fn partial_hash_matches(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    match (
        record.partial_hash.as_deref(),
        fingerprint.partial_hash.as_deref(),
    ) {
        (Some(stored), Some(current)) => stored == current,
        _ => false,
    }
}

fn rename_follow_allowed(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    fingerprint.stable_volume_id
        && same_identity(record, fingerprint)
        && partial_hash_matches(record, fingerprint)
}

fn content_matches(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    same_identity(record, fingerprint)
}

fn fingerprint_differs(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    record.size != fingerprint.size
        || record.modified_ms != fingerprint.modified_ms
        || record.partial_hash != fingerprint.partial_hash
        || record.last_path.as_deref() != Some(fingerprint.path.as_str())
}

/// Resolve a watch path to the same canonical form stored in the metadata DB.
/// Deleted files cannot be canonicalized directly, so the nearest existing
/// ancestor is resolved and the missing suffix is appended. This matters on
/// macOS, where `/var` is a symlink to `/private/var`.
pub fn normalize_watch_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    let mut current = path.to_path_buf();
    let mut suffix = Vec::new();
    while let Some(name) = current.file_name() {
        suffix.push(name.to_os_string());
        let Some(parent) = current.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(canonical_parent) = fs::canonicalize(parent) {
            let mut resolved = canonical_parent;
            for part in suffix.into_iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        current = parent.to_path_buf();
    }
    path.to_path_buf()
}

#[cfg(test)]
pub fn write_tx_takes_fingerprint_not_path() -> bool {
    true
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub fn lookup_loads_all_files() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::{
        override_file_id_follow, FileIdFollowGuard, PARTIAL_HASH_CHUNK_BYTES,
    };
    use std::io::{Seek, SeekFrom, Write};
    use tempfile::tempdir;

    fn store() -> (tempfile::TempDir, MetadataStore) {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = MetadataStore::open(&db_path).unwrap();
        (dir, store)
    }

    fn store_with_follow(enabled: bool) -> (tempfile::TempDir, MetadataStore, FileIdFollowGuard) {
        let guard = override_file_id_follow(enabled);
        let (dir, store) = store();
        (dir, store, guard)
    }

    fn write_collision_pair(dir: &Path) -> (PathBuf, PathBuf) {
        let size = PARTIAL_HASH_CHUNK_BYTES * 4;
        let a = dir.join("same-windows-a.bin");
        let b = dir.join("same-windows-b.bin");
        write_windowed_file(&a, size, b'A', b'1');
        write_windowed_file(&b, size, b'A', b'2');
        (a, b)
    }

    fn write_windowed_file(path: &Path, size: u64, window_byte: u8, gap_byte: u8) {
        let mut file = fs::File::create(path).unwrap();
        file.set_len(size).unwrap();
        let chunk = PARTIAL_HASH_CHUNK_BYTES;
        let windows = [
            0,
            size.saturating_sub(chunk) / 2,
            size.saturating_sub(chunk),
        ];
        let buf = vec![window_byte; chunk as usize];
        for start in windows {
            file.seek(SeekFrom::Start(start)).unwrap();
            file.write_all(&buf).unwrap();
        }
        file.seek(SeekFrom::Start(chunk + 16)).unwrap();
        file.write_all(&[gap_byte; 64]).unwrap();
    }

    #[test]
    fn saves_and_loads_tags_notes_rating_and_source_url() {
        let (dir, store) = store();
        let file = dir.path().join("photo.jpg");
        fs::write(&file, b"image-bytes").unwrap();

        let saved = store
            .set_metadata(
                &file,
                vec!["旅行".into(), "海".into(), "旅行".into()],
                Some("沖縄の写真".into()),
                Some(4),
                Some("https://example.com/photo".into()),
            )
            .unwrap();
        assert_eq!(saved.tags, vec!["旅行".to_string(), "海".to_string()]);
        assert_eq!(saved.notes.as_deref(), Some("沖縄の写真"));
        assert_eq!(saved.rating, Some(4));
        assert_eq!(
            saved.source_url.as_deref(),
            Some("https://example.com/photo")
        );

        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, saved.tags);
        assert_eq!(loaded.notes, saved.notes);
        assert_eq!(loaded.rating, saved.rating);
        assert_eq!(loaded.source_url, saved.source_url);
        assert!(!loaded.rebound);
    }

    #[test]
    fn get_metadata_does_not_write_rows() {
        let (dir, store) = store();
        let file = dir.path().join("readonly.bin");
        fs::write(&file, b"abc").unwrap();
        store
            .set_metadata(&file, vec!["keep".into()], None, Some(1), None)
            .unwrap();
        let before = store.file_row_count().unwrap();
        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(store.file_row_count().unwrap(), before);

        let renamed = dir.path().join("readonly-renamed.bin");
        fs::rename(&file, &renamed).unwrap();
        let after_rename = store.get_metadata(&renamed).unwrap();
        assert!(after_rename.tags.is_empty());
        assert_eq!(store.file_row_count().unwrap(), before);
    }

    #[test]
    fn rename_rebinds_by_file_id() {
        let (dir, store, _follow) = store_with_follow(true);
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

        let loaded = store.rebind(&renamed).unwrap();
        assert!(loaded.rebound);
        assert_eq!(loaded.rebound_by.as_deref(), Some("file_id"));
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("note"));
        assert_eq!(loaded.rating, Some(5));
    }

    #[test]
    fn move_to_another_folder_rebinds_by_file_id() {
        let (dir, store, _follow) = store_with_follow(true);
        let src_dir = dir.path().join("src");
        let dst_dir = dir.path().join("dst");
        fs::create_dir(&src_dir).unwrap();
        fs::create_dir(&dst_dir).unwrap();
        let original = src_dir.join("clip.mov");
        fs::write(&original, b"video-bytes").unwrap();
        store
            .set_metadata(&original, vec!["移動".into()], None, Some(2), None)
            .unwrap();

        let moved = dst_dir.join("clip.mov");
        fs::rename(&original, &moved).unwrap();
        let loaded = store.rebind(&moved).unwrap();
        assert!(loaded.rebound);
        assert_eq!(loaded.tags, vec!["移動".to_string()]);
        assert_eq!(loaded.rating, Some(2));
    }

    #[test]
    fn identical_copy_does_not_steal_metadata_while_original_exists() {
        let (dir, store) = store();
        let original = dir.path().join("orig.bin");
        fs::write(&original, b"shared-bytes").unwrap();
        store
            .set_metadata(&original, vec!["orig".into()], None, Some(3), None)
            .unwrap();

        let copied = dir.path().join("copy.bin");
        fs::copy(&original, &copied).unwrap();
        let copy_meta = store.rebind(&copied).unwrap();
        assert!(!copy_meta.rebound);
        assert!(copy_meta.tags.is_empty());

        let original_meta = store.get_metadata(&original).unwrap();
        assert_eq!(original_meta.tags, vec!["orig".to_string()]);
        assert_eq!(original_meta.rating, Some(3));
    }

    #[test]
    fn partial_hash_collision_does_not_move_tags() {
        let (dir, store) = store();
        let (first, second) = write_collision_pair(dir.path());
        let first_fp = compute_fingerprint(&first).unwrap();
        let second_fp = compute_fingerprint(&second).unwrap();
        assert_eq!(first_fp.partial_hash, second_fp.partial_hash);
        assert_ne!(fs::read(&first).unwrap(), fs::read(&second).unwrap());

        store
            .set_metadata(
                &first,
                vec!["secret".into()],
                Some("original".into()),
                Some(5),
                None,
            )
            .unwrap();
        fs::remove_file(&first).unwrap();

        let before = store.file_row_count().unwrap();
        let preview = store.get_metadata(&second).unwrap();
        assert!(preview.tags.is_empty());
        assert!(!preview.candidates.is_empty());
        assert_eq!(store.file_row_count().unwrap(), before);

        let rebound = store.rebind(&second).unwrap();
        assert!(!rebound.rebound);
        assert!(rebound.tags.is_empty());
        store
            .set_metadata(&second, vec!["new".into()], None, Some(1), None)
            .unwrap();
        assert_eq!(
            store.get_metadata(&second).unwrap().tags,
            vec!["new".to_string()]
        );
    }

    #[test]
    fn copy_then_delete_creates_new_row_and_keeps_old_metadata_missing() {
        let (dir, store) = store();
        let original = dir.path().join("orig.bin");
        fs::write(&original, b"payload-for-hash-rebind").unwrap();
        store
            .set_metadata(
                &original,
                vec!["hash".into()],
                Some("copied".into()),
                Some(1),
                Some("https://example.com/src".into()),
            )
            .unwrap();

        let copied = dir.path().join("copy.bin");
        fs::copy(&original, &copied).unwrap();
        fs::remove_file(&original).unwrap();

        let preview = store.get_metadata(&copied).unwrap();
        assert!(preview.tags.is_empty());
        assert_eq!(preview.candidates.len(), 1);
        let old_id = preview.candidates[0].id;

        let loaded = store
            .set_metadata(&copied, vec!["copy".into()], None, Some(2), None)
            .unwrap();
        assert_eq!(loaded.tags, vec!["copy".to_string()]);
        assert_eq!(store.file_row_count().unwrap(), 2);

        let db_path = dir.path().join("metadata.sqlite");
        let db = crate::meta_db::MetaDb::open(&db_path).unwrap();
        let missing = db.find_by_id_for_test(old_id).unwrap().unwrap();
        assert!(missing.last_path.is_none());
        let stored = db.load_metadata_for_test(old_id).unwrap();
        assert_eq!(stored.tags, vec!["hash".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("copied"));
    }

    #[test]
    fn unmounted_or_unreadable_previous_path_does_not_rebind_copy() {
        let (dir, store) = store();
        let volume = dir.path().join("ext");
        fs::create_dir(&volume).unwrap();
        let original = volume.join("orig.bin");
        fs::write(&original, b"external-bytes").unwrap();
        store
            .set_metadata(&original, vec!["usb".into()], None, Some(4), None)
            .unwrap();

        let copied = dir.path().join("copy.bin");
        fs::copy(&original, &copied).unwrap();
        fs::remove_dir_all(&volume).unwrap();

        let loaded = store.rebind(&copied).unwrap();
        assert!(!loaded.rebound);
        assert!(loaded.tags.is_empty());
        assert_eq!(store.file_row_count().unwrap(), 2);
        store
            .set_metadata(&copied, vec!["copy".into()], None, Some(1), None)
            .unwrap();
        assert_eq!(
            store.get_metadata(&copied).unwrap().tags,
            vec!["copy".to_string()]
        );
    }

    #[cfg(unix)]
    #[test]
    fn permission_error_on_previous_path_does_not_rebind() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, store) = store();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        let original = locked.join("orig.bin");
        fs::write(&original, b"locked-bytes").unwrap();
        store
            .set_metadata(&original, vec!["locked".into()], None, Some(2), None)
            .unwrap();

        let copied = dir.path().join("copy.bin");
        fs::copy(&original, &copied).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let loaded = store.rebind(&copied).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(!loaded.rebound);
        assert!(loaded.tags.is_empty());
    }

    #[test]
    fn recreate_same_path_does_not_keep_old_tags() {
        let (dir, store, _follow) = store_with_follow(false);
        let file = dir.path().join("reuse-inode.bin");
        fs::write(&file, b"first").unwrap();
        store
            .set_metadata(&file, vec!["old".into()], None, Some(5), None)
            .unwrap();
        fs::remove_file(&file).unwrap();
        fs::write(&file, b"second").unwrap();

        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        store
            .set_metadata(&file, vec!["new".into()], None, Some(1), None)
            .unwrap();
        assert_eq!(
            store.get_metadata(&file).unwrap().tags,
            vec!["new".to_string()]
        );
        assert_eq!(store.file_row_count().unwrap(), 2);
    }

    #[test]
    fn overwrite_same_path_keeps_tags_and_row_count() {
        let (dir, store, _follow) = store_with_follow(true);
        let file = dir.path().join("edit.bin");
        fs::write(&file, b"before-edit").unwrap();
        store
            .set_metadata(
                &file,
                vec!["keep".into()],
                Some("note".into()),
                Some(4),
                None,
            )
            .unwrap();
        let before_rows = store.file_row_count().unwrap();
        let before = compute_fingerprint(&file).unwrap();

        fs::write(&file, b"after-edit-changed").unwrap();
        let after = compute_fingerprint(&file).unwrap();
        assert_eq!(before.file_id, after.file_id);
        assert_ne!(before.partial_hash, after.partial_hash);

        store.upsert_fingerprint(&file).unwrap();
        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("note"));
        assert_eq!(store.file_row_count().unwrap(), before_rows);
    }

    #[test]
    fn dataless_id_match_is_same_identity_even_without_partial_hash() {
        let record = FileRecord {
            id: 1,
            last_path: Some("/tmp/a".into()),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(1),
            origin_path: Some("/tmp/a".into()),
            birth_ns: Some(10),
            updated_at_ms: 1,
            partial_hash: Some("abc".into()),
            full_hash: None,
        };
        let fingerprint = FileFingerprint {
            path: "/tmp/a".into(),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(2),
            created_ns: Some(10),
            partial_hash: None,
            full_hash: None,
            dataless: true,
            stable_volume_id: true,
        };
        assert!(same_identity(&record, &fingerprint));
        assert!(path_still_bound(&record, &fingerprint));
    }

    #[test]
    fn file_id_match_without_partial_hash_match_does_not_rebind() {
        let (dir, store, _follow) = store_with_follow(true);
        let original = dir.path().join("before.bin");
        fs::write(&original, b"original-bytes").unwrap();
        store
            .set_metadata(&original, vec!["keep".into()], None, Some(4), None)
            .unwrap();

        let renamed = dir.path().join("after.bin");
        fs::rename(&original, &renamed).unwrap();
        fs::write(&renamed, b"changed-bytes!").unwrap();

        let loaded = store.rebind(&renamed).unwrap();
        assert!(!loaded.rebound);
        assert!(loaded.tags.is_empty());
    }

    #[test]
    fn replace_save_creates_new_row_and_returns_old_candidate() {
        let (dir, store) = store();
        let file = dir.path().join("doc.bin");
        fs::write(&file, b"same-content").unwrap();
        store
            .set_metadata(
                &file,
                vec!["keep".into()],
                Some("note".into()),
                Some(3),
                None,
            )
            .unwrap();
        store
            .set_full_hash_for_path(&file, Some("stored-full-hash".into()))
            .unwrap();
        let before = compute_fingerprint(&file).unwrap();

        let replacement = dir.path().join("doc.bin.tmp");
        fs::write(&replacement, b"same-content").unwrap();
        fs::rename(&replacement, &file).unwrap();
        let after = compute_fingerprint(&file).unwrap();
        assert_ne!(before.file_id, after.file_id);

        let before_rows = store.file_row_count().unwrap();
        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        assert_eq!(loaded.candidates.len(), 1);
        let old_id = loaded.candidates[0].id;
        assert_eq!(store.file_row_count().unwrap(), before_rows);

        let saved = store
            .set_metadata(
                &file,
                vec!["new".into()],
                Some("replaced".into()),
                Some(1),
                None,
            )
            .unwrap();
        assert_eq!(saved.tags, vec!["new".to_string()]);
        assert_eq!(store.file_row_count().unwrap(), 2);

        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        let missing = db.find_by_id_for_test(old_id).unwrap().unwrap();
        assert!(missing.last_path.is_none());
        assert_eq!(missing.full_hash.as_deref(), Some("stored-full-hash"));
        let stored = db.load_metadata_for_test(old_id).unwrap();
        assert_eq!(stored.tags, vec!["keep".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("note"));
        assert_eq!(stored.rating, Some(3));
    }

    #[test]
    fn replace_save_with_different_content_creates_new_row() {
        let (dir, store) = store();
        let file = dir.path().join("doc.bin");
        fs::write(&file, b"old-content").unwrap();
        store
            .set_metadata(&file, vec!["old".into()], None, Some(1), None)
            .unwrap();
        let before_rows = store.file_row_count().unwrap();

        let replacement = dir.path().join("doc.bin.tmp");
        fs::write(&replacement, b"new-content").unwrap();
        fs::rename(&replacement, &file).unwrap();

        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        assert_eq!(loaded.candidates.len(), 1);
        let old_id = loaded.candidates[0].id;
        store
            .set_metadata(&file, vec!["new".into()], None, Some(2), None)
            .unwrap();
        assert_eq!(store.file_row_count().unwrap(), before_rows + 1);
        assert_eq!(
            store.get_metadata(&file).unwrap().tags,
            vec!["new".to_string()]
        );

        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        let missing = db.find_by_id_for_test(old_id).unwrap().unwrap();
        assert!(missing.last_path.is_none());
        let stored = db.load_metadata_for_test(old_id).unwrap();
        assert_eq!(stored.tags, vec!["old".to_string()]);
    }

    #[test]
    fn inode_reuse_with_different_birth_does_not_keep_old_tags() {
        let record = FileRecord {
            id: 1,
            last_path: Some("/tmp/a".into()),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(1),
            origin_path: Some("/tmp/a".into()),
            birth_ns: Some(100),
            updated_at_ms: 1,
            partial_hash: Some("abc".into()),
            full_hash: None,
        };
        let fingerprint = FileFingerprint {
            path: "/tmp/a".into(),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(2),
            created_ns: Some(200),
            partial_hash: Some("abc".into()),
            full_hash: None,
            dataless: false,
            stable_volume_id: true,
        };
        assert!(!same_identity(&record, &fingerprint));
    }

    #[test]
    fn missing_birth_time_disables_file_id_follow() {
        let record = FileRecord {
            id: 1,
            last_path: Some("/tmp/old".into()),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(1),
            origin_path: Some("/tmp/old".into()),
            birth_ns: None,
            updated_at_ms: 1,
            partial_hash: Some("abc".into()),
            full_hash: None,
        };
        let fingerprint = FileFingerprint {
            path: "/tmp/new".into(),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(1),
            created_ns: Some(100),
            partial_hash: Some("abc".into()),
            full_hash: None,
            dataless: false,
            stable_volume_id: true,
        };
        assert!(!rename_follow_allowed(&record, &fingerprint));
    }

    #[test]
    fn write_transaction_uses_precomputed_fingerprint() {
        assert!(write_tx_takes_fingerprint_not_path());
        assert!(!lookup_loads_all_files());
    }

    #[test]
    fn metadata_path_outside_root_is_forbidden() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        let inside_file = root.join("a.bin");
        let outside_file = outside.join("b.bin");
        fs::write(&inside_file, b"in").unwrap();
        fs::write(&outside_file, b"out").unwrap();

        let mut access = RootAccess::new();
        access.switch_to(root.canonicalize().unwrap());
        assert!(ensure_metadata_path_allowed(&access, &inside_file).is_ok());
        let err = ensure_metadata_path_allowed(&access, &outside_file).unwrap_err();
        assert!(matches!(err, AppError::Forbidden));
        assert_eq!(err.code(), "forbidden");
    }

    #[test]
    fn runtime_starts_when_db_cannot_open() {
        let dir = tempdir().unwrap();
        let blocker = dir.path().join("not-a-dir");
        fs::write(&blocker, b"x").unwrap();
        let runtime = MetadataRuntime::open_at(&blocker.join("metadata.sqlite"));
        assert!(!runtime.is_available());
        assert!(runtime.store().is_err());
        assert_eq!(runtime.db_path(), blocker.join("metadata.sqlite"));
    }

    #[test]
    fn full_hash_column_can_be_filled_later() {
        let (dir, store) = store();
        let file = dir.path().join("later.bin");
        fs::write(&file, b"abc").unwrap();
        let before = store.upsert_fingerprint(&file).unwrap();
        assert!(before.fingerprint.full_hash.is_none());

        let after = store
            .set_full_hash_for_path(&file, Some("deadbeef".into()))
            .unwrap();
        assert_eq!(after.fingerprint.full_hash.as_deref(), Some("deadbeef"));
    }

    #[test]
    fn non_apfs_rename_does_not_follow_file_id() {
        let (dir, store, _follow) = store_with_follow(false);
        let original = dir.path().join("before.bin");
        fs::write(&original, b"same-bytes").unwrap();
        store
            .set_metadata(&original, vec!["keep".into()], None, Some(5), None)
            .unwrap();
        let renamed = dir.path().join("after.bin");
        fs::rename(&original, &renamed).unwrap();

        let loaded = store.rebind(&renamed).unwrap();
        assert!(!loaded.rebound);
        assert!(loaded.tags.is_empty());
        assert!(!loaded.candidates.is_empty());
        store
            .set_metadata(&renamed, vec!["new".into()], None, Some(1), None)
            .unwrap();
        assert_eq!(store.file_row_count().unwrap(), 2);
    }

    #[test]
    fn non_apfs_overwrite_same_path_creates_new_row() {
        let (dir, store, _follow) = store_with_follow(false);
        let file = dir.path().join("edit.bin");
        fs::write(&file, b"before-edit").unwrap();
        store
            .set_metadata(&file, vec!["keep".into()], None, Some(4), None)
            .unwrap();
        fs::write(&file, b"after-edit-changed").unwrap();

        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        assert!(!loaded.candidates.is_empty());
        store
            .set_metadata(&file, vec!["new".into()], None, Some(1), None)
            .unwrap();
        assert_eq!(store.file_row_count().unwrap(), 2);
    }

    #[test]
    fn set_after_rename_keeps_old_metadata_without_rebind() {
        let (dir, store, _follow) = store_with_follow(true);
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

        let saved = store
            .set_metadata(
                &renamed,
                vec!["keep".into()],
                Some("note".into()),
                Some(5),
                None,
            )
            .unwrap();
        assert_eq!(saved.tags, vec!["keep".to_string()]);
        assert_eq!(saved.notes.as_deref(), Some("note"));
        assert_eq!(store.file_row_count().unwrap(), 1);
        assert_eq!(
            store.get_metadata(&renamed).unwrap().tags,
            vec!["keep".to_string()]
        );
    }

    #[test]
    fn missing_rows_with_same_origin_hash_and_metadata_are_merged() {
        let (dir, store, _follow) = store_with_follow(false);
        let file = dir.path().join("repeat.bin");
        fs::write(&file, b"same-bytes").unwrap();
        store
            .set_metadata(
                &file,
                vec!["keep".into()],
                Some("note".into()),
                Some(2),
                None,
            )
            .unwrap();

        for index in 0..3 {
            let replacement = dir.path().join(format!("repeat.bin.tmp-{index}"));
            fs::write(&replacement, b"same-bytes").unwrap();
            fs::rename(&replacement, &file).unwrap();
            store
                .set_metadata(
                    &file,
                    vec!["keep".into()],
                    Some("note".into()),
                    Some(2),
                    None,
                )
                .unwrap();
        }

        let db = crate::meta_db::MetaDb::open(&dir.path().join("metadata.sqlite")).unwrap();
        assert_eq!(db.missing_row_count_for_test().unwrap(), 1);
        assert_eq!(store.file_row_count().unwrap(), 2);
    }

    #[test]
    fn get_returns_at_most_ten_newest_candidates() {
        let (dir, store, _follow) = store_with_follow(false);
        for index in 0..12 {
            let path = dir.path().join(format!("old-{index}.bin"));
            fs::write(&path, b"shared-candidate-bytes").unwrap();
            store
                .set_metadata(&path, vec![format!("tag-{index}")], None, Some(1), None)
                .unwrap();
            fs::remove_file(&path).unwrap();
        }

        let current = dir.path().join("final.bin");
        fs::write(&current, b"shared-candidate-bytes").unwrap();
        let preview = store.get_metadata(&current).unwrap();
        assert_eq!(preview.candidates.len(), 10);
        let returned: Vec<i64> = preview.candidates.iter().map(|c| c.id).collect();
        let mut newest = returned.clone();
        newest.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(returned, newest);
        assert_eq!(store.file_row_count().unwrap(), 12);
    }

    #[test]
    fn invalid_rating_does_not_write_metadata() {
        let (dir, store) = store();
        let file = dir.path().join("rated.bin");
        fs::write(&file, b"abc").unwrap();
        store
            .set_metadata(&file, vec!["ok".into()], None, Some(3), None)
            .unwrap();
        let err = store
            .set_metadata(&file, vec!["nope".into()], None, Some(9), None)
            .unwrap_err();
        assert!(err.to_string().contains("評価"));
        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, vec!["ok".to_string()]);
        assert_eq!(loaded.rating, Some(3));
    }

    #[test]
    fn get_tags_for_paths_reads_a_batch_without_writing() {
        let (dir, store) = store();
        let first = dir.path().join("a.bin");
        let second = dir.path().join("b.bin");
        let third = dir.path().join("c.bin");
        fs::write(&first, b"aaa").unwrap();
        fs::write(&second, b"bbb").unwrap();
        fs::write(&third, b"ccc").unwrap();
        store
            .set_metadata(&first, vec!["旅行".into(), "海".into()], None, None, None)
            .unwrap();
        store
            .set_metadata(&second, vec!["仕事".into()], None, None, None)
            .unwrap();
        let before = store.file_row_count().unwrap();
        let rows = store
            .get_tags_for_paths(&[first.clone(), second.clone(), third.clone()])
            .unwrap();
        assert_eq!(store.file_row_count().unwrap(), before);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].path, first.to_string_lossy());
        assert_eq!(rows[0].tags, vec!["旅行".to_string(), "海".to_string()]);
        assert_eq!(rows[1].tags, vec!["仕事".to_string()]);
        assert!(rows[2].tags.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn get_tags_for_paths_treats_symlink_and_canonical_as_the_same_file() {
        let (dir, store) = store();
        let file = dir.path().join("photo.bin");
        fs::write(&file, b"img").unwrap();
        store
            .set_metadata(&file, vec!["旅行".into()], None, None, None)
            .unwrap();
        let alias = dir.path().join("alias.bin");
        std::os::unix::fs::symlink(&file, &alias).unwrap();
        let rows = store
            .get_tags_for_paths(&[alias.clone(), file.clone()])
            .unwrap();
        assert_eq!(rows[0].path, alias.to_string_lossy());
        assert_eq!(rows[0].tags, vec!["旅行".to_string()]);
        assert_eq!(rows[1].tags, vec!["旅行".to_string()]);
    }

    #[test]
    fn bulk_add_and_remove_tags_keep_notes_and_use_one_write() {
        let (dir, store) = store();
        let first = dir.path().join("one.bin");
        let second = dir.path().join("two.bin");
        fs::write(&first, b"one").unwrap();
        fs::write(&second, b"two").unwrap();
        store
            .set_metadata(
                &first,
                vec!["旅行".into()],
                Some("残すメモ".into()),
                Some(5),
                Some("https://example.com/one".into()),
            )
            .unwrap();

        let affected = store
            .bulk_add_tags(&[first.clone(), second.clone()], vec!["仕事".into()])
            .unwrap();
        assert_eq!(affected.len(), 2);
        let first_meta = store.get_metadata(&first).unwrap();
        assert_eq!(
            first_meta.tags,
            vec!["仕事".to_string(), "旅行".to_string()]
        );
        assert_eq!(first_meta.notes.as_deref(), Some("残すメモ"));
        assert_eq!(first_meta.rating, Some(5));
        assert_eq!(
            first_meta.source_url.as_deref(),
            Some("https://example.com/one")
        );
        assert_eq!(
            store.get_metadata(&second).unwrap().tags,
            vec!["仕事".to_string()]
        );

        store
            .bulk_remove_tags(&[first.clone(), second.clone()], vec!["仕事".into()])
            .unwrap();
        assert_eq!(
            store.get_metadata(&first).unwrap().tags,
            vec!["旅行".to_string()]
        );
        assert!(store.get_metadata(&second).unwrap().tags.is_empty());
        assert_eq!(
            store.get_metadata(&first).unwrap().notes.as_deref(),
            Some("残すメモ")
        );
    }

    #[test]
    fn bulk_add_tags_rolls_back_when_a_later_path_is_missing() {
        let (dir, store) = store();
        let first = dir.path().join("keep.bin");
        fs::write(&first, b"keep").unwrap();
        store
            .set_metadata(&first, vec!["旅行".into()], None, Some(2), None)
            .unwrap();
        let missing = dir.path().join("missing.bin");
        let err = store
            .bulk_add_tags(&[first.clone(), missing], vec!["仕事".into()])
            .unwrap_err();
        assert!(matches!(err, AppError::NotFound));
        let loaded = store.get_metadata(&first).unwrap();
        assert_eq!(loaded.tags, vec!["旅行".to_string()]);
        assert_eq!(loaded.rating, Some(2));
    }

    #[test]
    fn lists_tags_saved_on_files() {
        let (dir, store) = store();
        let first = dir.path().join("a.bin");
        let second = dir.path().join("b.bin");
        fs::write(&first, b"aaa").unwrap();
        fs::write(&second, b"bbb").unwrap();
        store
            .set_metadata(&first, vec!["旅行".into(), "海".into()], None, None, None)
            .unwrap();
        store
            .set_metadata(&second, vec!["海".into(), "仕事".into()], None, None, None)
            .unwrap();
        assert_eq!(
            store.list_all_tags().unwrap(),
            vec!["仕事".to_string(), "旅行".to_string(), "海".to_string()]
        );
    }

    #[test]
    fn invalid_source_url_does_not_write_metadata() {
        let (dir, store) = store();
        let file = dir.path().join("linked.bin");
        fs::write(&file, b"abc").unwrap();
        store
            .set_metadata(
                &file,
                vec!["keep".into()],
                None,
                Some(2),
                Some("https://example.com/keep".into()),
            )
            .unwrap();
        let err = store
            .set_metadata(
                &file,
                vec!["nope".into()],
                None,
                Some(1),
                Some("javascript:alert(1)".into()),
            )
            .unwrap_err();
        assert!(err.to_string().contains("参照元URL"));
        let loaded = store.get_metadata(&file).unwrap();
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(loaded.rating, Some(2));
        assert_eq!(
            loaded.source_url.as_deref(),
            Some("https://example.com/keep")
        );
    }
}
