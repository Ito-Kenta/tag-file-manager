use crate::error::{AppError, CommandError};
use crate::fingerprint::FileFingerprint;
use crate::meta_db::is_http_url;
use crate::metadata::{
    ensure_metadata_path_allowed, FileMetadataDto, MetadataRuntime, PathTagsDto,
};
use crate::state::AppState;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, Emitter, State};

/// Shared contract with the inspector. Payload is `string[]`.
const METADATA_CHANGED_EVENT: &str = "metadata-changed";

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

#[tauri::command]
pub async fn list_all_tags(
    runtime: State<'_, MetadataRuntime>,
) -> Result<Vec<String>, CommandError> {
    let store = runtime_store(&runtime)?;
    tauri::async_runtime::spawn_blocking(move || store.list_all_tags())
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)
}

fn allowed_paths(state: &AppState, paths: &[String]) -> Result<Vec<PathBuf>, CommandError> {
    let access = state.access.lock().expect("access lock");
    let mut allowed = Vec::with_capacity(paths.len());
    for path in paths {
        allowed.push(ensure_metadata_path_allowed(&access, Path::new(path)).map_err(map_err)?);
    }
    Ok(allowed)
}

fn emit_metadata_changed(app: &AppHandle, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let mut payload = paths.to_vec();
    payload.sort();
    payload.dedup();
    let _ = app.emit(METADATA_CHANGED_EVENT, payload);
}

#[tauri::command]
pub async fn get_tags_for_paths(
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    paths: Vec<String>,
) -> Result<Vec<PathTagsDto>, CommandError> {
    let requested = paths.clone();
    let lookup: Vec<PathBuf> = {
        let access = state.access.lock().expect("access lock");
        paths
            .iter()
            .map(|path| {
                ensure_metadata_path_allowed(&access, Path::new(path))
                    .unwrap_or_else(|_| PathBuf::from(path))
            })
            .collect()
    };
    let store = runtime_store(&runtime)?;
    let rows = tauri::async_runtime::spawn_blocking(move || store.get_tags_for_paths(&lookup))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
        .map_err(map_err)?;
    Ok(rows
        .into_iter()
        .zip(requested)
        .map(|(row, path)| PathTagsDto {
            path,
            tags: row.tags,
        })
        .collect())
}

#[tauri::command]
pub async fn bulk_add_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    paths: Vec<String>,
    tags: Vec<String>,
) -> Result<Vec<String>, CommandError> {
    let requested = paths.clone();
    let allowed = allowed_paths(&state, &paths)?;
    let store = runtime_store(&runtime)?;
    let affected =
        tauri::async_runtime::spawn_blocking(move || store.bulk_add_tags(&allowed, tags))
            .await
            .map_err(|e| CommandError {
                code: "io".into(),
                message: e.to_string(),
            })?
            .map_err(map_err)?;
    let mut payload = requested;
    payload.extend(affected.iter().cloned());
    emit_metadata_changed(&app, &payload);
    Ok(affected)
}

#[tauri::command]
pub async fn bulk_remove_tags(
    app: AppHandle,
    state: State<'_, AppState>,
    runtime: State<'_, MetadataRuntime>,
    paths: Vec<String>,
    tags: Vec<String>,
) -> Result<Vec<String>, CommandError> {
    let requested = paths.clone();
    let allowed = allowed_paths(&state, &paths)?;
    let store = runtime_store(&runtime)?;
    let affected =
        tauri::async_runtime::spawn_blocking(move || store.bulk_remove_tags(&allowed, tags))
            .await
            .map_err(|e| CommandError {
                code: "io".into(),
                message: e.to_string(),
            })?
            .map_err(map_err)?;
    let mut payload = requested;
    payload.extend(affected.iter().cloned());
    emit_metadata_changed(&app, &payload);
    Ok(affected)
}

pub fn openable_http_url(url: &str) -> Result<String, CommandError> {
    let trimmed = url.trim();
    if is_http_url(trimmed) {
        Ok(trimmed.to_string())
    } else {
        Err(CommandError {
            code: "invalid_url".into(),
            message: "参照元URLは http または https のみ開けます".into(),
        })
    }
}

fn launch_system_browser(url: &str) -> Result<(), CommandError> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        command.arg(url);
        command
    };
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.spawn().map(|_| ()).map_err(|e| CommandError {
        code: "io".into(),
        message: format!("既定のブラウザで開けません: {e}"),
    })
}

#[tauri::command]
pub async fn open_source_url(url: String) -> Result<(), CommandError> {
    let allowed = openable_http_url(&url)?;
    tauri::async_runtime::spawn_blocking(move || launch_system_browser(&allowed))
        .await
        .map_err(|e| CommandError {
            code: "io".into(),
            message: e.to_string(),
        })?
}

#[cfg(test)]
mod tests {
    use super::openable_http_url;

    #[test]
    fn open_source_url_rejects_non_http_schemes() {
        assert!(openable_http_url("https://example.com/photo").is_ok());
        assert!(openable_http_url("http://example.com").is_ok());
        assert_eq!(
            openable_http_url("javascript:alert(1)").unwrap_err().code,
            "invalid_url"
        );
        assert!(openable_http_url("file:///tmp/a").is_err());
    }

    #[test]
    fn metadata_changed_event_name_stays_stable() {
        assert_eq!(super::METADATA_CHANGED_EVENT, "metadata-changed");
    }
}
