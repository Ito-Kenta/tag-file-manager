use crate::access::should_forbid_previous_root;
use crate::error::{AppError, CommandError};
use crate::folder::{list_child_folders, list_directory, FolderNodeDto, ListDirectoryResponse};
use crate::state::AppState;
use crate::thumbnail::ThumbnailResponse;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};

fn map_err(err: AppError) -> CommandError {
    err.into()
}

fn allow_asset_dir(app: &AppHandle, path: &PathBuf, recursive: bool) -> Result<(), CommandError> {
    app.asset_protocol_scope()
        .allow_directory(path, recursive)
        .map_err(|e| CommandError {
            code: "scope".into(),
            message: e.to_string(),
        })
}

fn forbid_asset_dir(app: &AppHandle, path: &PathBuf, recursive: bool) -> Result<(), CommandError> {
    app.asset_protocol_scope()
        .forbid_directory(path, recursive)
        .map_err(|e| CommandError {
            code: "scope".into(),
            message: e.to_string(),
        })
}

#[tauri::command]
pub fn activate_root(
    app: AppHandle,
    state: State<AppState>,
    path: String,
) -> Result<String, CommandError> {
    let (canonical, previous) = state.set_root(PathBuf::from(path)).map_err(map_err)?;

    if let Some(previous) = previous {
        if should_forbid_previous_root(&previous, &canonical) {
            forbid_asset_dir(&app, &previous, true)?;
        }
    }
    allow_asset_dir(&app, &canonical, true)?;
    allow_asset_dir(&app, &state.cache_dir, true)?;
    state.thumbnails.bump_generation();
    Ok(canonical.to_string_lossy().into_owned())
}

#[tauri::command]
pub async fn list_folder(
    state: State<'_, AppState>,
    path: String,
    show_hidden: Option<bool>,
) -> Result<ListDirectoryResponse, CommandError> {
    let root = state.require_root().map_err(map_err)?;
    let show_hidden = show_hidden.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        list_directory(&root, PathBuf::from(path).as_path(), show_hidden)
    })
    .await
    .map_err(|e| CommandError {
        code: "io".into(),
        message: e.to_string(),
    })?
    .map_err(map_err)
}

#[tauri::command]
pub async fn list_folders(
    state: State<'_, AppState>,
    path: String,
    show_hidden: Option<bool>,
) -> Result<Vec<FolderNodeDto>, CommandError> {
    let root = state.require_root().map_err(map_err)?;
    let show_hidden = show_hidden.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        list_child_folders(&root, PathBuf::from(path).as_path(), show_hidden)
    })
    .await
    .map_err(|e| CommandError {
        code: "io".into(),
        message: e.to_string(),
    })?
    .map_err(map_err)
}

#[tauri::command]
pub fn cancel_thumbnails(state: State<AppState>) -> u64 {
    state.thumbnails.bump_generation()
}

#[tauri::command]
pub fn cancel_thumbnail_paths(state: State<AppState>, paths: Vec<String>) {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    state.thumbnails.cancel_paths(&paths);
}

#[tauri::command]
pub fn current_generation(state: State<AppState>) -> u64 {
    state.thumbnails.current_generation()
}

#[tauri::command]
pub async fn request_thumbnail(
    state: State<'_, AppState>,
    path: String,
    generation: u64,
) -> Result<ThumbnailResponse, CommandError> {
    let root = state.require_root().map_err(map_err)?;
    let cache_dir = state.cache_dir.clone();
    let engine = state.thumbnails.clone();
    engine
        .request(root, cache_dir, PathBuf::from(path), generation)
        .await
        .map_err(map_err)
}

#[tauri::command]
pub fn cache_directory(state: State<AppState>) -> String {
    state.cache_dir.to_string_lossy().into_owned()
}
