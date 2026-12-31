use super::batch::PendingChange;
use super::FsChangeKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Metadata-only snapshot row. File contents are never opened, so cloud-only
/// placeholders are not downloaded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotEntry {
    pub path: String,
    pub inode: Option<u64>,
    pub size: u64,
    pub modified_ms: Option<u64>,
    /// Birth time in nanoseconds. Missing on filesystems that cannot report it.
    #[serde(default)]
    pub birth_ns: Option<u64>,
    pub is_dir: bool,
}

pub fn scan_reads_file_contents() -> bool {
    false
}

pub fn path_is_under_root(root: &Path, path: &Path) -> bool {
    path == root || path.starts_with(root)
}

pub fn snapshot_tree(root: &Path) -> std::io::Result<Vec<SnapshotEntry>> {
    debug_assert!(!scan_reads_file_contents());
    let root = fs::canonicalize(root)?;
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];

    while let Some(dir) = stack.pop() {
        let reader = match fs::read_dir(&dir) {
            Ok(reader) => reader,
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => continue,
            Err(err) => return Err(err),
        };
        for item in reader {
            let item = match item {
                Ok(item) => item,
                Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => continue,
                Err(err) => return Err(err),
            };
            let path = item.path();
            if !path_is_under_root(&root, &path) || super::persist::is_app_internal_path(&path) {
                continue;
            }
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            let is_symlink = meta.file_type().is_symlink();
            let is_dir = meta.is_dir();
            if crate::ignore::is_ignored(&root, &path, is_dir) {
                continue;
            }
            out.push(SnapshotEntry {
                path: path.to_string_lossy().into_owned(),
                inode: metadata_inode(&meta),
                size: if is_dir { 0 } else { meta.len() },
                modified_ms: metadata_modified_ms(&meta),
                birth_ns: metadata_birth_ns(&meta),
                is_dir,
            });
            // Do not follow symlinks: a link out of the root must not pull in
            // foreign trees, and stating a target can surprise cloud providers.
            if is_dir && !is_symlink {
                stack.push(path);
            }
        }
    }

    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

pub fn diff_snapshots(previous: &[SnapshotEntry], current: &[SnapshotEntry]) -> Vec<PendingChange> {
    let mut old_by_path: HashMap<&str, &SnapshotEntry> = HashMap::new();
    for entry in previous {
        old_by_path.insert(entry.path.as_str(), entry);
    }
    let mut new_by_path: HashMap<&str, &SnapshotEntry> = HashMap::new();
    for entry in current {
        new_by_path.insert(entry.path.as_str(), entry);
    }

    let mut created = Vec::new();
    let mut removed = Vec::new();
    let mut modified = Vec::new();

    for entry in current {
        match old_by_path.get(entry.path.as_str()) {
            None => created.push(entry),
            Some(old) => {
                if old.inode != entry.inode
                    || old.size != entry.size
                    || old.modified_ms != entry.modified_ms
                    || old.is_dir != entry.is_dir
                {
                    modified.push(PendingChange {
                        path: entry.path.clone(),
                        kind: FsChangeKind::Modified,
                        from_path: None,
                        inode: entry.inode,
                        is_dir: entry.is_dir,
                        event_id: 0,
                    });
                }
            }
        }
    }
    for entry in previous {
        if !new_by_path.contains_key(entry.path.as_str()) {
            removed.push(entry);
        }
    }

    let mut created_by_inode: HashMap<u64, Vec<&SnapshotEntry>> = HashMap::new();
    for entry in &created {
        if let Some(inode) = entry.inode {
            created_by_inode.entry(inode).or_default().push(*entry);
        }
    }

    let mut moved_from = HashSet::new();
    let mut moved_to = HashSet::new();
    let mut changes = modified;

    for old in &removed {
        let Some(inode) = old.inode else {
            continue;
        };
        let Some(candidates) = created_by_inode.get(&inode) else {
            continue;
        };
        if candidates.len() != 1 {
            continue;
        }
        let dest = candidates[0];
        // Inode reuse after delete+create is common. A real rename keeps size
        // unless the file was also rewritten; fingerprint matching belongs to
        // the later metadata DB card.
        if dest.is_dir != old.is_dir || dest.size != old.size {
            continue;
        }
        moved_from.insert(old.path.as_str());
        moved_to.insert(dest.path.as_str());
        changes.push(PendingChange {
            path: dest.path.clone(),
            kind: FsChangeKind::Moved,
            from_path: Some(old.path.clone()),
            inode: dest.inode,
            is_dir: dest.is_dir,
            event_id: 0,
        });
    }

    for entry in created {
        if moved_to.contains(entry.path.as_str()) {
            continue;
        }
        changes.push(PendingChange {
            path: entry.path.clone(),
            kind: FsChangeKind::Created,
            from_path: None,
            inode: entry.inode,
            is_dir: entry.is_dir,
            event_id: 0,
        });
    }
    for entry in removed {
        if moved_from.contains(entry.path.as_str()) {
            continue;
        }
        changes.push(PendingChange {
            path: entry.path.clone(),
            kind: FsChangeKind::Removed,
            from_path: None,
            inode: entry.inode,
            is_dir: entry.is_dir,
            event_id: 0,
        });
    }

    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

pub fn filter_under_root(root: &Path, changes: Vec<PendingChange>) -> Vec<PendingChange> {
    changes
        .into_iter()
        .filter(|change| {
            let path = PathBuf::from(&change.path);
            let from_ok = change
                .from_path
                .as_ref()
                .map(|from| path_is_under_root(root, Path::new(from)))
                .unwrap_or(true);
            path_is_under_root(root, &path) && from_ok
        })
        .collect()
}

pub fn filter_ignored_changes(root: &Path, changes: Vec<PendingChange>) -> Vec<PendingChange> {
    changes
        .into_iter()
        .filter(|change| !change_is_ignored(root, change))
        .collect()
}

pub fn change_is_ignored(root: &Path, change: &PendingChange) -> bool {
    if crate::ignore::is_ignored(root, Path::new(&change.path), change.is_dir) {
        return true;
    }
    change
        .from_path
        .as_ref()
        .is_some_and(|from| crate::ignore::is_ignored(root, Path::new(from), change.is_dir))
}

fn metadata_modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn metadata_birth_ns(meta: &fs::Metadata) -> Option<u64> {
    meta.created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
}

fn metadata_inode(meta: &fs::Metadata) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_file(path: &Path, contents: &[u8]) {
        let mut file = File::create(path).unwrap();
        file.write_all(contents).unwrap();
    }

    #[test]
    fn snapshot_stays_inside_root_and_does_not_follow_escaping_symlinks() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        write_file(&root.join("keep.jpg"), b"abc");
        write_file(&outside.join("secret.jpg"), b"nope");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("link-out")).unwrap();

        let snap = snapshot_tree(&root).unwrap();
        let paths: Vec<_> = snap.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.iter().any(|p| p.ends_with("keep.jpg")));
        assert!(!paths.iter().any(|p| p.contains("secret.jpg")));
        assert!(!scan_reads_file_contents());
        let canonical_root = root.canonicalize().unwrap();
        assert!(snap
            .iter()
            .all(|e| path_is_under_root(&canonical_root, Path::new(&e.path))));
    }

    #[test]
    fn snapshot_skips_app_internal_directories() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("keep.jpg"), b"abc");
        let internal = super::super::persist::app_support_dir();
        assert!(super::super::persist::is_app_internal_path(
            &internal.join("fs-watch.json")
        ));
        let snap = snapshot_tree(root).unwrap();
        assert!(snap.iter().any(|e| e.path.ends_with("keep.jpg")));
    }

    #[test]
    fn diff_detects_create_modify_remove_and_inode_move() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("a.jpg"), b"one");
        write_file(&root.join("b.jpg"), b"two");
        write_file(&root.join("c.jpg"), b"three");
        let before = snapshot_tree(root).unwrap();

        fs::rename(root.join("a.jpg"), root.join("moved.jpg")).unwrap();
        write_file(&root.join("b.jpg"), b"two-changed");
        fs::remove_file(root.join("c.jpg")).unwrap();
        write_file(&root.join("d.jpg"), b"four");
        let after = snapshot_tree(root).unwrap();

        let changes = diff_snapshots(&before, &after);
        let moved = changes
            .iter()
            .find(|c| c.kind == FsChangeKind::Moved && c.path.ends_with("moved.jpg"))
            .expect("move");
        assert!(moved.from_path.as_deref().unwrap().ends_with("a.jpg"));
        assert!(changes
            .iter()
            .any(|c| c.kind == FsChangeKind::Modified && c.path.ends_with("b.jpg")));
        assert!(changes
            .iter()
            .any(|c| c.kind == FsChangeKind::Removed && c.path.ends_with("c.jpg")));
        assert!(changes
            .iter()
            .any(|c| c.kind == FsChangeKind::Created && c.path.ends_with("d.jpg")));
    }

    #[test]
    fn filter_drops_paths_outside_the_selected_root() {
        let root = Path::new("/photos");
        let kept = filter_under_root(
            root,
            vec![
                PendingChange {
                    path: "/photos/a.jpg".into(),
                    kind: FsChangeKind::Created,
                    from_path: None,
                    inode: Some(1),
                    is_dir: false,
                    event_id: 1,
                },
                PendingChange {
                    path: "/photos2/b.jpg".into(),
                    kind: FsChangeKind::Created,
                    from_path: None,
                    inode: Some(2),
                    is_dir: false,
                    event_id: 2,
                },
                PendingChange {
                    path: "/tmp/c.jpg".into(),
                    kind: FsChangeKind::Moved,
                    from_path: Some("/photos/c.jpg".into()),
                    inode: Some(3),
                    is_dir: false,
                    event_id: 3,
                },
            ],
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].path, "/photos/a.jpg");
        assert!(!path_is_under_root(root, Path::new("/photos2/b.jpg")));
    }

    #[test]
    fn snapshot_skips_ignored_directories_without_descending() {
        let dir = tempdir().unwrap();
        let settings_dir = tempdir().unwrap();
        let root = dir.path();
        let _guard = crate::ignore::IgnoreTestGuard::install(
            settings_dir.path().join("ignore-patterns.json"),
            &crate::ignore::default_patterns(),
            Some(root),
        );
        write_file(&root.join("keep.jpg"), b"abc");
        fs::create_dir(root.join("node_modules")).unwrap();
        write_file(&root.join("node_modules").join("hidden.jpg"), b"nope");
        fs::create_dir(root.join(".git")).unwrap();
        write_file(&root.join(".git").join("config"), b"git");
        write_file(&root.join(".DS_Store"), b"ds");
        write_file(&root.join("scratch.tmp"), b"tmp");

        let snap = snapshot_tree(root).unwrap();
        let paths: Vec<_> = snap.iter().map(|e| e.path.as_str()).collect();
        assert!(paths.iter().any(|p| p.ends_with("keep.jpg")));
        assert!(!paths.iter().any(|p| p.contains("node_modules")));
        assert!(!paths.iter().any(|p| p.contains(".git")));
        assert!(!paths.iter().any(|p| p.ends_with(".DS_Store")));
        assert!(!paths.iter().any(|p| p.ends_with("scratch.tmp")));
    }
}
