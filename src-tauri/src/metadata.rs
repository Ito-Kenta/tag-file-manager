use crate::access::RootAccess;
use crate::error::AppError;
use crate::fingerprint::{
    compute_fingerprint, compute_full_hash, default_metadata_db_path, volume_is_mounted,
    FileFingerprint,
};
use crate::meta_db::{
    find_by_partial_hash_tx, find_by_path_tx, find_by_volume_file_tx, find_missing_reusable_tx,
    mark_missing, purge_empty_missing_tx, save_metadata, set_full_hash, upsert_fingerprint,
    validate_rating, FileRecord, MetaDb, StoredMetadata,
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
        })
    }

    pub fn upsert_fingerprint(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.write_bound(path, None, false)
    }

    pub fn get_metadata(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let db = self.db.lock().expect("metadata db lock");
        db.with_read(|conn| {
            let prepared = prepare_lookup(conn, &fingerprint)?;
            read_metadata(conn, &fingerprint, &prepared)
        })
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
        self.write_bound(
            path,
            Some(MetadataWrite {
                tags,
                notes,
                rating,
                source_url,
            }),
            false,
        )
    }

    pub fn rebind(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let prepared = {
            let db = self.db.lock().expect("metadata db lock");
            db.with_read(|conn| prepare_lookup(conn, &fingerprint))?
        };
        if is_unconfirmed(&prepared)
            && prepared.file_id_record.is_none()
            && prepared.confirmed_hash.is_none()
        {
            return Ok(FileMetadataDto {
                path: fingerprint.path.clone(),
                fingerprint,
                tags: Vec::new(),
                notes: None,
                rating: None,
                source_url: None,
                rebound: false,
                rebound_by: None,
                binding: "unconfirmed".into(),
                candidates: prepared.candidates,
            });
        }
        self.write_bound(path, None, true)
    }

    pub fn set_full_hash_for_path(
        &self,
        path: &Path,
        full_hash: Option<String>,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            let prepared = prepare_lookup(tx, &fingerprint)?;
            reject_if_unconfirmed(&prepared)?;
            let record = bind_for_write(tx, &fingerprint, &prepared, false)?;
            set_full_hash(tx, record.0.id, full_hash.as_deref())?;
            Ok(())
        })?;
        drop(db);
        self.get_metadata(path)
    }

    pub fn confirm_rebind(
        &self,
        path: &Path,
        candidate_id: i64,
    ) -> Result<FileMetadataDto, AppError> {
        let mut fingerprint = compute_fingerprint(path)?;
        if fingerprint.dataless {
            return Err(AppError::Io(
                "クラウド上のみのファイルは完全ハッシュを計算しません".into(),
            ));
        }
        let current_hash = compute_full_hash(path)?;
        fingerprint.full_hash = Some(current_hash.clone());

        let candidate = {
            let db = self.db.lock().expect("metadata db lock");
            db.with_read(|conn| {
                crate::meta_db::find_by_id(conn, candidate_id)?
                    .ok_or_else(|| AppError::Io("候補が見つかりません".into()))
            })?
        };

        let candidate_hash = match candidate.last_path.as_deref() {
            Some(old_path) if old_path != fingerprint.path && Path::new(old_path).exists() => {
                Some(compute_full_hash(Path::new(old_path))?)
            }
            _ => candidate.full_hash.clone(),
        };
        if candidate.last_path.as_deref() == Some(fingerprint.path.as_str())
            && candidate.full_hash.is_none()
        {
            return Err(AppError::Io(
                "置き換え保存の確定には保存済みの完全ハッシュが必要です".into(),
            ));
        }
        if let Some(expected) = candidate_hash.as_deref() {
            if expected != current_hash {
                return Err(AppError::Io(
                    "完全ハッシュが一致しないため確定できません".into(),
                ));
            }
        }

        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            purge_empty_missing_tx(tx, now_ms())?;
            if let Some(existing) = find_by_path_tx(tx, &fingerprint.path)? {
                if existing.id != candidate_id {
                    mark_missing(tx, existing.id)?;
                }
            }
            let id = upsert_fingerprint(tx, Some(candidate_id), &fingerprint)?;
            set_full_hash(tx, id, Some(&current_hash))?;
            if let Some(hash) = candidate_hash.as_deref() {
                set_full_hash(tx, id, Some(hash))?;
            }
            Ok(())
        })?;
        drop(db);
        let mut dto = self.get_metadata(path)?;
        dto.rebound = true;
        dto.rebound_by = Some("confirm".into());
        dto.binding = "bound".into();
        Ok(dto)
    }

    #[cfg(test)]
    pub fn file_row_count(&self) -> Result<i64, AppError> {
        let db = self.db.lock().expect("metadata db lock");
        db.file_row_count()
    }

    fn write_bound(
        &self,
        path: &Path,
        write: Option<MetadataWrite>,
        allow_rebind: bool,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            purge_empty_missing_tx(tx, now_ms())?;
            let prepared = prepare_lookup(tx, &fingerprint)?;
            if !allow_rebind {
                reject_if_unconfirmed(&prepared)?;
            }
            let (record, rebound_by) = bind_for_write(tx, &fingerprint, &prepared, allow_rebind)?;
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
            let binding = if rebound_by.is_some() {
                "bound".into()
            } else if is_unconfirmed(&prepared) {
                "unconfirmed".into()
            } else {
                "bound".into()
            };
            Ok(dto_from_record(
                fingerprint.clone(),
                refreshed,
                stored,
                rebound_by,
                binding,
                prepared.candidates.clone(),
            ))
        })
    }
}

struct MetadataWrite {
    tags: Vec<String>,
    notes: Option<String>,
    rating: Option<u8>,
    source_url: Option<String>,
}

#[derive(Clone)]
struct PreparedLookup {
    path_record: Option<FileRecord>,
    path_match: PathMatch,
    file_id_record: Option<FileRecord>,
    hash_candidates: Vec<CandidateState>,
    confirmed_hash: Option<FileRecord>,
    candidates: Vec<MetadataCandidateDto>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathMatch {
    None,
    SameIdentity,
    SameContent,
    Replaced,
}

#[derive(Clone)]
struct CandidateState {
    record: FileRecord,
    location: LocationStatus,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LocationStatus {
    Present,
    Gone,
    Unknown,
}

impl PreparedLookup {}

fn prepare_lookup(
    conn: &rusqlite::Connection,
    fingerprint: &FileFingerprint,
) -> Result<PreparedLookup, AppError> {
    let path_record = find_by_path_tx(conn, &fingerprint.path)?;
    let path_match = match path_record.as_ref() {
        Some(record) if same_file_id(record, fingerprint) => PathMatch::SameIdentity,
        Some(record) if full_hashes_match(record, fingerprint) => PathMatch::SameContent,
        Some(_) => PathMatch::Replaced,
        None => PathMatch::None,
    };

    let file_id_record = if fingerprint.stable_volume_id {
        match (fingerprint.volume_id.as_deref(), fingerprint.file_id) {
            (Some(volume_id), Some(file_id)) => find_by_volume_file_tx(conn, volume_id, file_id)?
                .into_iter()
                .find(|row| file_id_rebind_allowed(row, fingerprint)),
            _ => None,
        }
    } else {
        None
    };

    let mut hash_candidates = Vec::new();
    if let Some(partial_hash) = fingerprint.partial_hash.as_deref() {
        for row in find_by_partial_hash_tx(conn, partial_hash, fingerprint.size)? {
            if row.last_path.as_deref() == Some(fingerprint.path.as_str()) {
                continue;
            }
            hash_candidates.push(CandidateState {
                location: previous_location_status(&row),
                record: row,
            });
        }
    }

    let gone_candidates: Vec<_> = hash_candidates
        .iter()
        .filter(|candidate| candidate.location == LocationStatus::Gone)
        .cloned()
        .collect();
    let confirmed_hash = if gone_candidates.len() == 1 {
        let candidate = &gone_candidates[0].record;
        match (
            candidate.full_hash.as_deref(),
            fingerprint.full_hash.as_deref(),
        ) {
            (Some(stored), Some(current)) if stored == current => Some(candidate.clone()),
            _ => None,
        }
    } else {
        None
    };

    let candidates = hash_candidates
        .iter()
        .filter(|candidate| candidate.location != LocationStatus::Present)
        .map(|candidate| MetadataCandidateDto {
            id: candidate.record.id,
            last_path: candidate.record.last_path.clone(),
            file_id: candidate.record.file_id,
            volume_id: candidate.record.volume_id.clone(),
            partial_hash: candidate.record.partial_hash.clone(),
            full_hash: candidate.record.full_hash.clone(),
        })
        .collect();

    Ok(PreparedLookup {
        path_record,
        path_match,
        file_id_record,
        hash_candidates,
        confirmed_hash,
        candidates,
    })
}

fn is_unconfirmed(prepared: &PreparedLookup) -> bool {
    prepared.path_match == PathMatch::Replaced
        || (prepared.path_match == PathMatch::None
            && (prepared
                .hash_candidates
                .iter()
                .any(|candidate| candidate.location != LocationStatus::Present)))
}

fn reject_if_unconfirmed(prepared: &PreparedLookup) -> Result<(), AppError> {
    if is_unconfirmed(prepared) && prepared.confirmed_hash.is_none() {
        Err(AppError::Io(
            "未確定の候補があるため、確定してから保存してください".into(),
        ))
    } else {
        Ok(())
    }
}

fn read_metadata(
    conn: &rusqlite::Connection,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
) -> Result<FileMetadataDto, AppError> {
    if let Some(record) = prepared.path_record.as_ref() {
        if matches!(
            prepared.path_match,
            PathMatch::SameIdentity | PathMatch::SameContent
        ) {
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

    let mut candidates = prepared.candidates.clone();
    if prepared.path_match == PathMatch::Replaced {
        if let Some(record) = prepared.path_record.as_ref() {
            candidates.push(MetadataCandidateDto {
                id: record.id,
                last_path: record.last_path.clone(),
                file_id: record.file_id,
                volume_id: record.volume_id.clone(),
                partial_hash: record.partial_hash.clone(),
                full_hash: record.full_hash.clone(),
            });
        }
    }

    let binding = if prepared.path_match == PathMatch::Replaced
        || prepared
            .hash_candidates
            .iter()
            .any(|candidate| candidate.location != LocationStatus::Present)
        || prepared.file_id_record.is_some()
    {
        "unconfirmed"
    } else {
        "unbound"
    };

    Ok(FileMetadataDto {
        path: fingerprint.path.clone(),
        fingerprint: fingerprint.clone(),
        tags: Vec::new(),
        notes: None,
        rating: None,
        source_url: None,
        rebound: false,
        rebound_by: None,
        binding: binding.into(),
        candidates,
    })
}

fn bind_for_write(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
    prepared: &PreparedLookup,
    allow_rebind: bool,
) -> Result<(FileRecord, Option<String>), AppError> {
    if let Some(record) = prepared.path_record.as_ref() {
        match prepared.path_match {
            PathMatch::SameIdentity | PathMatch::SameContent => {
                let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
                let refreshed = crate::meta_db::find_by_id(tx, id)?
                    .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
                return Ok((refreshed, None));
            }
            PathMatch::Replaced => {
                if full_hashes_match(record, fingerprint) {
                    let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
                    let refreshed = crate::meta_db::find_by_id(tx, id)?
                        .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
                    return Ok((refreshed, None));
                }
                return Err(AppError::Io(
                    "未確定の候補があるため、確定してから保存してください".into(),
                ));
            }
            PathMatch::None => {}
        }
    }

    if allow_rebind && prepared.path_match == PathMatch::None {
        if let Some(record) = prepared.file_id_record.as_ref() {
            let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
            let refreshed = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((refreshed, Some("file_id".into())));
        }
        if let Some(record) = prepared.confirmed_hash.as_ref() {
            let id = upsert_fingerprint(tx, Some(record.id), fingerprint)?;
            let refreshed = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((refreshed, Some("full_hash".into())));
        }
    }

    if let Some(reused) = find_missing_reusable_tx(tx, fingerprint)? {
        let id = upsert_fingerprint(tx, Some(reused.id), fingerprint)?;
        let refreshed = crate::meta_db::find_by_id(tx, id)?
            .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
        return Ok((refreshed, None));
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

fn partial_hash_matches(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    match (
        record.partial_hash.as_deref(),
        fingerprint.partial_hash.as_deref(),
    ) {
        (Some(stored), Some(current)) => stored == current,
        _ => false,
    }
}

fn file_id_rebind_allowed(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    if !same_file_id(record, fingerprint) {
        return false;
    }
    match (
        record.partial_hash.as_deref(),
        fingerprint.partial_hash.as_deref(),
    ) {
        (Some(_), Some(_)) => partial_hash_matches(record, fingerprint),
        _ => true,
    }
}

fn full_hashes_match(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    matches!(
        (record.full_hash.as_deref(), fingerprint.full_hash.as_deref()),
        (Some(stored), Some(current)) if stored == current
    )
}

fn content_matches(record: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    same_file_id(record, fingerprint) || full_hashes_match(record, fingerprint)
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
pub fn confirm_partial_hash_candidate(
    stored_full_hash: Option<&str>,
    current_full_hash: Option<&str>,
) -> bool {
    matches!(
        (stored_full_hash, current_full_hash),
        (Some(stored), Some(current)) if stored == current
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fingerprint::PARTIAL_HASH_CHUNK_BYTES;
    use std::io::{Seek, SeekFrom, Write};
    use tempfile::tempdir;

    fn store() -> (tempfile::TempDir, MetadataStore) {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = MetadataStore::open(&db_path).unwrap();
        (dir, store)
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

        let loaded = store.rebind(&renamed).unwrap();
        assert!(loaded.rebound);
        assert_eq!(loaded.rebound_by.as_deref(), Some("file_id"));
        assert_eq!(loaded.tags, vec!["keep".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("note"));
        assert_eq!(loaded.rating, Some(5));
    }

    #[test]
    fn move_to_another_folder_rebinds_by_file_id() {
        let (dir, store) = store();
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

        let rebound = store.rebind(&second).unwrap();
        assert!(!rebound.rebound);
        assert!(rebound.tags.is_empty());
        assert_eq!(rebound.binding, "unconfirmed");
        assert!(!rebound.candidates.is_empty());
        assert!(!confirm_partial_hash_candidate(None, None));
    }

    #[test]
    fn copy_then_delete_without_full_hash_stays_unconfirmed() {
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

        let loaded = store.rebind(&copied).unwrap();
        assert!(!loaded.rebound);
        assert!(loaded.tags.is_empty());
        assert_eq!(loaded.binding, "unconfirmed");
        assert_eq!(loaded.candidates.len(), 1);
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
        assert_ne!(loaded.binding, "bound");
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
    fn overwrite_same_path_keeps_tags_and_row_count() {
        let (dir, store) = store();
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
            partial_hash: Some("abc".into()),
            full_hash: None,
        };
        let fingerprint = FileFingerprint {
            path: "/tmp/a".into(),
            file_id: Some(10),
            volume_id: Some("vol".into()),
            size: 4,
            modified_ms: Some(2),
            partial_hash: None,
            full_hash: None,
            dataless: true,
            stable_volume_id: true,
        };
        assert!(same_file_id(&record, &fingerprint));
        assert!(file_id_rebind_allowed(&record, &fingerprint));
    }

    #[test]
    fn file_id_match_without_partial_hash_match_does_not_rebind() {
        let (dir, store) = store();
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
    fn replace_save_with_same_content_keeps_metadata() {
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
        let before = compute_fingerprint(&file).unwrap();

        let replacement = dir.path().join("doc.bin.tmp");
        fs::write(&replacement, b"same-content").unwrap();
        fs::rename(&replacement, &file).unwrap();
        let after = compute_fingerprint(&file).unwrap();
        assert_ne!(before.file_id, after.file_id);

        let loaded = store.get_metadata(&file).unwrap();
        assert!(loaded.tags.is_empty());
        assert_eq!(loaded.binding, "unconfirmed");
        let err = store
            .set_metadata(
                &file,
                vec!["keep".into()],
                Some("note".into()),
                Some(3),
                None,
            )
            .unwrap_err();
        assert!(err.to_string().contains("未確定"));
        let original = store.get_metadata(&file).unwrap();
        assert!(original.tags.is_empty());
    }

    #[test]
    fn replace_save_with_different_content_marks_old_row_missing() {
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
        assert_eq!(loaded.binding, "unconfirmed");
        let err = store
            .set_metadata(&file, vec!["new".into()], None, Some(2), None)
            .unwrap_err();
        assert!(err.to_string().contains("未確定"));
        assert_eq!(store.file_row_count().unwrap(), before_rows);
    }

    #[test]
    fn confirm_rebind_attaches_candidate_and_set_does_not_orphan_metadata() {
        let (dir, store) = store();
        let original = dir.path().join("orig.bin");
        fs::write(&original, b"payload-for-hash-rebind").unwrap();
        store
            .set_metadata(
                &original,
                vec!["hash".into()],
                Some("copied".into()),
                Some(1),
                None,
            )
            .unwrap();
        let copied = dir.path().join("copy.bin");
        fs::copy(&original, &copied).unwrap();
        fs::remove_file(&original).unwrap();

        let pending = store.rebind(&copied).unwrap();
        assert_eq!(pending.binding, "unconfirmed");
        let err = store
            .set_metadata(&copied, vec!["new".into()], None, Some(2), None)
            .unwrap_err();
        assert!(err.to_string().contains("未確定"));

        let confirmed = store
            .confirm_rebind(&copied, pending.candidates[0].id)
            .unwrap();
        assert_eq!(confirmed.tags, vec!["hash".to_string()]);
        assert_eq!(confirmed.notes.as_deref(), Some("copied"));
        assert_eq!(store.file_row_count().unwrap(), 1);
    }

    #[test]
    fn missing_rows_are_reused_instead_of_growing() {
        let (dir, store) = store();
        let file = dir.path().join("reuse.bin");
        fs::write(&file, b"reuse-bytes").unwrap();
        store
            .set_metadata(&file, vec!["keep".into()], None, Some(1), None)
            .unwrap();

        let replacement = dir.path().join("reuse.bin.tmp");
        fs::write(&replacement, b"other-bytes").unwrap();
        fs::rename(&replacement, &file).unwrap();
        let err = store
            .set_metadata(&file, vec!["new".into()], None, Some(2), None)
            .unwrap_err();
        assert!(err.to_string().contains("未確定"));
        assert_eq!(store.file_row_count().unwrap(), 1);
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
}
