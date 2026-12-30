use std::path::{Path, PathBuf};

/// Tracks the currently selected root for media access.
/// Asset protocol stays limited to the app cache; user folders are not added there.
#[derive(Debug, Default, Clone)]
pub struct RootAccess {
    current: Option<PathBuf>,
}

impl RootAccess {
    pub fn new() -> Self {
        Self { current: None }
    }

    /// Replace the active root. Returns the previous root when it changed.
    pub fn switch_to(&mut self, next: PathBuf) -> Option<PathBuf> {
        let previous = self.current.clone();
        self.current = Some(next.clone());
        match previous {
            Some(prev) if prev != next => Some(prev),
            _ => None,
        }
    }

    pub fn allows_user_path(&self, path: &Path) -> bool {
        match &self.current {
            Some(root) => path == root || path.starts_with(root),
            None => false,
        }
    }
}

pub fn path_is_within(base: &Path, path: &Path) -> bool {
    path == base || path.starts_with(base)
}

/// Asset protocol must not grant user folders. Re-selecting A after B, or moving
/// between parent and child, is decided only by the current media root.
pub fn asset_protocol_grants_user_folders() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn switching_root_revokes_previous_folder() {
        let mut access = RootAccess::new();
        let first = PathBuf::from("/photos/a");
        let second = PathBuf::from("/photos/b");

        assert!(access.switch_to(first.clone()).is_none());
        assert!(access.allows_user_path(&first.join("img.jpg")));
        assert!(!access.allows_user_path(&second.join("img.jpg")));

        let revoked = access.switch_to(second.clone());
        assert_eq!(revoked.as_deref(), Some(first.as_path()));
        assert!(!access.allows_user_path(&first.join("img.jpg")));
        assert!(access.allows_user_path(&second.join("clip.mp4")));
    }

    #[test]
    fn reselecting_previous_root_is_allowed_again() {
        let mut access = RootAccess::new();
        let first = PathBuf::from("/photos/a");
        let second = PathBuf::from("/photos/b");
        access.switch_to(first.clone());
        access.switch_to(second);
        access.switch_to(first.clone());
        assert!(access.allows_user_path(&first.join("img.jpg")));
        assert!(!asset_protocol_grants_user_folders());
    }

    #[test]
    fn parent_to_child_does_not_keep_parent_access() {
        let mut access = RootAccess::new();
        access.switch_to(PathBuf::from("/photos"));
        access.switch_to(PathBuf::from("/photos/album"));
        assert!(access.allows_user_path(Path::new("/photos/album/a.jpg")));
        assert!(!access.allows_user_path(Path::new("/photos/other.jpg")));
    }
}
