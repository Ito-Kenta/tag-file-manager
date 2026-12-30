use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

pub const THUMBNAIL_EDGE: u32 = 256;
/// Bump when thumbnail pixels change (orientation, crop, aspect) so old cache files are ignored.
pub const THUMBNAIL_CACHE_VERSION: u32 = 2;

/// Cache key uses path + size + mtime, not file contents, so large videos are never hashed in full.
/// A future metadata store can replace `path` with a stable file id without changing this layout.
pub fn thumbnail_cache_key(path: &Path, size: u64, modified_ms: Option<u64>, edge: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(THUMBNAIL_CACHE_VERSION.to_le_bytes());
    hasher.update(path.to_string_lossy().as_bytes());
    hasher.update([0]);
    hasher.update(size.to_le_bytes());
    hasher.update(modified_ms.unwrap_or(0).to_le_bytes());
    hasher.update(edge.to_le_bytes());
    hex::encode(hasher.finalize())
}

pub fn thumbnail_cache_path(cache_dir: &Path, key: &str) -> PathBuf {
    cache_dir.join(format!("{key}.png"))
}

pub fn default_cache_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        PathBuf::from(home)
            .join("Library")
            .join("Caches")
            .join("com.tagfilemanager.app")
            .join("thumbnails")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir()
            .join("com.tagfilemanager.app")
            .join("thumbnails")
    }
}

pub fn ensure_cache_dir(cache_dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(cache_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::path::Path;

    #[test]
    fn cache_key_changes_when_mtime_or_size_changes() {
        let path = Path::new("/tmp/photo.jpg");
        let a = thumbnail_cache_key(path, 10, Some(1), 256);
        let b = thumbnail_cache_key(path, 11, Some(1), 256);
        let c = thumbnail_cache_key(path, 10, Some(2), 256);
        let d = thumbnail_cache_key(path, 10, Some(1), 256);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, d);
        assert_eq!(a.len(), 64);
    }

    #[test]
    fn cache_key_includes_thumbnail_version() {
        assert_eq!(THUMBNAIL_CACHE_VERSION, 2);
        let path = Path::new("/tmp/photo.jpg");
        let key = thumbnail_cache_key(path, 10, Some(1), 256);
        let mut hasher = Sha256::new();
        hasher.update(1u32.to_le_bytes());
        hasher.update(path.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(10u64.to_le_bytes());
        hasher.update(1u64.to_le_bytes());
        hasher.update(256u32.to_le_bytes());
        let old = hex::encode(hasher.finalize());
        assert_ne!(key, old);
    }

    #[test]
    fn macos_cache_lives_under_library_caches() {
        let dir = default_cache_dir();
        let rendered = dir.to_string_lossy();
        #[cfg(target_os = "macos")]
        assert!(rendered.contains("Library/Caches"));
        #[cfg(not(target_os = "macos"))]
        assert!(rendered.contains("thumbnails"));
    }
}
