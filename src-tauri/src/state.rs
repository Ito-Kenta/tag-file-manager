use crate::cache::{default_cache_dir, ensure_cache_dir};
use crate::error::AppError;
use crate::folder::canonicalize_existing;
use crate::thumbnail::ThumbnailEngine;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub root: Mutex<Option<PathBuf>>,
    pub cache_dir: PathBuf,
    pub thumbnails: Arc<ThumbnailEngine>,
}

impl AppState {
    pub fn new() -> Self {
        let cache_dir = default_cache_dir();
        let _ = ensure_cache_dir(&cache_dir);
        Self {
            root: Mutex::new(None),
            cache_dir,
            thumbnails: Arc::new(ThumbnailEngine::new()),
        }
    }

    pub fn set_root(&self, path: PathBuf) -> Result<PathBuf, AppError> {
        let canonical = canonicalize_existing(&path)?;
        if !canonical.is_dir() {
            return Err(AppError::NotADirectory);
        }
        *self.root.lock().expect("root lock") = Some(canonical.clone());
        Ok(canonical)
    }

    pub fn require_root(&self) -> Result<PathBuf, AppError> {
        self.root
            .lock()
            .expect("root lock")
            .clone()
            .ok_or(AppError::NoRoot)
    }
}
