use crate::cache::{ensure_cache_dir, thumbnail_cache_key, thumbnail_cache_path, THUMBNAIL_EDGE};
use crate::error::AppError;
use crate::file_kind::{can_generate_thumbnail, classify_name};
use crate::folder::{ensure_within_root, is_dataless_path};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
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
            generation: u64,
        ) -> i32;
        pub fn ql_set_generation(generation: u64);
        pub fn ql_cancel_thumbnail(request_id: u64);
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
    inflight: Mutex<HashMap<PathBuf, u64>>,
    cancelled_tokens: Mutex<HashMap<PathBuf, u64>>,
    latest_tokens: Mutex<HashMap<PathBuf, u64>>,
}

impl ThumbnailEngine {
    pub fn new() -> Self {
        Self {
            generation: AtomicU64::new(1),
            next_request_id: AtomicU64::new(1),
            limiter: Semaphore::new(4),
            inflight: Mutex::new(HashMap::new()),
            cancelled_tokens: Mutex::new(HashMap::new()),
            latest_tokens: Mutex::new(HashMap::new()),
        }
    }

    pub fn bump_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.cancelled_tokens.lock().expect("cancel lock").clear();
        self.latest_tokens.lock().expect("token lock").clear();
        self.inflight.lock().expect("inflight lock").clear();
        self.set_native_generation(next);
        next
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn cancel_paths(&self, items: &[(String, u64)]) {
        let mut cancelled = self.cancelled_tokens.lock().expect("cancel lock");
        let inflight = self.inflight.lock().expect("inflight lock");
        for (path, token) in items {
            let path = PathBuf::from(path);
            let entry = cancelled.entry(path.clone()).or_insert(0);
            if *token > *entry {
                *entry = *token;
            }
            if let Some(request_id) = inflight.get(&path) {
                self.cancel_native_request(*request_id);
            }
        }
    }

    fn set_native_generation(&self, generation: u64) {
        #[cfg(target_os = "macos")]
        unsafe {
            native::ql_set_generation(generation);
            native::ql_cancel_all_thumbnails();
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = generation;
        }
    }

    fn cancel_native_request(&self, request_id: u64) {
        #[cfg(target_os = "macos")]
        unsafe {
            native::ql_cancel_thumbnail(request_id);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = request_id;
        }
    }

    fn is_token_cancelled(&self, path: &Path, token: u64) -> bool {
        self.cancelled_tokens
            .lock()
            .expect("cancel lock")
            .get(path)
            .is_some_and(|cancelled| token <= *cancelled)
    }

    pub async fn request(
        self: &Arc<Self>,
        root: PathBuf,
        cache_dir: PathBuf,
        path: PathBuf,
        generation: u64,
        token: u64,
    ) -> Result<ThumbnailResponse, AppError> {
        if generation != self.current_generation() || self.is_token_cancelled(&path, token) {
            return Ok(cancelled());
        }

        self.latest_tokens
            .lock()
            .expect("token lock")
            .insert(path.clone(), token);

        let engine = Arc::clone(self);
        let permit = self
            .limiter
            .acquire()
            .await
            .map_err(|e| AppError::Io(e.to_string()))?;

        if generation != engine.current_generation() || engine.is_token_cancelled(&path, token) {
            drop(permit);
            return Ok(cancelled());
        }

        let result = tauri::async_runtime::spawn_blocking(move || {
            generate_thumbnail_blocking(&engine, &root, &cache_dir, &path, generation, token)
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
    token: u64,
) -> Result<ThumbnailResponse, AppError> {
    if generation != engine.current_generation() || engine.is_token_cancelled(path, token) {
        return Ok(cancelled());
    }

    let path = ensure_within_root(root, path)?;
    if engine.is_token_cancelled(&path, token) {
        return Ok(cancelled());
    }
    let meta = fs::symlink_metadata(&path).map_err(AppError::from_io)?;
    if meta.is_dir() {
        return Ok(unavailable());
    }
    if crate::ignore::is_ignored(root, &path, false) {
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
    if is_dataless_path(Some(&path), &meta) {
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

    if generation != engine.current_generation() || engine.is_token_cancelled(&path, token) {
        return Ok(cancelled());
    }

    let request_id = engine.next_request_id.fetch_add(1, Ordering::SeqCst);
    engine
        .inflight
        .lock()
        .expect("inflight lock")
        .insert(path.clone(), request_id);
    if engine.is_token_cancelled(&path, token) {
        engine.inflight.lock().expect("inflight lock").remove(&path);
        engine.cancel_native_request(request_id);
        return Ok(cancelled());
    }
    let native = generate_native(&path, &dest, request_id, generation);
    engine.inflight.lock().expect("inflight lock").remove(&path);

    if engine.is_token_cancelled(&path, token) {
        return Ok(cancelled());
    }

    match native {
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

fn generate_native(src: &Path, dest: &Path, request_id: u64, generation: u64) -> NativeResult {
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
                generation,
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
        let _ = (src, dest, request_id, generation);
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
    use std::sync::MutexGuard;
    use tempfile::tempdir;

    /// Quick Look の世代と request_id はプロセス共有なので、ネイティブ状態に触るテストを直列化する。
    static NATIVE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn native_test_guard(engine: &ThumbnailEngine) -> MutexGuard<'static, ()> {
        let guard = NATIVE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        engine.set_native_generation(engine.current_generation());
        guard
    }

    #[test]
    fn skips_non_media_and_does_not_read_whole_file() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        let mut f = fs::File::create(&file).unwrap();
        f.write_all(b"hello").unwrap();

        let engine = ThumbnailEngine::new();
        let _native = native_test_guard(&engine);
        let response = generate_thumbnail_blocking(
            &engine,
            dir.path(),
            &default_cache_dir(),
            &file,
            engine.current_generation(),
            1,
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
        let _native = native_test_guard(&engine);
        let stale = engine.current_generation();
        engine.bump_generation();
        let response =
            generate_thumbnail_blocking(&engine, dir.path(), dir.path(), &file, stale, 1).unwrap();
        assert_eq!(response.status, ThumbnailStatus::Cancelled);
    }

    #[test]
    fn offscreen_path_cancel_stops_generation() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("photo.jpg");
        fs::write(&file, b"abc").unwrap();
        let engine = ThumbnailEngine::new();
        let _native = native_test_guard(&engine);
        engine.cancel_paths(&[(file.to_string_lossy().into_owned(), 3)]);
        let response = generate_thumbnail_blocking(
            &engine,
            dir.path(),
            dir.path(),
            &file,
            engine.current_generation(),
            3,
        )
        .unwrap();
        assert_eq!(response.status, ThumbnailStatus::Cancelled);
    }

    #[test]
    fn cancel_before_request_start_is_not_cleared() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("photo.jpg");
        fs::write(&file, b"abc").unwrap();
        let engine = ThumbnailEngine::new();
        let _native = native_test_guard(&engine);
        engine.cancel_paths(&[(file.to_string_lossy().into_owned(), 8)]);
        let cancelled = generate_thumbnail_blocking(
            &engine,
            dir.path(),
            dir.path(),
            &file,
            engine.current_generation(),
            8,
        )
        .unwrap();
        assert_eq!(cancelled.status, ThumbnailStatus::Cancelled);

        let retried = generate_thumbnail_blocking(
            &engine,
            dir.path(),
            dir.path(),
            &file,
            engine.current_generation(),
            9,
        )
        .unwrap();
        assert_ne!(retried.status, ThumbnailStatus::Cancelled);
    }
}
