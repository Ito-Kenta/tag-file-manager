use crate::error::AppError;
use crate::folder::is_dataless_path;
use serde::Serialize;
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Bytes taken from the head, middle, and tail of a file for the partial hash.
pub const PARTIAL_HASH_CHUNK_BYTES: u64 = 2 * 1024 * 1024;

const PARTIAL_HASH_DOMAIN: &[u8] = b"tfm-partial-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileFingerprint {
    pub path: String,
    pub file_id: Option<u64>,
    pub volume_id: Option<String>,
    pub size: u64,
    pub modified_ms: Option<u64>,
    pub created_ns: Option<u64>,
    pub partial_hash: Option<String>,
    pub full_hash: Option<String>,
    pub dataless: bool,
    pub stable_volume_id: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialHashOutcome {
    pub hash: String,
    pub bytes_read: u64,
}

pub fn default_metadata_db_path() -> PathBuf {
    metadata_db_path_for_home(&home_dir())
}

pub fn metadata_db_path_for_home(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("com.tagfilemanager.app")
        .join("metadata.sqlite")
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn compute_fingerprint(path: &Path) -> Result<FileFingerprint, AppError> {
    compute_fingerprint_with_chunk(path, PARTIAL_HASH_CHUNK_BYTES).map(|(fp, _)| fp)
}

pub fn compute_fingerprint_with_chunk(
    path: &Path,
    chunk_bytes: u64,
) -> Result<(FileFingerprint, u64), AppError> {
    let link_meta = fs::symlink_metadata(path).map_err(AppError::from_io)?;
    if !should_read_file_contents(is_dataless_path(Some(path), &link_meta)) {
        return fingerprint_without_content(path, &link_meta, true);
    }

    let resolved = fs::canonicalize(path).map_err(AppError::from_io)?;
    let meta = fs::metadata(&resolved).map_err(AppError::from_io)?;
    if !meta.is_file() {
        return Err(AppError::Io("通常ファイルではありません".into()));
    }
    if !should_read_file_contents(is_dataless_path(Some(&resolved), &meta)) {
        return fingerprint_without_content(&resolved, &meta, true);
    }

    let (partial_hash, bytes_read) = match partial_hash_for_path(&resolved, meta.len(), chunk_bytes)
    {
        Ok(outcome) => (Some(outcome.hash), outcome.bytes_read),
        Err(err) => return Err(AppError::from_io(err)),
    };

    Ok((
        FileFingerprint {
            path: resolved.to_string_lossy().into_owned(),
            file_id: file_id_of(&resolved, &meta),
            volume_id: volume_id_of(&resolved, &meta),
            size: meta.len(),
            modified_ms: modified_ms(&meta),
            created_ns: created_ns(&meta),
            partial_hash,
            full_hash: None,
            dataless: false,
            stable_volume_id: volume_id_is_stable(&resolved, &meta),
        },
        bytes_read,
    ))
}

#[cfg(test)]
pub fn fingerprint_without_content_for_path(path: &Path) -> Result<FileFingerprint, AppError> {
    let meta = fs::symlink_metadata(path).map_err(AppError::from_io)?;
    fingerprint_without_content(path, &meta, true).map(|(fp, _)| fp)
}

fn fingerprint_without_content(
    path: &Path,
    meta: &Metadata,
    dataless: bool,
) -> Result<(FileFingerprint, u64), AppError> {
    let stored_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok((
        FileFingerprint {
            path: stored_path.to_string_lossy().into_owned(),
            file_id: file_id_of(&stored_path, meta),
            volume_id: volume_id_of(&stored_path, meta),
            size: meta.len(),
            modified_ms: modified_ms(meta),
            created_ns: created_ns(meta),
            partial_hash: None,
            full_hash: None,
            dataless,
            stable_volume_id: volume_id_is_stable(&stored_path, meta),
        },
        0,
    ))
}

pub fn should_read_file_contents(dataless: bool) -> bool {
    !dataless
}

pub fn partial_hash_for_path(
    path: &Path,
    size: u64,
    chunk_bytes: u64,
) -> io::Result<PartialHashOutcome> {
    let file = File::open(path)?;
    partial_hash_from_file(&file, size, chunk_bytes)
}

pub fn partial_hash_from_file(
    file: &File,
    size: u64,
    chunk_bytes: u64,
) -> io::Result<PartialHashOutcome> {
    let windows = merged_sample_windows(size, chunk_bytes.max(1));
    let mut hasher = blake3::Hasher::new();
    hasher.update(PARTIAL_HASH_DOMAIN);
    hasher.update(&size.to_le_bytes());

    let mut bytes_read = 0u64;
    for (offset, len) in windows {
        hasher.update(&offset.to_le_bytes());
        hasher.update(&len.to_le_bytes());
        let buf = read_exact_at(file, offset, len as usize)?;
        bytes_read += buf.len() as u64;
        hasher.update(&buf);
    }

    Ok(PartialHashOutcome {
        hash: hasher.finalize().to_hex().to_string(),
        bytes_read,
    })
}

pub fn sample_windows(size: u64, chunk_bytes: u64) -> Vec<(u64, u64)> {
    if size == 0 {
        return Vec::new();
    }
    let chunk = chunk_bytes.min(size);
    let head = (0, chunk);
    let mid_start = size.saturating_sub(chunk) / 2;
    let mid_len = chunk.min(size - mid_start);
    let tail_start = size.saturating_sub(chunk);
    let tail = (tail_start, size - tail_start);
    vec![head, (mid_start, mid_len), tail]
}

pub fn merged_sample_windows(size: u64, chunk_bytes: u64) -> Vec<(u64, u64)> {
    let mut windows = sample_windows(size, chunk_bytes);
    windows.sort_by_key(|w| w.0);
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, len) in windows {
        if len == 0 {
            continue;
        }
        if let Some((prev_start, prev_len)) = merged.last_mut() {
            let prev_end = prev_start.saturating_add(*prev_len);
            let end = start.saturating_add(len);
            if start <= prev_end {
                *prev_len = end.max(prev_end) - *prev_start;
                continue;
            }
        }
        merged.push((start, len));
    }
    merged
}

fn read_exact_at(file: &File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut read = 0usize;
    while read < len {
        let n = read_at(file, &mut buf[read..], offset + read as u64)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "partial hash window reached EOF",
            ));
        }
        read += n;
    }
    Ok(buf)
}

fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_at(buf, offset)
    }
    #[cfg(not(unix))]
    {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = file.try_clone()?;
        file.seek(SeekFrom::Start(offset))?;
        file.read(buf)
    }
}

fn modified_ms(meta: &Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

fn created_ns(meta: &Metadata) -> Option<u64> {
    meta.created()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
}

fn file_id_of(path: &Path, meta: &Metadata) -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        if let Some(id) = macos_file_id(path) {
            return Some(id);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        Some(meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = (path, meta);
        None
    }
}

fn volume_id_of(path: &Path, meta: &Metadata) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(uuid) = macos_volume_uuid(path) {
            return Some(uuid);
        }
        let _ = meta;
        None
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        Some(format!("{:x}", meta.dev()))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, meta);
        None
    }
}

/// True when this path may use file-ID follow (APFS, or a test override).
/// Uses metadata only and does not open file contents.
pub fn volume_id_is_stable_for_path(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => volume_id_is_stable(path, &meta),
        Err(_) => false,
    }
}

fn volume_id_is_stable(path: &Path, meta: &Metadata) -> bool {
    if volume_id_of(path, meta).is_none() {
        return false;
    }
    file_id_follow_enabled(path)
}

fn file_id_follow_enabled(path: &Path) -> bool {
    #[cfg(test)]
    {
        if let Some(forced) = file_id_follow_override() {
            return forced;
        }
    }
    filesystem_is_apfs(path)
}

fn filesystem_is_apfs(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos_filesystem_type(path).as_deref() == Some("apfs")
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

#[cfg(target_os = "macos")]
fn macos_filesystem_type(path: &Path) -> Option<String> {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut buf = unsafe { std::mem::zeroed::<libc::statfs>() };
    let rc = unsafe { libc::statfs(c_path.as_ptr(), &mut buf) };
    if rc != 0 {
        return None;
    }
    let name = unsafe { CStr::from_ptr(buf.f_fstypename.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
thread_local! {
    static FILE_ID_FOLLOW_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn file_id_follow_override() -> Option<bool> {
    FILE_ID_FOLLOW_OVERRIDE.with(std::cell::Cell::get)
}

#[cfg(test)]
pub struct FileIdFollowGuard;

#[cfg(test)]
impl Drop for FileIdFollowGuard {
    fn drop(&mut self) {
        FILE_ID_FOLLOW_OVERRIDE.with(|value| value.set(None));
    }
}

#[cfg(test)]
pub fn override_file_id_follow(enabled: bool) -> FileIdFollowGuard {
    FILE_ID_FOLLOW_OVERRIDE.with(|value| value.set(Some(enabled)));
    FileIdFollowGuard
}

pub fn volume_is_mounted(volume_id: &str) -> bool {
    mounted_volume_ids()
        .map(|ids| ids.iter().any(|id| id == volume_id))
        .unwrap_or(false)
}

fn mounted_volume_ids() -> Option<Vec<String>> {
    #[cfg(target_os = "macos")]
    {
        macos_mounted_volume_ids()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux_mounted_volume_ids()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn linux_mounted_volume_ids() -> Option<Vec<String>> {
    use std::os::unix::fs::MetadataExt;
    let mountinfo = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let mut ids = Vec::new();
    for line in mountinfo.lines() {
        let Some(mount_point) = line.split_whitespace().nth(4) else {
            continue;
        };
        let decoded = mount_point.replace("\\040", " ");
        if let Ok(meta) = fs::metadata(&decoded) {
            let id = format!("{:x}", meta.dev());
            if !ids.iter().any(|existing| existing == &id) {
                ids.push(id);
            }
        }
    }
    Some(ids)
}

#[cfg(target_os = "macos")]
fn macos_mounted_volume_ids() -> Option<Vec<String>> {
    let mut ids = Vec::new();
    let mut roots = vec![PathBuf::from("/")];
    if let Ok(entries) = fs::read_dir("/Volumes") {
        for entry in entries.flatten() {
            roots.push(entry.path());
        }
    }
    for root in roots {
        if let Some(uuid) = macos_volume_uuid(&root) {
            if !ids.iter().any(|existing| existing == &uuid) {
                ids.push(uuid);
            }
        }
    }
    Some(ids)
}

#[cfg(target_os = "macos")]
fn macos_file_id(path: &Path) -> Option<u64> {
    const ATTR_CMN_FILEID: u32 = 0x0200_0000;
    let buf = getattrlist_buf(path, ATTR_CMN_FILEID, 0)?;
    parse_u64_attr(&buf)
}

#[cfg(target_os = "macos")]
fn macos_volume_uuid(path: &Path) -> Option<String> {
    const ATTR_VOL_INFO: u32 = 0x8000_0000;
    const ATTR_VOL_UUID: u32 = 0x0004_0000;
    let buf = getattrlist_buf(path, 0, ATTR_VOL_INFO | ATTR_VOL_UUID)?;
    parse_uuid_attr(&buf)
}

#[cfg(target_os = "macos")]
fn getattrlist_buf(path: &Path, commonattr: u32, volattr: u32) -> Option<Vec<u8>> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    #[repr(C)]
    struct AttrList {
        bitmapcount: u16,
        reserved: u16,
        commonattr: u32,
        volattr: u32,
        dirattr: u32,
        fileattr: u32,
        forkattr: u32,
    }

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut attrs = AttrList {
        bitmapcount: 5,
        reserved: 0,
        commonattr,
        volattr,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    let mut buf = vec![0u8; 128];
    let rc = unsafe {
        libc::getattrlist(
            c_path.as_ptr(),
            &mut attrs as *mut AttrList as *mut libc::c_void,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len(),
            libc::FSOPT_NOFOLLOW,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(buf)
}

#[cfg(target_os = "macos")]
fn parse_u64_attr(buf: &[u8]) -> Option<u64> {
    if buf.len() < 12 {
        return None;
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&buf[4..12]);
    Some(u64::from_ne_bytes(bytes))
}

#[cfg(target_os = "macos")]
fn parse_uuid_attr(buf: &[u8]) -> Option<String> {
    if buf.len() < 20 {
        return None;
    }
    let uuid = &buf[4..20];
    if uuid.iter().all(|b| *b == 0) {
        return None;
    }
    Some(hex::encode(uuid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};
    use tempfile::tempdir;

    fn write_bytes(path: &Path, contents: &[u8]) {
        fs::write(path, contents).unwrap();
    }

    #[test]
    fn default_db_path_is_under_application_support() {
        let path = metadata_db_path_for_home(Path::new("/Users/demo"));
        let rendered = path.to_string_lossy();
        assert!(rendered.contains("Library/Application Support"));
        assert!(rendered.ends_with("metadata.sqlite"));
        assert_eq!(
            default_metadata_db_path(),
            metadata_db_path_for_home(&home_dir())
        );
    }

    #[test]
    fn partial_hash_is_stable_and_changes_with_content() {
        let dir = tempdir().unwrap();
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        write_bytes(&a, b"hello-fingerprint");
        write_bytes(&b, b"hello-fingerprint");
        let ha = compute_fingerprint(&a).unwrap();
        let hb = compute_fingerprint(&b).unwrap();
        assert_eq!(ha.partial_hash, hb.partial_hash);
        assert_eq!(ha.partial_hash.as_ref().unwrap().len(), 64);
        assert!(ha.full_hash.is_none());

        write_bytes(&b, b"hello-fingerprint!");
        let hb2 = compute_fingerprint(&b).unwrap();
        assert_ne!(ha.partial_hash, hb2.partial_hash);
    }

    #[test]
    fn fingerprint_does_not_modify_original_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("orig.bin");
        write_bytes(&path, b"do-not-touch");
        let before = fs::read(&path).unwrap();
        let meta_before = fs::metadata(&path).unwrap();
        let _ = compute_fingerprint(&path).unwrap();
        let after = fs::read(&path).unwrap();
        let meta_after = fs::metadata(&path).unwrap();
        assert_eq!(before, after);
        assert_eq!(meta_before.len(), meta_after.len());
        assert_eq!(
            meta_before.modified().unwrap(),
            meta_after.modified().unwrap()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(meta_before.ino(), meta_after.ino());
        }
    }

    #[test]
    fn large_sparse_file_partial_hash_does_not_read_whole_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("huge.bin");
        let size: u64 = 10 * 1024 * 1024 * 1024;
        {
            let mut file = File::create(&path).unwrap();
            file.set_len(size).unwrap();
            file.write_all(b"HEAD-BYTES").unwrap();
            file.seek(SeekFrom::Start(size / 2)).unwrap();
            file.write_all(b"MID-BYTES").unwrap();
            file.seek(SeekFrom::Start(size - 9)).unwrap();
            file.write_all(b"TAIL-BYTE").unwrap();
        }

        let (fp, bytes_read) =
            compute_fingerprint_with_chunk(&path, PARTIAL_HASH_CHUNK_BYTES).unwrap();
        assert_eq!(fp.size, size);
        assert!(fp.partial_hash.is_some());
        let max_read = PARTIAL_HASH_CHUNK_BYTES * 3;
        assert!(
            bytes_read <= max_read,
            "read {bytes_read} bytes from a {size} byte file"
        );
        assert!(bytes_read < size / 100);
        assert!(fp.file_id.is_some());
        assert!(fp.volume_id.is_some());
    }

    #[test]
    fn small_file_windows_merge_to_a_single_read() {
        let windows = merged_sample_windows(100, PARTIAL_HASH_CHUNK_BYTES);
        assert_eq!(windows, vec![(0, 100)]);
    }

    #[test]
    fn ten_gigabyte_windows_stay_at_head_mid_tail() {
        let size = 10 * 1024 * 1024 * 1024;
        let windows = merged_sample_windows(size, PARTIAL_HASH_CHUNK_BYTES);
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0], (0, PARTIAL_HASH_CHUNK_BYTES));
        assert_eq!(windows[2].0, size - PARTIAL_HASH_CHUNK_BYTES);
        let covered: u64 = windows.iter().map(|w| w.1).sum();
        assert_eq!(covered, PARTIAL_HASH_CHUNK_BYTES * 3);
    }

    #[test]
    fn dataless_files_are_not_opened_for_content() {
        assert!(!should_read_file_contents(true));
        assert!(should_read_file_contents(false));
    }

    #[cfg(unix)]
    #[test]
    fn identity_only_fingerprint_does_not_open_file_contents() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir().unwrap();
        let path = dir.path().join("cloud-placeholder.bin");
        write_bytes(&path, b"secret-bytes");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();

        let skipped = fingerprint_without_content_for_path(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        assert!(skipped.dataless);
        assert!(skipped.partial_hash.is_none());
        assert_eq!(skipped.size, 12);
        assert!(skipped.file_id.is_some());
    }

    #[test]
    fn empty_file_has_partial_hash_from_size_only() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("empty.bin");
        write_bytes(&path, b"");
        let (fp, bytes_read) = compute_fingerprint_with_chunk(&path, 16).unwrap();
        assert_eq!(fp.size, 0);
        assert_eq!(bytes_read, 0);
        assert!(fp.partial_hash.is_some());
    }
}
