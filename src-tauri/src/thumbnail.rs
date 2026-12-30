use crate::cache::{ensure_cache_dir, thumbnail_cache_key, thumbnail_cache_path, THUMBNAIL_EDGE};
use crate::error::AppError;
use crate::file_kind::{can_generate_thumbnail, classify_name};
use crate::folder::{ensure_within_root, is_dataless};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

#[cfg(target_os = "macos")]
mod native {
    use std::os::raw::c_char;

    extern "C" {
        pub fn ql_generate_thumbnail(
            src_path: *const c_char,
            dst_path: *const c_char,
            size: f64,
            scale: f64,
            request_id: u64,
        ) -> i32;
        pub fn ql_cancel_all_thumbnails();
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailResponse {
    pub status: ThumbnailStatus,
    pub cache_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ThumbnailStatus {
    Ready,
    Unavailable,
    SkippedDataless,
    Cancelled,
}

pub struct ThumbnailEngine {
    pub generation: AtomicU64,
    next_request_id: AtomicU64,
    limiter: Semaphore,
}

impl ThumbnailEngine {
    pub fn new() -> Self {
        Self {
            generation: AtomicU64::new(1),
            next_request_id: AtomicU64::new(1),
            limiter: Semaphore::new(4),
        }
    }

    pub fn bump_generation(&self) -> u64 {
        self.cancel_native();
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn cancel_native(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            native::ql_cancel_all_thumbnails();
        }
    }

    pub async fn request(
        self: &Arc<Self>,
        root: PathBuf,
        cache_dir: PathBuf,
        path: PathBuf,
        generation: u64,
    ) -> Result<ThumbnailResponse, AppError> {
        if generation != self.current_generation() {
            return Ok(ThumbnailResponse {
                status: ThumbnailStatus::Cancelled,
                cache_path: None,
            });
        }

        let engine = Arc::clone(self);
        let permit = self
            .limiter
            .acquire()
            .await
            .map_err(|e| AppError::Io(e.to_string()))?;

        if generation != engine.current_generation() {
            drop(permit);
            return Ok(ThumbnailResponse {
                status: ThumbnailStatus::Cancelled,
                cache_path: None,
            });
        }

        let result = tauri::async_runtime::spawn_blocking(move || {
            generate_thumbnail_blocking(&engine, &root, &cache_dir, &path, generation)
        })
        .await
        .map_err(|e| AppError::Io(e.to_string()))?;

        drop(permit);
        result
    }
}

fn generate_thumbnail_blocking(
    engine: &ThumbnailEngine,
    root: &Path,
    cache_dir: &Path,
    path: &Path,
    generation: u64,
) -> Result<ThumbnailResponse, AppError> {
    if generation != engine.current_generation() {
        return Ok(cancelled());
    }

    let path = ensure_within_root(root, path)?;
    let meta = fs::symlink_metadata(&path).map_err(AppError::from_io)?;
    if meta.is_dir() {
        return Ok(unavailable());
    }

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let kind = classify_name(&name, false);
    if !can_generate_thumbnail(kind) {
        return Ok(unavailable());
    }
    if is_dataless(&meta) {
        return Ok(ThumbnailResponse {
            status: ThumbnailStatus::SkippedDataless,
            cache_path: None,
        });
    }

    ensure_cache_dir(cache_dir).map_err(AppError::from_io)?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    let key = thumbnail_cache_key(&path, meta.len(), modified_ms, THUMBNAIL_EDGE);
    let dest = thumbnail_cache_path(cache_dir, &key);
    if dest.exists() {
        return Ok(ThumbnailResponse {
            status: ThumbnailStatus::Ready,
            cache_path: Some(dest.to_string_lossy().into_owned()),
        });
    }

    if generation != engine.current_generation() {
        return Ok(cancelled());
    }

    let request_id = engine.next_request_id.fetch_add(1, Ordering::SeqCst);
    match generate_native(&path, &dest, request_id) {
        NativeResult::Ready => Ok(ThumbnailResponse {
            status: ThumbnailStatus::Ready,
            cache_path: Some(dest.to_string_lossy().into_owned()),
        }),
        NativeResult::Cancelled => Ok(cancelled()),
        NativeResult::Failed => Ok(unavailable()),
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum NativeResult {
    Ready,
    Cancelled,
    Failed,
}

fn generate_native(src: &Path, dest: &Path, request_id: u64) -> NativeResult {
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        let src_c = match CString::new(src.to_string_lossy().as_bytes()) {
            Ok(v) => v,
            Err(_) => return NativeResult::Failed,
        };
        let dest_c = match CString::new(dest.to_string_lossy().as_bytes()) {
            Ok(v) => v,
            Err(_) => return NativeResult::Failed,
        };
        let code = unsafe {
            native::ql_generate_thumbnail(
                src_c.as_ptr(),
                dest_c.as_ptr(),
                THUMBNAIL_EDGE as f64,
                2.0,
                request_id,
            )
        };
        match code {
            0 => NativeResult::Ready,
            1 => NativeResult::Cancelled,
            _ => NativeResult::Failed,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (src, dest, request_id);
        NativeResult::Failed
    }
}

fn cancelled() -> ThumbnailResponse {
    ThumbnailResponse {
        status: ThumbnailStatus::Cancelled,
        cache_path: None,
    }
}

fn unavailable() -> ThumbnailResponse {
    ThumbnailResponse {
        status: ThumbnailStatus::Unavailable,
        cache_path: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::default_cache_dir;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn skips_non_media_and_does_not_read_whole_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        let mut f = fs::File::create(&file).unwrap();
        f.write_all(b"hello").unwrap();

        let engine = ThumbnailEngine::new();
        let response = generate_thumbnail_blocking(
            &engine,
            dir.path(),
            &default_cache_dir(),
            &file,
            engine.current_generation(),
        )
        .unwrap();
        assert_eq!(response.status, ThumbnailStatus::Unavailable);
        assert!(response.cache_path.is_none());
    }

    #[test]
    fn stale_generation_cancels_before_work() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("photo.jpg");
        fs::write(&file, b"abc").unwrap();
        let engine = ThumbnailEngine::new();
        let stale = engine.current_generation();
        engine.bump_generation();
        let response =
            generate_thumbnail_blocking(&engine, dir.path(), dir.path(), &file, stale).unwrap();
        assert_eq!(response.status, ThumbnailStatus::Cancelled);
    }
}
