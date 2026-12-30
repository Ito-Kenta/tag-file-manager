use crate::error::AppError;
use crate::fingerprint::{compute_fingerprint, default_metadata_db_path, FileFingerprint};
use crate::meta_db::{
    save_metadata, set_full_hash, upsert_fingerprint, validate_rating, FileRecord, MetaDb,
};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
}

#[derive(Clone)]
pub struct MetadataStore {
    db: Arc<Mutex<MetaDb>>,
}

impl MetadataStore {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        Ok(Self {
            db: Arc::new(Mutex::new(MetaDb::open(path)?)),
        })
    }

    pub fn open_default() -> Result<Self, AppError> {
        Self::open(&default_metadata_db_path())
    }

    pub fn db_path(&self) -> PathBuf {
        self.db
            .lock()
            .expect("metadata db lock")
            .path()
            .to_path_buf()
    }

    pub fn upsert_fingerprint(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.bind_and_load(path, None)
    }

    pub fn get_metadata(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.bind_and_load(path, None)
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
        self.bind_and_load(
            path,
            Some(MetadataWrite {
                tags,
                notes,
                rating,
                source_url,
            }),
        )
    }

    pub fn rebind(&self, path: &Path) -> Result<FileMetadataDto, AppError> {
        self.bind_and_load(path, None)
    }

    pub fn set_full_hash_for_path(
        &self,
        path: &Path,
        full_hash: Option<String>,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let mut db = self.db.lock().expect("metadata db lock");
        db.with_tx(|tx| {
            let (record, _, _) = resolve_record(tx, &fingerprint)?;
            set_full_hash(tx, record.id, full_hash.as_deref())?;
            Ok(())
        })?;
        drop(db);
        self.bind_and_load(path, None)
    }

    fn bind_and_load(
        &self,
        path: &Path,
        write: Option<MetadataWrite>,
    ) -> Result<FileMetadataDto, AppError> {
        let fingerprint = compute_fingerprint(path)?;
        let mut db = self.db.lock().expect("metadata db lock");
        let (record, stored, rebound_by) = db.with_tx(|tx| {
            let (record, rebound_by, _) = resolve_record(tx, &fingerprint)?;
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
            Ok((refreshed, stored, rebound_by))
        })?;

        let mut fingerprint = fingerprint;
        fingerprint.full_hash = record.full_hash.clone();
        Ok(FileMetadataDto {
            path: fingerprint.path.clone(),
            fingerprint,
            tags: stored.tags,
            notes: stored.notes,
            rating: stored.rating,
            source_url: stored.source_url,
            rebound: rebound_by.is_some(),
            rebound_by,
        })
    }
}

struct MetadataWrite {
    tags: Vec<String>,
    notes: Option<String>,
    rating: Option<u8>,
    source_url: Option<String>,
}

fn resolve_record(
    tx: &rusqlite::Transaction<'_>,
    fingerprint: &FileFingerprint,
) -> Result<(FileRecord, Option<String>, bool), AppError> {
    if let Some(existing) = crate::meta_db::find_by_path_tx(tx, &fingerprint.path)? {
        if identity_compatible(&existing, fingerprint) {
            let id = upsert_fingerprint(tx, Some(existing.id), fingerprint)?;
            let record = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((record, None, false));
        }
    }

    if let (Some(volume_id), Some(file_id)) =
        (fingerprint.volume_id.as_deref(), fingerprint.file_id)
    {
        if let Some(existing) = crate::meta_db::find_by_volume_file_tx(tx, volume_id, file_id)? {
            let id = upsert_fingerprint(tx, Some(existing.id), fingerprint)?;
            let record = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((record, Some("file_id".into()), true));
        }
    }

    if let Some(partial_hash) = fingerprint.partial_hash.as_deref() {
        let matches = crate::meta_db::find_by_partial_hash_tx(tx, partial_hash, fingerprint.size)?;
        let candidates: Vec<_> = matches
            .into_iter()
            .filter(|row| row.last_path.as_deref() != Some(fingerprint.path.as_str()))
            .filter(|row| !previous_location_still_holds(row))
            .collect();
        if candidates.len() == 1 {
            let id = upsert_fingerprint(tx, Some(candidates[0].id), fingerprint)?;
            let record = crate::meta_db::find_by_id(tx, id)?
                .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
            return Ok((record, Some("partial_hash".into()), true));
        }
    }

    let id = upsert_fingerprint(tx, None, fingerprint)?;
    let record = crate::meta_db::find_by_id(tx, id)?
        .ok_or_else(|| AppError::Io("メタ情報レコードが見つかりません".into()))?;
    Ok((record, None, false))
}

fn previous_location_still_holds(record: &FileRecord) -> bool {
    let Some(path) = record.last_path.as_deref() else {
        return false;
    };
    let path = Path::new(path);
    if !path.exists() {
        return false;
    }
    let Ok(current) = compute_fingerprint(path) else {
        return false;
    };
    identity_compatible(record, &current)
}

fn identity_compatible(existing: &FileRecord, fingerprint: &FileFingerprint) -> bool {
    match (
        existing.volume_id.as_deref(),
        existing.file_id,
        fingerprint.volume_id.as_deref(),
        fingerprint.file_id,
    ) {
        (Some(ev), Some(ef), Some(fv), Some(ff)) => ev == fv && ef == ff,
        _ => existing.partial_hash == fingerprint.partial_hash && existing.size == fingerprint.size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn store() -> (tempfile::TempDir, MetadataStore) {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("metadata.sqlite");
        let store = MetadataStore::open(&db_path).unwrap();
        (dir, store)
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

        let loaded = store.get_metadata(&renamed).unwrap();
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
        let copy_meta = store.get_metadata(&copied).unwrap();
        assert!(!copy_meta.rebound);
        assert!(copy_meta.tags.is_empty());

        let original_meta = store.get_metadata(&original).unwrap();
        assert_eq!(original_meta.tags, vec!["orig".to_string()]);
        assert_eq!(original_meta.rating, Some(3));
    }

    #[test]
    fn copy_then_delete_rebinds_by_partial_hash() {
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

        let loaded = store.get_metadata(&copied).unwrap();
        assert!(loaded.rebound);
        assert_eq!(loaded.rebound_by.as_deref(), Some("partial_hash"));
        assert_eq!(loaded.tags, vec!["hash".to_string()]);
        assert_eq!(loaded.notes.as_deref(), Some("copied"));
        assert_eq!(
            loaded.source_url.as_deref(),
            Some("https://example.com/src")
        );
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
