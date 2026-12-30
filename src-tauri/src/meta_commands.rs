use crate::error::{AppError, CommandError};
use crate::fingerprint::FileFingerprint;
use crate::metadata::{ensure_metadata_path_allowed, FileMetadataDto, MetadataRuntime};
use crate::state::AppState;
use std::path::{Path, PathBuf};
use tauri::State;

fn map_err(err: AppError) -> CommandError {
    err.into()
}

fn allowed_path(state: &AppState, path: &str) -> Result<PathBuf, CommandError> {
    let access = state.access.lock().expect("access lock");
    ensure_metadata_path_allowed(&access, Path::new(path)).map_err(map_err)
}

fn runtime_store(
    runtime: &MetadataRuntime,
) -> Result<crate::metadata::MetadataStore, CommandError> {
    runtime.store().map_err(map_err)
}

#[tauri::command]
pub async fn metadata_db_path(runtime: State<'_, MetadataRuntime>) -> Result<String, CommandError> {
    Ok(runtime.db_path().to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn upsert_file_fingerprint(
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
) -> Result<FileFingerprint, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.upsert_fingerprint(&allowed))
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
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
) -> Result<FileMetadataDto, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.get_metadata(&allowed))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

#[tauri::command]
pub async fn set_file_metadata(
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
    tags: Vec<String>,
    notes: Option<String>,
    rating: Option<u8>,
    source_url: Option<String>,
) -> Result<FileMetadataDto, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || {
        store.set_metadata(&allowed, tags, notes, rating, source_url)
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
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
) -> Result<FileMetadataDto, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.rebind(&allowed))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

#[tauri::command]
pub async fn confirm_rebind(
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
    candidate: i64,
) -> Result<FileMetadataDto, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.confirm_rebind(&allowed, candidate))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

#[tauri::command]
pub async fn set_file_full_hash(
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    path: String,
    full_hash: Option<String>,
) -> Result<FileMetadataDto, CommandError> {
    let allowed = allowed_path(&state, &path)?;
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.set_full_hash_for_path(&allowed, full_hash))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}
