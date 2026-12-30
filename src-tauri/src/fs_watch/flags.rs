//! FSEvents flag constants and classification. Values match Apple's headers so
//! history / drop / rename handling can be unit-tested on Linux.

pub const FLAG_MUST_SCAN_SUBDIRS: u32 = 0x0000_0001;
pub const FLAG_USER_DROPPED: u32 = 0x0000_0002;
pub const FLAG_KERNEL_DROPPED: u32 = 0x0000_0004;
pub const FLAG_EVENT_IDS_WRAPPED: u32 = 0x0000_0008;
pub const FLAG_HISTORY_DONE: u32 = 0x0000_0010;
pub const FLAG_ROOT_CHANGED: u32 = 0x0000_0020;
pub const FLAG_ITEM_CREATED: u32 = 0x0000_0100;
pub const FLAG_ITEM_REMOVED: u32 = 0x0000_0200;
pub const FLAG_ITEM_INODE_META_MOD: u32 = 0x0000_0400;
pub const FLAG_ITEM_RENAMED: u32 = 0x0000_0800;
pub const FLAG_ITEM_MODIFIED: u32 = 0x0000_1000;
pub const FLAG_ITEM_FINDER_INFO_MOD: u32 = 0x0000_2000;
pub const FLAG_ITEM_CHANGE_OWNER: u32 = 0x0000_4000;
pub const FLAG_ITEM_XATTR_MOD: u32 = 0x0000_8000;
pub const FLAG_ITEM_IS_FILE: u32 = 0x0001_0000;
pub const FLAG_ITEM_IS_DIR: u32 = 0x0002_0000;
pub const FLAG_ITEM_IS_SYMLINK: u32 = 0x0004_0000;

pub const CREATE_FLAG_USE_CF_TYPES: u32 = 0x0000_0001;
pub const CREATE_FLAG_NO_DEFER: u32 = 0x0000_0002;
pub const CREATE_FLAG_WATCH_ROOT: u32 = 0x0000_0004;
pub const CREATE_FLAG_FILE_EVENTS: u32 = 0x0000_0010;

/// File-level recursive watch of the selected root, including root rename/delete.
pub const STREAM_CREATE_FLAGS: u32 = CREATE_FLAG_USE_CF_TYPES
    | CREATE_FLAG_NO_DEFER
    | CREATE_FLAG_WATCH_ROOT
    | CREATE_FLAG_FILE_EVENTS;

/// `kFSEventStreamEventIdSinceNow`
pub const EVENT_ID_SINCE_NOW: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventClass {
    HistoryDone,
    RootChanged,
    MustScan,
    Item,
    Ignore,
}

pub fn history_unusable_flags(flags: u32) -> bool {
    flags
        & (FLAG_MUST_SCAN_SUBDIRS
            | FLAG_USER_DROPPED
            | FLAG_KERNEL_DROPPED
            | FLAG_EVENT_IDS_WRAPPED)
        != 0
}

pub fn classify_flags(flags: u32) -> EventClass {
    if flags & FLAG_HISTORY_DONE != 0 {
        return EventClass::HistoryDone;
    }
    if flags & FLAG_ROOT_CHANGED != 0 {
        return EventClass::RootChanged;
    }
    if history_unusable_flags(flags) {
        return EventClass::MustScan;
    }
    if flags
        & (FLAG_ITEM_CREATED
            | FLAG_ITEM_REMOVED
            | FLAG_ITEM_RENAMED
            | FLAG_ITEM_MODIFIED
            | FLAG_ITEM_INODE_META_MOD
            | FLAG_ITEM_FINDER_INFO_MOD
            | FLAG_ITEM_CHANGE_OWNER
            | FLAG_ITEM_XATTR_MOD)
        != 0
    {
        return EventClass::Item;
    }
    EventClass::Ignore
}

pub fn item_is_dir(flags: u32) -> bool {
    flags & FLAG_ITEM_IS_DIR != 0 && flags & FLAG_ITEM_IS_SYMLINK == 0
}

pub fn item_is_file(flags: u32) -> bool {
    flags & FLAG_ITEM_IS_FILE != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_done_and_root_changed_take_priority() {
        assert_eq!(classify_flags(FLAG_HISTORY_DONE), EventClass::HistoryDone);
        assert_eq!(
            classify_flags(FLAG_ROOT_CHANGED | FLAG_ITEM_REMOVED),
            EventClass::RootChanged
        );
    }

    #[test]
    fn dropped_or_wrapped_ids_require_scan() {
        assert!(history_unusable_flags(FLAG_MUST_SCAN_SUBDIRS));
        assert!(history_unusable_flags(FLAG_USER_DROPPED));
        assert!(history_unusable_flags(FLAG_KERNEL_DROPPED));
        assert!(history_unusable_flags(FLAG_EVENT_IDS_WRAPPED));
        assert_eq!(
            classify_flags(FLAG_KERNEL_DROPPED | FLAG_MUST_SCAN_SUBDIRS),
            EventClass::MustScan
        );
        assert!(!history_unusable_flags(FLAG_ITEM_CREATED));
    }

    #[test]
    fn file_level_flags_are_item_events() {
        assert_eq!(classify_flags(FLAG_ITEM_CREATED), EventClass::Item);
        assert_eq!(classify_flags(FLAG_ITEM_RENAMED), EventClass::Item);
        assert_eq!(classify_flags(FLAG_ITEM_MODIFIED), EventClass::Item);
        assert_eq!(classify_flags(FLAG_ITEM_REMOVED), EventClass::Item);
        assert!(item_is_dir(FLAG_ITEM_IS_DIR | FLAG_ITEM_CREATED));
        assert!(!item_is_dir(FLAG_ITEM_IS_FILE | FLAG_ITEM_CREATED));
        assert!(!item_is_dir(FLAG_ITEM_IS_DIR | FLAG_ITEM_IS_SYMLINK));
        assert!(item_is_file(FLAG_ITEM_IS_FILE | FLAG_ITEM_CREATED));
        assert_eq!(FLAG_ITEM_IS_SYMLINK, 0x0004_0000);
    }

    #[test]
    fn stream_create_flags_watch_files_under_the_root() {
        assert_eq!(
            STREAM_CREATE_FLAGS,
            CREATE_FLAG_USE_CF_TYPES
                | CREATE_FLAG_NO_DEFER
                | CREATE_FLAG_WATCH_ROOT
                | CREATE_FLAG_FILE_EVENTS
        );
    }
}
