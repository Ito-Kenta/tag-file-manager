use crate::error::{AppError, CommandError};
use crate::fingerprint::FileFingerprint;
use crate::metadata::{FileMetadataDto, MetadataStore};
use std::path::PathBuf;
use tauri::State;

fn map_err(err: AppError) -> CommandError {
    err.into()
}

#[tauri::command]
pub fn metadata_db_path(store: State<MetadataStore>) -> String {
    store.db_path().to_string_lossy().into_owned()
}

#[tauri::command]
pub async fn upsert_file_fingerprint(
    store: State<'_, MetadataStore>,
    path: String,
) -> Result<FileFingerprint, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.upsert_fingerprint(PathBuf::from(path).as_path())
    })
    .await
    .map_err(|e| CommandError {
        code: "io".into(),
        message: e.to_string(),
    })?
    .map(|dto| dto.fingerprint)
    .map_err(map_err)
}

#[tauri::command]
pub async fn get_file_metadata(
    store: State<'_, MetadataStore>,
    path: String,
) -> Result<FileMetadataDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.get_metadata(PathBuf::from(path).as_path()))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

#[tauri::command]
pub async fn set_file_metadata(
    store: State<'_, MetadataStore>,
    path: String,
    tags: Vec<String>,
    notes: Option<String>,
    rating: Option<u8>,
    source_url: Option<String>,
) -> Result<FileMetadataDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.set_metadata(
            PathBuf::from(path).as_path(),
            tags,
            notes,
            rating,
            source_url,
        )
    })
    .await
    .map_err(|e| CommandError {
        code: "io".into(),
        message: e.to_string(),
    })?
    .map_err(map_err)
}

#[tauri::command]
pub async fn rebind_file_metadata(
    store: State<'_, MetadataStore>,
    path: String,
) -> Result<FileMetadataDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || store.rebind(PathBuf::from(path).as_path()))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

#[tauri::command]
pub async fn set_file_full_hash(
    store: State<'_, MetadataStore>,
    path: String,
    full_hash: Option<String>,
) -> Result<FileMetadataDto, CommandError> {
    let store = store.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.set_full_hash_for_path(PathBuf::from(path).as_path(), full_hash)
    })
    .await
    .map_err(|e| CommandError {
        code: "io".into(),
        message: e.to_string(),
    })?
    .map_err(map_err)
}
