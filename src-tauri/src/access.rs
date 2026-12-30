use std::path::{Path, PathBuf};

/// Tracks the currently selected root for asset / media access.
/// Switching roots revokes the previous folder; the cache stays allowed separately.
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

/// Forbid the previous asset directory only when it does not overlap the new root.
/// Nested switches must not permanently deny the folder that is still in use.
pub fn should_forbid_previous_root(previous: &Path, next: &Path) -> bool {
    !path_is_within(previous, next) && !path_is_within(next, previous)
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
    fn reselecting_same_root_does_not_revoke() {
        let mut access = RootAccess::new();
        let root = PathBuf::from("/photos/a");
        access.switch_to(root.clone());
        assert!(access.switch_to(root.clone()).is_none());
        assert!(access.allows_user_path(&root));
    }

    #[test]
    fn nested_root_switch_does_not_forbid_overlapping_tree() {
        assert!(!should_forbid_previous_root(
            Path::new("/photos"),
            Path::new("/photos/album")
        ));
        assert!(!should_forbid_previous_root(
            Path::new("/photos/album"),
            Path::new("/photos")
        ));
        assert!(should_forbid_previous_root(
            Path::new("/photos/a"),
            Path::new("/photos/b")
        ));
    }
}
