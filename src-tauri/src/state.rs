use crate::access::RootAccess;
use crate::cache::{default_cache_dir, ensure_cache_dir};
use crate::error::AppError;
use crate::folder::canonicalize_existing;
use crate::thumbnail::ThumbnailEngine;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub struct AppState {
    pub root: Mutex<Option<PathBuf>>,
    pub access: Mutex<RootAccess>,
    pub cache_dir: PathBuf,
    pub thumbnails: Arc<ThumbnailEngine>,
}

impl AppState {
    pub fn new() -> Self {
        let cache_dir = default_cache_dir();
        let _ = ensure_cache_dir(&cache_dir);
        Self {
            root: Mutex::new(None),
            access: Mutex::new(RootAccess::new()),
            cache_dir,
            thumbnails: Arc::new(ThumbnailEngine::new()),
        }
    }

    pub fn set_root(&self, path: PathBuf) -> Result<(PathBuf, Option<PathBuf>), AppError> {
        let canonical = canonicalize_existing(&path)?;
        if !canonical.is_dir() {
            return Err(AppError::NotADirectory);
        }
        *self.root.lock().expect("root lock") = Some(canonical.clone());
        let previous = self
            .access
            .lock()
            .expect("access lock")
            .switch_to(canonical.clone());
        Ok((canonical, previous))
    }

    pub fn require_root(&self) -> Result<PathBuf, AppError> {
        self.root
            .lock()
            .expect("root lock")
            .clone()
            .ok_or(AppError::NoRoot)
    }
}
