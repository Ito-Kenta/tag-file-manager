use crate::error::AppError;
use crate::file_kind::{
    can_generate_thumbnail, classify_name, extension_of, is_previewable_image,
    is_previewable_video, FileKind,
};
use serde::Serialize;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Identity fields kept on each listing row so a later SQLite metadata store
/// can attach notes by file id / size / partial hash without changing the browser.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIdentity {
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub inode: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntryDto {
    pub name: String,
    pub path: String,
    pub kind: FileKind,
    pub extension: Option<String>,
    pub identity: FileIdentity,
    pub hidden: bool,
    pub dataless: bool,
    pub thumbnail_eligible: bool,
    pub previewable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDirectoryResponse {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<DirEntryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderNodeDto {
    pub name: String,
    pub path: String,
}

pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

pub fn compare_names(a: &str, b: &str) -> Ordering {
    let a_lower = a.to_lowercase();
    let b_lower = b.to_lowercase();
    match natural_cmp(&a_lower, &b_lower) {
        Ordering::Equal => a.cmp(b),
        other => other,
    }
}

fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut a_chars = a.chars().peekable();
    let mut b_chars = b.chars().peekable();

    loop {
        match (a_chars.peek().copied(), b_chars.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let a_num = take_number(&mut a_chars);
                let b_num = take_number(&mut b_chars);
                match a_num.cmp(&b_num) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            (Some(ac), Some(bc)) => {
                a_chars.next();
                b_chars.next();
                match ac.cmp(&bc) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
        }
    }
}

fn take_number(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> u128 {
    let mut value: u128 = 0;
    while let Some(c) = chars.peek().copied() {
        if let Some(d) = c.to_digit(10) {
            chars.next();
            value = value.saturating_mul(10).saturating_add(d as u128);
        } else {
            break;
        }
    }
    value
}

pub fn sort_entries(entries: &mut [DirEntryDto]) {
    entries.sort_by(|a, b| {
        let a_folder = a.kind == FileKind::Folder;
        let b_folder = b.kind == FileKind::Folder;
        match (a_folder, b_folder) {
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            _ => compare_names(&a.name, &b.name),
        }
    });
}

pub fn canonicalize_existing(path: &Path) -> Result<PathBuf, AppError> {
    fs::canonicalize(path).map_err(AppError::from_io)
}

pub fn ensure_within_root(root: &Path, path: &Path) -> Result<PathBuf, AppError> {
    let root = canonicalize_existing(root)?;
    let candidate = if path.exists() {
        canonicalize_existing(path)?
    } else {
        return Err(AppError::NotFound);
    };
    if candidate == root || candidate.starts_with(&root) {
        Ok(candidate)
    } else {
        Err(AppError::OutsideRoot)
    }
}

pub fn parent_within_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = canonicalize_existing(root).ok()?;
    let path = canonicalize_existing(path).ok()?;
    if path == root {
        return None;
    }
    let parent = path.parent()?.to_path_buf();
    if parent == root || parent.starts_with(&root) {
        Some(parent)
    } else {
        None
    }
}

fn metadata_modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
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

pub const SF_DATALESS: u32 = 0x4000_0000;
pub const UF_DATALESS: u32 = 0x4000_0000;
pub const UBIQUITOUS_NOT_DOWNLOADED: &str = "NSURLUbiquitousItemDownloadingStatusNotDownloaded";

/// Pure metadata check used by tests. Does not inspect file contents.
pub fn is_cloud_only_attrs(flags: u32, ubiquitous: bool, downloading_status: Option<&str>) -> bool {
    if flags & SF_DATALESS != 0 || flags & UF_DATALESS != 0 {
        return true;
    }
    if downloading_status == Some(UBIQUITOUS_NOT_DOWNLOADED) {
        return true;
    }
    let _ = ubiquitous;
    false
}

pub fn is_dataless_stat_only(meta: &fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    let flags = {
        use std::os::macos::fs::MetadataExt;
        meta.st_flags()
    };
    #[cfg(not(target_os = "macos"))]
    let flags = {
        let _ = meta;
        0
    };
    is_cloud_only_attrs(flags, false, None)
}

/// iCloud / File Provider placeholders. Reading these for thumbnails can trigger a download.
/// NSURL queries are reserved for preview, thumbnail generation, and async probes.
pub fn is_dataless_path(path: Option<&Path>, meta: &fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    let flags = {
        use std::os::macos::fs::MetadataExt;
        meta.st_flags()
    };
    #[cfg(not(target_os = "macos"))]
    let flags = {
        let _ = meta;
        0
    };

    if is_cloud_only_attrs(flags, false, None) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(path) = path {
            return native_cloud_only(path);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
    false
}

#[cfg(target_os = "macos")]
fn native_cloud_only(path: &Path) -> bool {
    use std::ffi::CString;
    extern "C" {
        fn tfm_is_cloud_only(path: *const std::os::raw::c_char) -> i32;
    }
    let Ok(c_path) = CString::new(path.to_string_lossy().as_bytes()) else {
        return false;
    };
    unsafe { tfm_is_cloud_only(c_path.as_ptr()) == 1 }
}

pub fn is_hidden_metadata(name: &str, meta: &fs::Metadata) -> bool {
    if is_hidden_name(name) {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const UF_HIDDEN: u32 = 0x0000_8000;
        if meta.st_flags() & UF_HIDDEN != 0 {
            return true;
        }
    }
    let _ = meta;
    false
}

fn entry_from_path(path: &Path, show_hidden: bool) -> Result<Option<DirEntryDto>, AppError> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            return Ok(Some(DirEntryDto {
                name: name.clone(),
                path: path.to_string_lossy().into_owned(),
                kind: FileKind::Other,
                extension: extension_of(&name),
                identity: FileIdentity {
                    size: 0,
                    modified_ms: None,
                    inode: None,
                },
                hidden: is_hidden_name(&name),
                dataless: false,
                thumbnail_eligible: false,
                previewable: false,
            }));
        }
        Err(err) => return Err(AppError::from_io(err)),
    };

    let hidden = is_hidden_metadata(&name, &meta);
    if hidden && !show_hidden {
        return Ok(None);
    }

    let is_dir = meta.is_dir() || (meta.is_symlink() && path.is_dir());
    let kind = classify_name(&name, is_dir);
    let dataless = is_dataless_stat_only(&meta);
    let previewable = match kind {
        FileKind::Image => is_previewable_image(&name) && !dataless,
        FileKind::Video => is_previewable_video(&name) && !dataless,
        _ => false,
    };

    Ok(Some(DirEntryDto {
        name: name.clone(),
        path: path.to_string_lossy().into_owned(),
        kind,
        extension: extension_of(&name),
        identity: FileIdentity {
            size: if is_dir { 0 } else { meta.len() },
            modified_ms: metadata_modified_ms(&meta),
            inode: metadata_inode(&meta),
        },
        hidden,
        dataless,
        thumbnail_eligible: can_generate_thumbnail(kind) && !dataless,
        previewable,
    }))
}

pub fn list_directory(
    root: &Path,
    path: &Path,
    show_hidden: bool,
) -> Result<ListDirectoryResponse, AppError> {
    let dir = ensure_within_root(root, path)?;
    let meta = fs::metadata(&dir).map_err(AppError::from_io)?;
    if !meta.is_dir() {
        return Err(AppError::NotADirectory);
    }

    debug_assert!(!listing_uses_native_cloud_query());
    if dir != root && crate::ignore::is_ignored(root, &dir, true) {
        return Ok(ListDirectoryResponse {
            path: dir.to_string_lossy().into_owned(),
            parent: parent_within_root(root, &dir).map(|p| p.to_string_lossy().into_owned()),
            entries: Vec::new(),
        });
    }
    let reader = fs::read_dir(&dir).map_err(AppError::from_io)?;
    let mut entries = Vec::new();
    for item in reader {
        let item = item.map_err(AppError::from_io)?;
        let path = item.path();
        let is_dir = item
            .file_type()
            .map(|kind| kind.is_dir() || (kind.is_symlink() && path.is_dir()))
            .unwrap_or(false);
        if crate::ignore::is_ignored(root, &path, is_dir) {
            continue;
        }
        if let Some(entry) = entry_from_path(&path, show_hidden)? {
            entries.push(entry);
        }
    }
    sort_entries(&mut entries);

    Ok(ListDirectoryResponse {
        path: dir.to_string_lossy().into_owned(),
        parent: parent_within_root(root, &dir).map(|p| p.to_string_lossy().into_owned()),
        entries,
    })
}

pub fn list_child_folders(
    root: &Path,
    path: &Path,
    show_hidden: bool,
) -> Result<Vec<FolderNodeDto>, AppError> {
    let listing = list_directory(root, path, show_hidden)?;
    Ok(listing
        .entries
        .into_iter()
        .filter(|e| e.kind == FileKind::Folder)
        .map(|e| FolderNodeDto {
            name: e.name,
            path: e.path,
        })
        .collect())
}

pub fn listing_uses_native_cloud_query() -> bool {
    false
}

pub fn probe_cloud_paths(root: &Path, paths: &[String]) -> Result<Vec<(String, bool)>, AppError> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        let resolved = ensure_within_root(root, Path::new(path))?;
        let meta = fs::symlink_metadata(&resolved).map_err(AppError::from_io)?;
        out.push((
            resolved.to_string_lossy().into_owned(),
            is_dataless_path(Some(&resolved), &meta),
        ));
    }
    Ok(out)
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
    fn lists_only_immediate_children_and_hides_dotfiles() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("Album")).unwrap();
        fs::create_dir(root.join("Album").join("nested")).unwrap();
        write_file(&root.join("photo.JPG"), b"not-a-real-jpeg");
        write_file(&root.join(".secret"), b"hidden");
        write_file(&root.join("notes.txt"), b"hello");

        let listing = list_directory(root, root, false).unwrap();
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Album", "notes.txt", "photo.JPG"]);
        assert!(listing.parent.is_none());
        assert_eq!(listing.entries[0].kind, FileKind::Folder);
        assert_eq!(listing.entries[2].kind, FileKind::Image);
        assert!(listing.entries[2].thumbnail_eligible);
    }

    #[test]
    fn sorts_by_name_with_natural_numeric_order() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write_file(&root.join("img10.jpg"), b"a");
        write_file(&root.join("img2.jpg"), b"a");
        write_file(&root.join("Img1.jpg"), b"a");
        fs::create_dir(root.join("zeta")).unwrap();
        fs::create_dir(root.join("Alpha")).unwrap();

        let listing = list_directory(root, root, false).unwrap();
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Alpha", "zeta", "Img1.jpg", "img2.jpg", "img10.jpg"]
        );
    }

    #[test]
    fn empty_folder_returns_no_entries() {
        let dir = tempdir().unwrap();
        let listing = list_directory(dir.path(), dir.path(), false).unwrap();
        assert!(listing.entries.is_empty());
    }

    #[test]
    fn parent_stays_inside_selected_root() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let child = root.join("child");
        fs::create_dir(&child).unwrap();

        let listing = list_directory(root, &child, false).unwrap();
        assert_eq!(
            listing.parent.as_deref(),
            Some(root.canonicalize().unwrap().to_str().unwrap())
        );

        let outside = tempdir().unwrap();
        let err = list_directory(root, outside.path(), false).unwrap_err();
        assert!(matches!(err, AppError::OutsideRoot | AppError::NotFound));
    }

    #[cfg(unix)]
    #[test]
    fn permission_denied_is_reported() {
        if libc_geteuid() == 0 {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        let err = list_directory(dir.path(), &locked, false).unwrap_err();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(err, AppError::PermissionDenied));
    }

    #[cfg(unix)]
    fn libc_geteuid() -> u32 {
        extern "C" {
            fn geteuid() -> u32;
        }
        unsafe { geteuid() }
    }

    #[test]
    fn child_folders_exclude_files() {
        let dir = tempdir().unwrap();
        fs::create_dir(dir.path().join("b")).unwrap();
        fs::create_dir(dir.path().join("a")).unwrap();
        write_file(&dir.path().join("z.jpg"), b"x");
        let folders = list_child_folders(dir.path(), dir.path(), false).unwrap();
        let names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["a", "b"]);
    }

    #[test]
    fn cloud_only_attrs_cover_dataless_flag_and_file_provider_status() {
        assert!(is_cloud_only_attrs(SF_DATALESS, false, None));
        assert!(is_cloud_only_attrs(UF_DATALESS, false, None));
        assert!(is_cloud_only_attrs(
            0,
            true,
            Some(UBIQUITOUS_NOT_DOWNLOADED)
        ));
        assert!(is_cloud_only_attrs(
            0,
            false,
            Some(UBIQUITOUS_NOT_DOWNLOADED)
        ));
        assert!(!is_cloud_only_attrs(
            0,
            true,
            Some("NSURLUbiquitousItemDownloadingStatusCurrent")
        ));
        assert!(!is_cloud_only_attrs(0, false, None));
    }

    #[test]
    fn asset_protocol_scope_is_app_cache_not_user_cache() {
        let raw = std::fs::read_to_string("tauri.conf.json").unwrap();
        assert!(raw.contains("$APPCACHE/**/*"));
        assert!(!raw.contains("\"$CACHE/**/*\""));
        assert!(!raw.contains("\"$CACHE/**\""));
    }

    #[test]
    fn listing_does_not_issue_native_cloud_queries() {
        assert!(!listing_uses_native_cloud_query());
        let dir = tempdir().unwrap();
        write_file(&dir.path().join("photo.jpg"), b"abc");
        let listing = list_directory(dir.path(), dir.path(), false).unwrap();
        assert_eq!(listing.entries.len(), 1);
        assert!(!listing.entries[0].dataless);
    }

    #[test]
    fn cloud_probe_stays_inside_root() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("photo.jpg");
        write_file(&file, b"abc");
        let rows = probe_cloud_paths(dir.path(), &[file.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].1);
    }

    #[test]
    fn listing_and_sidebar_omit_ignored_files_and_folders() {
        let dir = tempdir().unwrap();
        let settings_dir = tempdir().unwrap();
        let root = dir.path();
        let _guard = crate::ignore::IgnoreTestGuard::install(
            settings_dir.path().join("ignore-patterns.json"),
            &crate::ignore::default_patterns(),
            Some(root),
        );
        fs::create_dir(root.join("Album")).unwrap();
        fs::create_dir(root.join("node_modules")).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        write_file(&root.join("photo.JPG"), b"not-a-real-jpeg");
        write_file(&root.join(".DS_Store"), b"ds");
        write_file(&root.join("scratch.tmp"), b"tmp");
        write_file(&root.join("Thumbs.db"), b"thumbs");

        let listing = list_directory(root, root, true).unwrap();
        let names: Vec<_> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Album", "photo.JPG"]);

        let folders = list_child_folders(root, root, true).unwrap();
        let folder_names: Vec<_> = folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(folder_names, vec!["Album"]);
    }
}
