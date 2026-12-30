use super::FsChangeKind;
use serde::Serialize;
use std::collections::BTreeMap;

pub const DEFAULT_DEBOUNCE_MS: u64 = 250;
pub const DEFAULT_MAX_WAIT_MS: u64 = 800;
/// Unique paths above this become a single overflow / rescan signal.
pub const DEFAULT_MAX_PATHS: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChange {
    pub path: String,
    pub kind: FsChangeKind,
    pub from_path: Option<String>,
    pub inode: Option<u64>,
    pub is_dir: bool,
    pub event_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsChangeDto {
    pub path: String,
    pub kind: FsChangeKind,
    pub from_path: Option<String>,
    pub inode: Option<u64>,
    pub is_dir: bool,
}

impl From<PendingChange> for FsChangeDto {
    fn from(value: PendingChange) -> Self {
        Self {
            path: value.path,
            kind: value.kind,
            from_path: value.from_path,
            inode: value.inode,
            is_dir: value.is_dir,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlushedBatch {
    pub changes: Vec<PendingChange>,
    pub last_event_id: u64,
    pub overflow: bool,
}

/// Coalesces filesystem events so a burst of copies does not emit one IPC
/// message per file. Timing is injected so tests do not sleep.
#[derive(Debug)]
pub struct EventBatcher {
    pending: BTreeMap<String, PendingChange>,
    pending_renames: BTreeMap<String, RenameHint>,
    first_event_ms: Option<u64>,
    last_event_ms: Option<u64>,
    max_event_id: u64,
    debounce_ms: u64,
    max_wait_ms: u64,
    max_paths: usize,
    overflowed: bool,
    saw_activity: bool,
}

impl EventBatcher {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_DEBOUNCE_MS, DEFAULT_MAX_WAIT_MS, DEFAULT_MAX_PATHS)
    }

    pub fn with_limits(debounce_ms: u64, max_wait_ms: u64, max_paths: usize) -> Self {
        Self {
            pending: BTreeMap::new(),
            pending_renames: BTreeMap::new(),
            first_event_ms: None,
            last_event_ms: None,
            max_event_id: 0,
            debounce_ms,
            max_wait_ms,
            max_paths,
            overflowed: false,
            saw_activity: false,
        }
    }

    pub fn push(&mut self, change: PendingChange, now_ms: u64) {
        self.saw_activity = true;
        if change.event_id > self.max_event_id {
            self.max_event_id = change.event_id;
        }
        if self.first_event_ms.is_none() {
            self.first_event_ms = Some(now_ms);
        }
        self.last_event_ms = Some(now_ms);

        if self.overflowed {
            return;
        }

        match merge_change(self.pending.get(&change.path), change) {
            MergeResult::Keep(next) => {
                self.pending.insert(next.path.clone(), next);
            }
            MergeResult::Drop { path } => {
                self.pending.remove(&path);
            }
        }

        if self.pending.len() > self.max_paths {
            self.overflowed = true;
            self.pending.clear();
        }
    }

    pub fn note_event_id(&mut self, event_id: u64, now_ms: u64) {
        if event_id == 0 {
            return;
        }
        self.saw_activity = true;
        if event_id > self.max_event_id {
            self.max_event_id = event_id;
        }
        if self.first_event_ms.is_none() {
            self.first_event_ms = Some(now_ms);
        }
        self.last_event_ms = Some(now_ms);
    }

    pub fn push_rename(&mut self, hint: RenameHint, now_ms: u64) {
        self.note_event_id(hint.event_id, now_ms);
        if self.overflowed {
            return;
        }
        self.pending_renames.insert(hint.path.clone(), hint);
        if self.pending.len() + self.pending_renames.len() > self.max_paths {
            self.overflowed = true;
            self.pending.clear();
            self.pending_renames.clear();
        }
    }

    pub fn mark_overflow(&mut self, now_ms: u64) {
        self.saw_activity = true;
        self.overflowed = true;
        self.pending.clear();
        self.pending_renames.clear();
        if self.first_event_ms.is_none() {
            self.first_event_ms = Some(now_ms);
        }
        self.last_event_ms = Some(now_ms);
    }

    pub fn should_flush(&self, now_ms: u64) -> bool {
        let Some(first) = self.first_event_ms else {
            return false;
        };
        if self.overflowed {
            return true;
        }
        let last = self.last_event_ms.unwrap_or(first);
        now_ms.saturating_sub(last) >= self.debounce_ms
            || now_ms.saturating_sub(first) >= self.max_wait_ms
    }

    pub fn millis_until_flush(&self, now_ms: u64) -> Option<u64> {
        let first = self.first_event_ms?;
        if self.overflowed {
            return Some(0);
        }
        let last = self.last_event_ms.unwrap_or(first);
        let debounce_at = last.saturating_add(self.debounce_ms);
        let max_at = first.saturating_add(self.max_wait_ms);
        let deadline = debounce_at.min(max_at);
        Some(deadline.saturating_sub(now_ms))
    }

    pub fn flush(&mut self) -> Option<FlushedBatch> {
        if !self.saw_activity {
            return None;
        }
        let rename_hints = std::mem::take(&mut self.pending_renames)
            .into_values()
            .collect::<Vec<_>>();
        for change in pair_renames(rename_hints) {
            match merge_change(self.pending.get(&change.path), change) {
                MergeResult::Keep(next) => {
                    self.pending.insert(next.path.clone(), next);
                }
                MergeResult::Drop { path } => {
                    self.pending.remove(&path);
                }
            }
        }
        if self.pending.len() > self.max_paths {
            self.overflowed = true;
            self.pending.clear();
        }
        let changes = std::mem::take(&mut self.pending)
            .into_values()
            .collect::<Vec<_>>();
        let batch = FlushedBatch {
            changes,
            last_event_id: self.max_event_id,
            overflow: self.overflowed,
        };
        self.first_event_ms = None;
        self.last_event_ms = None;
        self.overflowed = false;
        self.saw_activity = false;
        Some(batch)
    }
}

impl Default for EventBatcher {
    fn default() -> Self {
        Self::new()
    }
}

enum MergeResult {
    Keep(PendingChange),
    Drop { path: String },
}

fn merge_change(existing: Option<&PendingChange>, incoming: PendingChange) -> MergeResult {
    let Some(existing) = existing else {
        return MergeResult::Keep(incoming);
    };

    let inode = incoming.inode.or(existing.inode);
    let is_dir = incoming.is_dir || existing.is_dir;
    let event_id = incoming.event_id.max(existing.event_id);
    let from_path = incoming
        .from_path
        .clone()
        .or_else(|| existing.from_path.clone());

    let kind = match (existing.kind, incoming.kind) {
        (FsChangeKind::Created, FsChangeKind::Removed) => {
            return MergeResult::Drop {
                path: incoming.path,
            };
        }
        (FsChangeKind::Created, FsChangeKind::Modified) => FsChangeKind::Created,
        (FsChangeKind::Created, FsChangeKind::Created) => FsChangeKind::Created,
        (FsChangeKind::Created, FsChangeKind::Moved) => FsChangeKind::Created,
        (FsChangeKind::Modified, FsChangeKind::Removed) => FsChangeKind::Removed,
        (FsChangeKind::Moved, FsChangeKind::Removed) => FsChangeKind::Removed,
        (FsChangeKind::Removed, FsChangeKind::Created) => FsChangeKind::Modified,
        (FsChangeKind::Removed, FsChangeKind::Moved) => FsChangeKind::Modified,
        (FsChangeKind::Removed, FsChangeKind::Modified) => FsChangeKind::Modified,
        (_, next) => next,
    };

    MergeResult::Keep(PendingChange {
        path: incoming.path,
        kind,
        from_path: if kind == FsChangeKind::Moved {
            from_path
        } else {
            incoming.from_path.or_else(|| {
                if existing.kind == FsChangeKind::Moved {
                    existing.from_path.clone()
                } else {
                    None
                }
            })
        },
        inode,
        is_dir,
        event_id,
    })
}

/// Pair rename halves that FSEvents reports as two `ItemRenamed` paths.
pub fn pair_renames(events: Vec<RenameHint>) -> Vec<PendingChange> {
    let mut missing = Vec::new();
    let mut present = Vec::new();
    let mut others = Vec::new();

    for event in events {
        if event.renamed {
            if event.exists {
                present.push(event);
            } else {
                missing.push(event);
            }
        } else {
            others.push(rename_hint_to_change(event));
        }
    }

    let mut used_present = vec![false; present.len()];
    for gone in missing {
        let inode_match = present.iter().enumerate().find(|(idx, dest)| {
            !used_present[*idx] && gone.inode.is_some() && gone.inode == dest.inode
        });
        let named = present
            .iter()
            .enumerate()
            .find(|(idx, dest)| !used_present[*idx] && names_match(&gone.path, &dest.path));
        if let Some((idx, dest)) = inode_match.or(named) {
            used_present[idx] = true;
            others.push(PendingChange {
                path: dest.path.clone(),
                kind: FsChangeKind::Moved,
                from_path: Some(gone.path),
                inode: dest.inode.or(gone.inode),
                is_dir: dest.is_dir || gone.is_dir,
                event_id: dest.event_id.max(gone.event_id),
            });
        } else {
            others.push(PendingChange {
                path: gone.path,
                kind: FsChangeKind::Removed,
                from_path: None,
                inode: gone.inode,
                is_dir: gone.is_dir,
                event_id: gone.event_id,
            });
        }
    }

    for (idx, dest) in present.into_iter().enumerate() {
        if used_present[idx] {
            continue;
        }
        others.push(PendingChange {
            path: dest.path,
            kind: FsChangeKind::Created,
            from_path: None,
            inode: dest.inode,
            is_dir: dest.is_dir,
            event_id: dest.event_id,
        });
    }

    others
}

fn names_match(a: &str, b: &str) -> bool {
    file_name(a) == file_name(b)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn rename_hint_to_change(event: RenameHint) -> PendingChange {
    PendingChange {
        path: event.path,
        kind: event.kind,
        from_path: None,
        inode: event.inode,
        is_dir: event.is_dir,
        event_id: event.event_id,
    }
}

#[derive(Debug, Clone)]
pub struct RenameHint {
    pub path: String,
    pub kind: FsChangeKind,
    pub renamed: bool,
    pub exists: bool,
    pub inode: Option<u64>,
    pub is_dir: bool,
    pub event_id: u64,
}

pub fn kind_from_item_flags(flags: u32, exists: bool) -> FsChangeKind {
    use super::flags::*;
    if flags & FLAG_ITEM_RENAMED != 0 {
        if exists {
            FsChangeKind::Created
        } else {
            FsChangeKind::Removed
        }
    } else if flags & FLAG_ITEM_REMOVED != 0 {
        FsChangeKind::Removed
    } else if flags & FLAG_ITEM_CREATED != 0 {
        FsChangeKind::Created
    } else {
        FsChangeKind::Modified
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, kind: FsChangeKind, event_id: u64) -> PendingChange {
        PendingChange {
            path: path.to_string(),
            kind,
            from_path: None,
            inode: Some(event_id),
            is_dir: false,
            event_id,
        }
    }

    #[test]
    fn coalesces_repeated_modifies_on_the_same_path() {
        let mut batcher = EventBatcher::with_limits(250, 800, 2048);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 10), 0);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 11), 20);
        batcher.push(change("/root/b.jpg", FsChangeKind::Created, 12), 40);
        let flushed = batcher.flush().unwrap();
        assert_eq!(flushed.changes.len(), 2);
        assert_eq!(flushed.last_event_id, 12);
        assert!(!flushed.overflow);
        assert_eq!(flushed.changes[0].path, "/root/a.jpg");
        assert_eq!(flushed.changes[0].kind, FsChangeKind::Modified);
        assert_eq!(flushed.changes[1].kind, FsChangeKind::Created);
    }

    #[test]
    fn create_then_delete_in_the_same_window_cancels_out() {
        let mut batcher = EventBatcher::new();
        batcher.push(change("/root/tmp.jpg", FsChangeKind::Created, 1), 0);
        batcher.push(change("/root/tmp.jpg", FsChangeKind::Removed, 2), 10);
        let flushed = batcher.flush().unwrap();
        assert!(flushed.changes.is_empty());
        assert_eq!(flushed.last_event_id, 2);
    }

    #[test]
    fn debounce_waits_for_idle_but_respects_max_wait() {
        let mut batcher = EventBatcher::with_limits(250, 800, 2048);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 1), 1_000);
        assert!(!batcher.should_flush(1_100));
        assert_eq!(batcher.millis_until_flush(1_100), Some(150));
        assert!(batcher.should_flush(1_250));

        let mut batcher = EventBatcher::with_limits(250, 800, 2048);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 1), 0);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 2), 200);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 3), 400);
        batcher.push(change("/root/a.jpg", FsChangeKind::Modified, 4), 600);
        assert!(!batcher.should_flush(700));
        assert!(batcher.should_flush(800));
    }

    #[test]
    fn tens_of_thousands_of_unique_paths_overflow_instead_of_emitting_each() {
        let mut batcher = EventBatcher::with_limits(250, 800, 2048);
        for i in 0..20_000 {
            batcher.push(
                change(&format!("/root/copy-{i}.jpg"), FsChangeKind::Created, i + 1),
                i,
            );
        }
        assert!(batcher.should_flush(20_000));
        let flushed = batcher.flush().unwrap();
        assert!(flushed.overflow);
        assert!(flushed.changes.is_empty());
        assert_eq!(flushed.last_event_id, 20_000);
    }

    #[test]
    fn does_not_pair_unrelated_rename_out_and_rename_in() {
        let paired = pair_renames(vec![
            RenameHint {
                path: "/root/gone.jpg".into(),
                kind: FsChangeKind::Removed,
                renamed: true,
                exists: false,
                inode: None,
                is_dir: false,
                event_id: 5,
            },
            RenameHint {
                path: "/root/arrived.jpg".into(),
                kind: FsChangeKind::Created,
                renamed: true,
                exists: true,
                inode: Some(77),
                is_dir: false,
                event_id: 6,
            },
        ]);
        assert_eq!(paired.len(), 2);
        assert!(paired
            .iter()
            .any(|c| c.kind == FsChangeKind::Removed && c.path.ends_with("gone.jpg")));
        assert!(paired
            .iter()
            .any(|c| c.kind == FsChangeKind::Created && c.path.ends_with("arrived.jpg")));
        assert!(!paired.iter().any(|c| c.kind == FsChangeKind::Moved));
    }

    #[test]
    fn pairs_renames_by_inode_even_when_names_differ() {
        let paired = pair_renames(vec![
            RenameHint {
                path: "/root/old.jpg".into(),
                kind: FsChangeKind::Removed,
                renamed: true,
                exists: false,
                inode: Some(42),
                is_dir: false,
                event_id: 5,
            },
            RenameHint {
                path: "/root/new-name.jpg".into(),
                kind: FsChangeKind::Created,
                renamed: true,
                exists: true,
                inode: Some(42),
                is_dir: false,
                event_id: 6,
            },
        ]);
        assert_eq!(paired.len(), 1);
        assert_eq!(paired[0].kind, FsChangeKind::Moved);
        assert_eq!(paired[0].from_path.as_deref(), Some("/root/old.jpg"));
    }

    #[test]
    fn flush_pairs_renames_across_the_whole_batch() {
        let mut batcher = EventBatcher::new();
        batcher.push_rename(
            RenameHint {
                path: "/root/old.jpg".into(),
                kind: FsChangeKind::Removed,
                renamed: true,
                exists: false,
                inode: None,
                is_dir: false,
                event_id: 1,
            },
            0,
        );
        batcher.push_rename(
            RenameHint {
                path: "/root/album/old.jpg".into(),
                kind: FsChangeKind::Created,
                renamed: true,
                exists: true,
                inode: Some(9),
                is_dir: false,
                event_id: 2,
            },
            10,
        );
        let flushed = batcher.flush().unwrap();
        assert_eq!(flushed.changes.len(), 1);
        assert_eq!(flushed.changes[0].kind, FsChangeKind::Moved);
    }

    #[test]
    fn pairs_renames_with_the_same_file_name() {
        let paired = pair_renames(vec![
            RenameHint {
                path: "/root/old.jpg".into(),
                kind: FsChangeKind::Removed,
                renamed: true,
                exists: false,
                inode: None,
                is_dir: false,
                event_id: 5,
            },
            RenameHint {
                path: "/root/new/old.jpg".into(),
                kind: FsChangeKind::Created,
                renamed: true,
                exists: true,
                inode: Some(99),
                is_dir: false,
                event_id: 6,
            },
        ]);
        assert_eq!(paired.len(), 1);
        assert_eq!(paired[0].kind, FsChangeKind::Moved);
        assert_eq!(paired[0].from_path.as_deref(), Some("/root/old.jpg"));
        assert_eq!(paired[0].path, "/root/new/old.jpg");
        assert_eq!(paired[0].inode, Some(99));
    }
}
