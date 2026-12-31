use crate::error::AppError;
use crate::fingerprint::FileFingerprint;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Serialize;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const SCHEMA_VERSION: i32 = 3;
pub const MISSING_EMPTY_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

const MIGRATION_V3: &str = r#"
ALTER TABLE files ADD COLUMN birth_ns INTEGER;
ALTER TABLE files ADD COLUMN origin_path TEXT;
UPDATE files SET origin_path = last_path WHERE origin_path IS NULL;
"#;

const FILE_COLUMNS: &str = "id, last_path, origin_path, file_id, volume_id, size, modified_ms, birth_ns, partial_hash, full_hash, updated_at_ms";

const MIGRATION_V2: &str = r#"
DROP INDEX IF EXISTS idx_files_volume_file;
CREATE INDEX IF NOT EXISTS idx_files_volume_file ON files(volume_id, file_id);
"#;

const MIGRATION_V1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS files (
    id INTEGER PRIMARY KEY,
    last_path TEXT,
    file_id INTEGER,
    volume_id TEXT,
    size INTEGER NOT NULL,
    modified_ms INTEGER,
    partial_hash TEXT,
    full_hash TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_files_volume_file
    ON files(volume_id, file_id)
    WHERE volume_id IS NOT NULL AND file_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_files_partial_hash ON files(partial_hash);
CREATE INDEX IF NOT EXISTS idx_files_last_path ON files(last_path);

CREATE TABLE IF NOT EXISTS file_metadata (
    file_row_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    notes TEXT,
    rating INTEGER CHECK (rating IS NULL OR (rating >= 0 AND rating <= 5)),
    source_url TEXT
);

CREATE TABLE IF NOT EXISTS tags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS file_tags (
    file_row_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (file_row_id, tag_id)
);
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    pub id: i64,
    pub last_path: Option<String>,
    pub origin_path: Option<String>,
    pub file_id: Option<u64>,
    pub volume_id: Option<String>,
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub birth_ns: Option<u64>,
    pub partial_hash: Option<String>,
    pub full_hash: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMetadata {
    pub tags: Vec<String>,
    pub notes: Option<String>,
    pub rating: Option<u8>,
    pub source_url: Option<String>,
}

pub struct MetaDb {
    conn: Connection,
}

impl MetaDb {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(AppError::from_io)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        configure(&conn)?;
        migrate(&conn)?;
        let db = Self { conn };
        if db.schema_version()? != SCHEMA_VERSION {
            return Err(AppError::Io("スキーマバージョンが一致しません".into()));
        }
        if !db.has_full_hash_column()? {
            return Err(AppError::Io("full_hash 列がありません".into()));
        }
        if !db.has_column("birth_ns")? {
            return Err(AppError::Io("birth_ns 列がありません".into()));
        }
        if !db.has_column("origin_path")? {
            return Err(AppError::Io("origin_path 列がありません".into()));
        }
        Ok(db)
    }

    fn has_column(&self, name: &str) -> Result<bool, AppError> {
        let mut stmt = self
            .conn
            .prepare("PRAGMA table_info(files)")
            .map_err(db_err)?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(db_err)?;
        for col in names {
            if col.map_err(db_err)? == name {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn schema_version(&self) -> Result<i32, AppError> {
        current_version(&self.conn)
    }

    pub fn has_full_hash_column(&self) -> Result<bool, AppError> {
        let mut stmt = self
            .conn
            .prepare("PRAGMA table_info(files)")
            .map_err(db_err)?;
        let names = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(db_err)?;
        for name in names {
            if name.map_err(db_err)? == "full_hash" {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn with_tx<T>(
        &mut self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let tx = self.conn.transaction().map_err(db_err)?;
        let value = f(&tx)?;
        tx.commit().map_err(db_err)?;
        Ok(value)
    }

    pub fn with_read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        f(&self.conn)
    }

    #[cfg(test)]
    pub fn index_sql(&self, name: &str) -> Result<Option<String>, AppError> {
        self.conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)
    }

    #[cfg(test)]
    pub fn file_row_count(&self) -> Result<i64, AppError> {
        self.conn
            .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
            .map_err(db_err)
    }

    #[cfg(test)]
    pub fn find_by_path(&self, path: &str) -> Result<Option<FileRecord>, AppError> {
        find_by_path(&self.conn, path)
    }

    #[cfg(test)]
    pub fn find_by_id_for_test(&self, id: i64) -> Result<Option<FileRecord>, AppError> {
        find_by_id(&self.conn, id)
    }

    #[cfg(test)]
    pub fn load_metadata_for_test(&self, id: i64) -> Result<StoredMetadata, AppError> {
        load_metadata(&self.conn, id)
    }

    #[cfg(test)]
    pub fn missing_row_count_for_test(&self) -> Result<i64, AppError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM files WHERE last_path IS NULL",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)
    }
}

#[cfg(test)]
fn find_by_path(conn: &Connection, path: &str) -> Result<Option<FileRecord>, AppError> {
    conn.query_row(
        &format!("SELECT {FILE_COLUMNS} FROM files WHERE last_path = ?1"),
        params![path],
        row_to_record,
    )
    .optional()
    .map_err(db_err)
}

pub fn find_by_path_tx(conn: &Connection, path: &str) -> Result<Option<FileRecord>, AppError> {
    conn.query_row(
        &format!("SELECT {FILE_COLUMNS} FROM files WHERE last_path = ?1"),
        params![path],
        row_to_record,
    )
    .optional()
    .map_err(db_err)
}

/// Bound rows whose `last_path` is exactly `prefix` or a descendant of it.
/// Uses `idx_files_last_path` with a range scan instead of reading every row.
/// `/` is the child separator and `0` is the next ASCII byte, so
/// `prefix/…` is exactly `[prefix/, prefix0)`.
pub fn bound_under_range(prefix: &str) -> (String, String, String) {
    let prefix = prefix.trim_end_matches('/').to_string();
    let lower = format!("{prefix}/");
    let upper = format!("{prefix}0");
    (prefix, lower, upper)
}

pub fn find_bound_under_tx(conn: &Connection, prefix: &str) -> Result<Vec<FileRecord>, AppError> {
    let (exact, lower, upper) = bound_under_range(prefix);
    query_records(
        conn,
        &format!(
            "SELECT {FILE_COLUMNS} FROM files
             WHERE last_path = ?1
                OR (last_path >= ?2 AND last_path < ?3)"
        ),
        params![exact, lower, upper],
    )
}

pub fn find_by_volume_file_tx(
    conn: &Connection,
    volume_id: &str,
    file_id: u64,
) -> Result<Vec<FileRecord>, AppError> {
    query_records(
        conn,
        &format!("SELECT {FILE_COLUMNS} FROM files WHERE volume_id = ?1 AND file_id = ?2"),
        params![volume_id, file_id as i64],
    )
}

pub fn find_by_partial_hash_tx(
    conn: &Connection,
    partial_hash: &str,
    size: u64,
) -> Result<Vec<FileRecord>, AppError> {
    query_records(
        conn,
        &format!("SELECT {FILE_COLUMNS} FROM files WHERE partial_hash = ?1 AND size = ?2"),
        params![partial_hash, size as i64],
    )
}

pub fn find_missing_by_partial_hash_tx(
    conn: &Connection,
    partial_hash: &str,
    size: u64,
) -> Result<Vec<FileRecord>, AppError> {
    Ok(find_by_partial_hash_tx(conn, partial_hash, size)?
        .into_iter()
        .filter(|row| row.last_path.is_none())
        .collect())
}

pub fn purge_empty_missing_tx(tx: &Transaction<'_>, now: i64) -> Result<(), AppError> {
    tx.execute(
        "DELETE FROM files
         WHERE last_path IS NULL
           AND updated_at_ms < ?1
           AND id NOT IN (
             SELECT file_row_id FROM file_metadata
             WHERE notes IS NOT NULL OR rating IS NOT NULL OR source_url IS NOT NULL
           )
           AND id NOT IN (SELECT file_row_id FROM file_tags)",
        params![now - MISSING_EMPTY_TTL_MS],
    )
    .map_err(db_err)?;
    Ok(())
}

fn query_records<P: rusqlite::Params>(
    conn: &Connection,
    sql: &str,
    params: P,
) -> Result<Vec<FileRecord>, AppError> {
    let mut stmt = conn.prepare(sql).map_err(db_err)?;
    let rows = stmt.query_map(params, row_to_record).map_err(db_err)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_err)?);
    }
    Ok(out)
}

pub fn find_by_id(conn: &Connection, id: i64) -> Result<Option<FileRecord>, AppError> {
    conn.query_row(
        &format!("SELECT {FILE_COLUMNS} FROM files WHERE id = ?1"),
        params![id],
        row_to_record,
    )
    .optional()
    .map_err(db_err)
}

pub fn load_metadata_tx(conn: &Connection, file_row_id: i64) -> Result<StoredMetadata, AppError> {
    load_metadata(conn, file_row_id)
}

pub fn configure(conn: &Connection) -> Result<(), AppError> {
    conn.pragma_update(None, "foreign_keys", true)
        .map_err(db_err)?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(db_err)?;
    conn.pragma_update(None, "synchronous", "NORMAL")
        .map_err(db_err)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(db_err)?;
    Ok(())
}

pub fn migrate(conn: &Connection) -> Result<(), AppError> {
    let mut current = current_version(conn)?;
    if current < 1 {
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        tx.execute_batch(MIGRATION_V1).map_err(db_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at_ms) VALUES (?1, ?2)",
            params![1, now_ms()],
        )
        .map_err(db_err)?;
        tx.pragma_update(None, "user_version", 1).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        current = 1;
    }
    if current < 2 {
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        tx.execute_batch(MIGRATION_V2).map_err(db_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at_ms) VALUES (?1, ?2)",
            params![2, now_ms()],
        )
        .map_err(db_err)?;
        tx.pragma_update(None, "user_version", 2).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        current = 2;
    }
    if current < 3 {
        let tx = conn.unchecked_transaction().map_err(db_err)?;
        tx.execute_batch(MIGRATION_V3).map_err(db_err)?;
        tx.execute(
            "INSERT OR REPLACE INTO schema_migrations(version, applied_at_ms) VALUES (?1, ?2)",
            params![3, now_ms()],
        )
        .map_err(db_err)?;
        tx.pragma_update(None, "user_version", 3).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        current = 3;
    }
    if current > SCHEMA_VERSION {
        return Err(AppError::Io(format!(
            "未対応のDBスキーマバージョンです: {current}"
        )));
    }
    Ok(())
}

fn current_version(conn: &Connection) -> Result<i32, AppError> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(db_err)
}

pub fn upsert_fingerprint(
    tx: &Transaction<'_>,
    existing_id: Option<i64>,
    fingerprint: &FileFingerprint,
) -> Result<i64, AppError> {
    let now = now_ms();
    if let Some(id) = existing_id {
        clear_last_path_except(tx, &fingerprint.path, Some(id))?;
        tx.execute(
            "UPDATE files SET last_path = ?1, origin_path = ?1, file_id = ?2, volume_id = ?3, size = ?4,
             modified_ms = ?5, birth_ns = ?6, partial_hash = COALESCE(?7, partial_hash), updated_at_ms = ?8
             WHERE id = ?9",
            params![
                fingerprint.path,
                fingerprint.file_id.map(|v| v as i64),
                fingerprint.volume_id,
                fingerprint.size as i64,
                fingerprint.modified_ms.map(|v| v as i64),
                fingerprint.created_ns.map(|v| v as i64),
                fingerprint.partial_hash,
                now,
                id
            ],
        )
        .map_err(db_err)?;
        ensure_metadata_row(tx, id)?;
        Ok(id)
    } else {
        tx.execute(
            "INSERT INTO files(last_path, origin_path, file_id, volume_id, size, modified_ms, birth_ns, partial_hash,
             full_hash, created_at_ms, updated_at_ms)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?8)",
            params![
                fingerprint.path,
                fingerprint.file_id.map(|v| v as i64),
                fingerprint.volume_id,
                fingerprint.size as i64,
                fingerprint.modified_ms.map(|v| v as i64),
                fingerprint.created_ns.map(|v| v as i64),
                fingerprint.partial_hash,
                now
            ],
        )
        .map_err(db_err)?;
        let id = tx.last_insert_rowid();
        clear_last_path_except(tx, &fingerprint.path, Some(id))?;
        ensure_metadata_row(tx, id)?;
        Ok(id)
    }
}

pub fn mark_missing(tx: &Transaction<'_>, file_row_id: i64) -> Result<(), AppError> {
    let Some(record) = find_by_id(tx, file_row_id)? else {
        return Ok(());
    };
    if record.last_path.is_none() {
        merge_duplicate_missing_tx(tx, file_row_id)?;
        return Ok(());
    }
    let origin = record
        .origin_path
        .clone()
        .or(record.last_path.clone())
        .unwrap_or_default();
    tx.execute(
        "UPDATE files SET last_path = NULL, origin_path = COALESCE(origin_path, ?1), updated_at_ms = ?2 WHERE id = ?3",
        params![origin, now_ms(), file_row_id],
    )
    .map_err(db_err)?;
    merge_duplicate_missing_tx(tx, file_row_id)?;
    Ok(())
}

fn merge_duplicate_missing_tx(tx: &Transaction<'_>, file_row_id: i64) -> Result<(), AppError> {
    let Some(record) = find_by_id(tx, file_row_id)? else {
        return Ok(());
    };
    if record.last_path.is_some() {
        return Ok(());
    }
    let Some(origin_path) = record.origin_path.as_deref() else {
        return Ok(());
    };
    let Some(partial_hash) = record.partial_hash.as_deref() else {
        return Ok(());
    };
    let metadata = load_metadata(tx, file_row_id)?;
    let duplicates = query_records(
        tx,
        &format!(
            "SELECT {FILE_COLUMNS} FROM files
             WHERE last_path IS NULL AND origin_path = ?1 AND partial_hash = ?2 AND id != ?3
             ORDER BY updated_at_ms DESC, id DESC"
        ),
        params![origin_path, partial_hash, file_row_id],
    )?;
    for duplicate in duplicates {
        if load_metadata(tx, duplicate.id)? != metadata {
            continue;
        }
        // Keep the newer missing row and drop the older duplicate only when metadata matches.
        let drop_id = if record.updated_at_ms > duplicate.updated_at_ms
            || (record.updated_at_ms == duplicate.updated_at_ms && record.id > duplicate.id)
        {
            duplicate.id
        } else {
            record.id
        };
        tx.execute("DELETE FROM files WHERE id = ?1", params![drop_id])
            .map_err(db_err)?;
        if drop_id == file_row_id {
            return Ok(());
        }
    }
    Ok(())
}

fn clear_last_path_except(
    tx: &Transaction<'_>,
    path: &str,
    keep_id: Option<i64>,
) -> Result<(), AppError> {
    let ids = {
        let mut stmt = tx
            .prepare("SELECT id FROM files WHERE last_path = ?1 AND (?2 IS NULL OR id != ?2)")
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![path, keep_id], |row| row.get::<_, i64>(0))
            .map_err(db_err)?;
        let mut ids = Vec::new();
        for row in rows {
            ids.push(row.map_err(db_err)?);
        }
        ids
    };
    for id in ids {
        mark_missing(tx, id)?;
    }
    Ok(())
}

pub fn set_full_hash(
    tx: &Transaction<'_>,
    file_row_id: i64,
    full_hash: Option<&str>,
) -> Result<(), AppError> {
    tx.execute(
        "UPDATE files SET full_hash = ?1, updated_at_ms = ?2 WHERE id = ?3",
        params![full_hash, now_ms(), file_row_id],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn save_metadata(
    tx: &Transaction<'_>,
    file_row_id: i64,
    tags: &[String],
    notes: Option<&str>,
    rating: Option<u8>,
    source_url: Option<&str>,
) -> Result<(), AppError> {
    validate_rating(rating)?;
    let source_url = normalize_source_url(source_url)?;
    ensure_metadata_row(tx, file_row_id)?;
    tx.execute(
        "UPDATE file_metadata SET notes = ?1, rating = ?2, source_url = ?3 WHERE file_row_id = ?4",
        params![
            notes,
            rating.map(|v| v as i64),
            source_url.as_deref(),
            file_row_id
        ],
    )
    .map_err(db_err)?;
    tx.execute(
        "DELETE FROM file_tags WHERE file_row_id = ?1",
        params![file_row_id],
    )
    .map_err(db_err)?;
    for tag in normalize_tags(tags) {
        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?1)", params![tag])
            .map_err(db_err)?;
        let tag_id: i64 = tx
            .query_row("SELECT id FROM tags WHERE name = ?1", params![tag], |row| {
                row.get(0)
            })
            .map_err(db_err)?;
        tx.execute(
            "INSERT OR IGNORE INTO file_tags(file_row_id, tag_id) VALUES (?1, ?2)",
            params![file_row_id, tag_id],
        )
        .map_err(db_err)?;
    }
    Ok(())
}

pub fn validate_rating(rating: Option<u8>) -> Result<(), AppError> {
    match rating {
        Some(value) if value > 5 => Err(AppError::Io("評価は0から5の範囲です".into())),
        _ => Ok(()),
    }
}

pub fn normalize_source_url(source_url: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(raw) = source_url else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if is_http_url(trimmed) {
        Ok(Some(trimmed.to_string()))
    } else {
        Err(AppError::Io(
            "参照元URLは http または https のみ保存できます".into(),
        ))
    }
}

pub fn is_http_url(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.is_empty() && !host.contains(char::is_whitespace) && !value.contains(char::is_whitespace)
}

const TAGS_FOR_PATHS_CHUNK: usize = 400;

/// Load tags for many `last_path` values without fingerprinting each file.
/// Chunks the `IN` list so a 10,000-item folder stays within SQLite limits.
pub fn tags_for_last_paths(
    conn: &Connection,
    paths: &[String],
) -> Result<std::collections::HashMap<String, Vec<String>>, AppError> {
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    if paths.is_empty() {
        return Ok(out);
    }
    for chunk in paths.chunks(TAGS_FOR_PATHS_CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT files.last_path, tags.name
             FROM files
             INNER JOIN file_tags ON file_tags.file_row_id = files.id
             INNER JOIN tags ON tags.id = file_tags.tag_id
             WHERE files.last_path IN ({placeholders})
             ORDER BY files.last_path, tags.name"
        );
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let params: Vec<&dyn rusqlite::types::ToSql> = chunk
            .iter()
            .map(|path| path as &dyn rusqlite::types::ToSql)
            .collect();
        let rows = stmt
            .query_map(params.as_slice(), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(db_err)?;
        for row in rows {
            let (path, tag) = row.map_err(db_err)?;
            out.entry(path).or_default().push(tag);
        }
    }
    Ok(out)
}

pub fn add_tags_tx(
    tx: &Transaction<'_>,
    file_row_id: i64,
    tags: &[String],
) -> Result<(), AppError> {
    ensure_metadata_row(tx, file_row_id)?;
    for tag in normalize_tags(tags) {
        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?1)", params![tag])
            .map_err(db_err)?;
        let tag_id: i64 = tx
            .query_row("SELECT id FROM tags WHERE name = ?1", params![tag], |row| {
                row.get(0)
            })
            .map_err(db_err)?;
        tx.execute(
            "INSERT OR IGNORE INTO file_tags(file_row_id, tag_id) VALUES (?1, ?2)",
            params![file_row_id, tag_id],
        )
        .map_err(db_err)?;
    }
    tx.execute(
        "UPDATE files SET updated_at_ms = ?1 WHERE id = ?2",
        params![now_ms(), file_row_id],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn remove_tags_tx(
    tx: &Transaction<'_>,
    file_row_id: i64,
    tags: &[String],
) -> Result<(), AppError> {
    for tag in normalize_tags(tags) {
        tx.execute(
            "DELETE FROM file_tags
             WHERE file_row_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
            params![file_row_id, tag],
        )
        .map_err(db_err)?;
    }
    tx.execute(
        "UPDATE files SET updated_at_ms = ?1 WHERE id = ?2",
        params![now_ms(), file_row_id],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn list_all_tags(conn: &Connection) -> Result<Vec<String>, AppError> {
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT tags.name FROM tags
             INNER JOIN file_tags ON file_tags.tag_id = tags.id
             ORDER BY tags.name",
        )
        .map_err(db_err)?;
    let tags = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(tags)
}

pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for tag in tags {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn ensure_metadata_row(tx: &Transaction<'_>, file_row_id: i64) -> Result<(), AppError> {
    tx.execute(
        "INSERT OR IGNORE INTO file_metadata(file_row_id, notes, rating, source_url)
         VALUES (?1, NULL, NULL, NULL)",
        params![file_row_id],
    )
    .map_err(db_err)?;
    Ok(())
}

fn load_metadata(conn: &Connection, file_row_id: i64) -> Result<StoredMetadata, AppError> {
    let (notes, rating, source_url) = conn
        .query_row(
            "SELECT notes, rating, source_url FROM file_metadata WHERE file_row_id = ?1",
            params![file_row_id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()
        .map_err(db_err)?
        .unwrap_or((None, None, None));

    let mut stmt = conn
        .prepare(
            "SELECT tags.name FROM file_tags
             JOIN tags ON tags.id = file_tags.tag_id
             WHERE file_tags.file_row_id = ?1
             ORDER BY tags.name",
        )
        .map_err(db_err)?;
    let tags = stmt
        .query_map(params![file_row_id], |row| row.get::<_, String>(0))
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;

    Ok(StoredMetadata {
        tags,
        notes,
        rating: rating.map(|v| v as u8),
        source_url,
    })
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRecord> {
    Ok(FileRecord {
        id: row.get(0)?,
        last_path: row.get(1)?,
        origin_path: row.get(2)?,
        file_id: row.get::<_, Option<i64>>(3)?.map(|v| v as u64),
        volume_id: row.get(4)?,
        size: row.get::<_, i64>(5)? as u64,
        modified_ms: row.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        birth_ns: row.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        partial_hash: row.get(8)?,
        full_hash: row.get(9)?,
        updated_at_ms: row.get(10)?,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn db_err(err: rusqlite::Error) -> AppError {
    AppError::Io(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn creates_db_and_applies_migrations() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("metadata.sqlite");
        let db = MetaDb::open(&path).unwrap();
        assert!(path.exists());
        assert_eq!(db.schema_version().unwrap(), SCHEMA_VERSION);
        assert!(db.has_full_hash_column().unwrap());

        let reopened = MetaDb::open(&path).unwrap();
        assert_eq!(reopened.schema_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn failed_transaction_does_not_persist_partial_writes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        let err = db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(last_path, size, created_at_ms, updated_at_ms)
                 VALUES ('/tmp/a', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            Err::<(), _>(AppError::Io("boom".into()))
        });
        assert!(err.is_err());
        let found = db.find_by_path("/tmp/a").unwrap();
        assert!(found.is_none());
    }

    #[test]
    fn bound_under_range_uses_last_path_index() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let db = MetaDb::open(&path).unwrap();
        let (exact, lower, upper) = bound_under_range("/lib/album");
        assert_eq!(exact, "/lib/album");
        assert_eq!(lower, "/lib/album/");
        assert_eq!(upper, "/lib/album0");

        let plan = db
            .with_read(|conn| {
                let mut stmt = conn
                    .prepare(
                        "EXPLAIN QUERY PLAN
                         SELECT id FROM files
                         WHERE last_path = ?1
                            OR (last_path >= ?2 AND last_path < ?3)",
                    )
                    .map_err(db_err)?;
                let rows = stmt
                    .query_map(params![exact, lower, upper], |row| row.get::<_, String>(3))
                    .map_err(db_err)?;
                let mut details = Vec::new();
                for row in rows {
                    details.push(row.map_err(db_err)?);
                }
                Ok(details)
            })
            .unwrap();
        let joined = plan.join(" | ");
        assert!(
            joined.contains("idx_files_last_path"),
            "expected last_path index, got {joined}"
        );
        assert!(
            !joined.to_ascii_lowercase().contains("scan files"),
            "range lookup should not scan the files table: {joined}"
        );
    }

    #[test]
    fn bound_under_range_does_not_match_sibling_prefixes() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            for last_path in [
                "/lib/album",
                "/lib/album/a.jpg",
                "/lib/album2/b.jpg",
                "/lib/alb",
            ] {
                tx.execute(
                    "INSERT INTO files(last_path, size, created_at_ms, updated_at_ms)
                     VALUES (?1, 1, 1, 1)",
                    params![last_path],
                )
                .map_err(db_err)?;
            }
            Ok(())
        })
        .unwrap();
        let rows = db
            .with_read(|conn| find_bound_under_tx(conn, "/lib/album"))
            .unwrap();
        let mut paths: Vec<_> = rows.into_iter().filter_map(|row| row.last_path).collect();
        paths.sort();
        assert_eq!(
            paths,
            vec!["/lib/album".to_string(), "/lib/album/a.jpg".to_string()]
        );
    }

    #[test]
    fn marking_missing_keeps_the_row() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(last_path, size, created_at_ms, updated_at_ms)
                 VALUES ('/tmp/keep', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            mark_missing(tx, tx.last_insert_rowid())?;
            Ok(())
        })
        .unwrap();
        assert_eq!(db.file_row_count().unwrap(), 1);
        assert!(db.find_by_path("/tmp/keep").unwrap().is_none());
    }

    #[test]
    fn migrates_version_1_unique_index_to_version_2() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATION_V1).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            let sql: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'idx_files_volume_file'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(sql.to_uppercase().contains("UNIQUE"));
        }

        let db = MetaDb::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 3);
        let sql = db.index_sql("idx_files_volume_file").unwrap().unwrap();
        assert!(!sql.to_uppercase().contains("UNIQUE"));
        assert!(db.has_column("birth_ns").unwrap());
        assert!(db.has_column("origin_path").unwrap());
    }

    #[test]
    fn migrates_version_2_to_version_3() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATION_V1).unwrap();
            conn.execute_batch(MIGRATION_V2).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
        }
        let db = MetaDb::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 3);
        assert!(db.has_column("birth_ns").unwrap());
        assert!(db.has_column("origin_path").unwrap());
    }

    fn seed_legacy_db(path: &Path, version: i32) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(MIGRATION_V1).unwrap();
        if version >= 2 {
            conn.execute_batch(MIGRATION_V2).unwrap();
        }
        conn.execute(
            "INSERT INTO files(last_path, file_id, volume_id, size, modified_ms, partial_hash, full_hash, created_at_ms, updated_at_ms)
             VALUES ('/tmp/legacy.bin', 11, 'vol', 4, 1, 'abc', NULL, 1, 1)",
            [],
        )
        .unwrap();
        let file_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO file_metadata(file_row_id, notes, rating, source_url) VALUES (?1, 'legacy-note', 4, 'https://example.com')",
            params![file_id],
        )
        .unwrap();
        conn.execute("INSERT INTO tags(name) VALUES ('legacy')", [])
            .unwrap();
        let tag_id = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO file_tags(file_row_id, tag_id) VALUES (?1, ?2)",
            params![file_id, tag_id],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
    }

    #[test]
    fn migrates_version_1_with_data_keeps_tags() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        seed_legacy_db(&path, 1);
        let db = MetaDb::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 3);
        let record = db.find_by_path("/tmp/legacy.bin").unwrap().unwrap();
        assert!(record.birth_ns.is_none());
        let stored = db.load_metadata_for_test(record.id).unwrap();
        assert_eq!(stored.tags, vec!["legacy".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("legacy-note"));
        assert_eq!(stored.rating, Some(4));
    }

    #[test]
    fn migrates_version_2_with_data_keeps_tags() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        seed_legacy_db(&path, 2);
        let db = MetaDb::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 3);
        let record = db.find_by_path("/tmp/legacy.bin").unwrap().unwrap();
        let stored = db.load_metadata_for_test(record.id).unwrap();
        assert_eq!(stored.tags, vec!["legacy".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("legacy-note"));
    }

    #[test]
    fn rating_outside_range_is_rejected() {
        assert!(validate_rating(Some(0)).is_ok());
        assert!(validate_rating(Some(5)).is_ok());
        assert!(validate_rating(Some(6)).is_err());
        assert!(validate_rating(None).is_ok());
    }

    #[test]
    fn source_url_accepts_only_http_and_https() {
        assert_eq!(
            normalize_source_url(Some(" https://example.com/a ")).unwrap(),
            Some("https://example.com/a".into())
        );
        assert_eq!(
            normalize_source_url(Some("http://example.com")).unwrap(),
            Some("http://example.com".into())
        );
        assert_eq!(normalize_source_url(Some("")).unwrap(), None);
        assert_eq!(normalize_source_url(None).unwrap(), None);
        assert!(normalize_source_url(Some("javascript:alert(1)")).is_err());
        assert!(normalize_source_url(Some("ftp://example.com")).is_err());
        assert!(normalize_source_url(Some("https://")).is_err());
        assert!(!is_http_url("file:///tmp/a"));
        assert!(!is_http_url("https://"));
        assert!(!is_http_url("http:// example.com"));
    }

    #[test]
    fn list_all_tags_returns_only_tags_in_use() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(id, last_path, size, created_at_ms, updated_at_ms)
                 VALUES (1, '/tmp/a.bin', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            save_metadata(tx, 1, &["旅行".into()], None, None, None)?;
            tx.execute("INSERT INTO tags(name) VALUES ('未使用')", [])
                .map_err(db_err)?;
            Ok(())
        })
        .unwrap();
        let tags = db.with_read(list_all_tags).unwrap();
        assert_eq!(tags, vec!["旅行".to_string()]);
    }

    #[test]
    fn tags_for_last_paths_returns_tags_in_one_lookup() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(id, last_path, size, created_at_ms, updated_at_ms)
                 VALUES (1, '/tmp/a.bin', 1, 1, 1), (2, '/tmp/b.bin', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            save_metadata(tx, 1, &["旅行".into(), "海".into()], None, None, None)?;
            save_metadata(tx, 2, &["仕事".into()], None, None, None)?;
            Ok(())
        })
        .unwrap();
        let tags = db
            .with_read(|conn| {
                tags_for_last_paths(
                    conn,
                    &[
                        "/tmp/a.bin".into(),
                        "/tmp/b.bin".into(),
                        "/tmp/missing.bin".into(),
                    ],
                )
            })
            .unwrap();
        assert_eq!(
            tags.get("/tmp/a.bin").cloned().unwrap_or_default(),
            vec!["旅行".to_string(), "海".to_string()]
        );
        assert_eq!(
            tags.get("/tmp/b.bin").cloned().unwrap_or_default(),
            vec!["仕事".to_string()]
        );
        assert!(!tags.contains_key("/tmp/missing.bin"));
    }

    #[test]
    fn add_and_remove_tags_leave_notes_rating_and_url() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(id, last_path, size, created_at_ms, updated_at_ms)
                 VALUES (1, '/tmp/a.bin', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            save_metadata(
                tx,
                1,
                &["旅行".into()],
                Some("keep-note"),
                Some(4),
                Some("https://example.com/keep"),
            )?;
            add_tags_tx(tx, 1, &["仕事".into(), "旅行".into()])?;
            remove_tags_tx(tx, 1, &["旅行".into()])?;
            Ok(())
        })
        .unwrap();
        let stored = db.load_metadata_for_test(1).unwrap();
        assert_eq!(stored.tags, vec!["仕事".to_string()]);
        assert_eq!(stored.notes.as_deref(), Some("keep-note"));
        assert_eq!(stored.rating, Some(4));
        assert_eq!(
            stored.source_url.as_deref(),
            Some("https://example.com/keep")
        );
    }

    #[test]
    fn lists_distinct_tag_names() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("metadata.sqlite");
        let mut db = MetaDb::open(&path).unwrap();
        db.with_tx(|tx| {
            tx.execute(
                "INSERT INTO files(id, last_path, size, created_at_ms, updated_at_ms)
                 VALUES (1, '/tmp/a.bin', 1, 1, 1)",
                [],
            )
            .map_err(db_err)?;
            save_metadata(tx, 1, &["海".into(), "旅行".into()], None, None, None)
        })
        .unwrap();
        let tags = db.with_read(list_all_tags).unwrap();
        assert_eq!(tags, vec!["旅行".to_string(), "海".to_string()]);
    }
}
