use crate::access::path_is_within;
use crate::file_kind::{classify_name, FileKind};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Upper bound for a single ranged media response body.
pub const MAX_RANGE_BYTES: u64 = 1024 * 1024;
/// Video responses are assembled from chunks so a 10GB file is never read in one allocation
/// beyond the bytes actually returned.
pub const STREAM_CHUNK_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaReadPlan {
    pub start: u64,
    pub end: u64,
    pub status: u16,
    pub total: u64,
}

impl MediaReadPlan {
    pub fn len(&self) -> u64 {
        if self.total == 0 {
            0
        } else {
            self.end - self.start + 1
        }
    }

    pub fn reads_entire_file(&self) -> bool {
        self.total == 0 || (self.start == 0 && self.end + 1 == self.total)
    }
}

pub fn media_kind_for_path(path: &Path) -> MediaKind {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match classify_name(&name, false) {
        FileKind::Image => MediaKind::Image,
        FileKind::Video => MediaKind::Video,
        _ => MediaKind::Other,
    }
}

pub fn plan_media_read(
    total: u64,
    range_header: Option<&str>,
    kind: MediaKind,
) -> Result<MediaReadPlan, ()> {
    if total == 0 {
        return Ok(MediaReadPlan {
            start: 0,
            end: 0,
            status: 200,
            total: 0,
        });
    }

    if let Some(header) = range_header {
        let (start, end) = parse_range(header, total)?;
        let capped_end = start + (end - start).min(MAX_RANGE_BYTES - 1);
        return Ok(MediaReadPlan {
            start,
            end: capped_end,
            status: 206,
            total,
        });
    }

    match kind {
        MediaKind::Image | MediaKind::Other => Ok(MediaReadPlan {
            start: 0,
            end: total - 1,
            status: 200,
            total,
        }),
        MediaKind::Video => {
            // Unranged video GET is answered as 200, but only a leading window is read
            // so a 10GB file is never fully buffered. The player can follow up with Range.
            let end = (MAX_RANGE_BYTES - 1).min(total - 1);
            Ok(MediaReadPlan {
                start: 0,
                end,
                status: 200,
                total,
            })
        }
    }
}

fn parse_range(header: &str, total: u64) -> Result<(u64, u64), ()> {
    let header = header.trim();
    let bytes = header.strip_prefix("bytes=").ok_or(())?;
    let first = bytes.split(',').next().ok_or(())?.trim();
    let (start_raw, end_raw) = first.split_once('-').ok_or(())?;

    if start_raw.is_empty() {
        let suffix: u64 = end_raw.parse().map_err(|_| ())?;
        if suffix == 0 {
            return Err(());
        }
        let start = total.saturating_sub(suffix);
        return Ok((start, total - 1));
    }

    let start: u64 = start_raw.parse().map_err(|_| ())?;
    if start >= total {
        return Err(());
    }
    let end = if end_raw.is_empty() {
        total - 1
    } else {
        end_raw.parse::<u64>().map_err(|_| ())?.min(total - 1)
    };
    if end < start {
        return Err(());
    }
    Ok((start, end))
}

pub fn read_planned_bytes(path: &Path, plan: &MediaReadPlan) -> std::io::Result<Vec<u8>> {
    read_range_in_chunks(path, plan.start, plan.len())
}

pub fn read_range_in_chunks(path: &Path, start: u64, len: u64) -> std::io::Result<Vec<u8>> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut out = Vec::with_capacity(len as usize);
    let mut remaining = len;
    let mut chunk = vec![0; STREAM_CHUNK_BYTES];
    while remaining > 0 {
        let want = remaining.min(STREAM_CHUNK_BYTES as u64) as usize;
        file.read_exact(&mut chunk[..want])?;
        out.extend_from_slice(&chunk[..want]);
        remaining -= want as u64;
    }
    Ok(out)
}

pub fn preview_path_allowed(root: Option<&Path>, cache_dir: &Path, path: &Path) -> bool {
    if path_is_within(cache_dir, path) {
        return true;
    }
    match root {
        Some(root) => path_is_within(root, path),
        None => false,
    }
}

pub fn should_reject_cloud_only(dataless: bool) -> bool {
    dataless
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn unranged_image_larger_than_two_mib_returns_entire_file() {
        let size = 2 * 1024 * 1024 + 128;
        let plan = plan_media_read(size, None, MediaKind::Image).unwrap();
        assert_eq!(plan.status, 200);
        assert!(plan.reads_entire_file());
        assert_eq!(plan.len(), size);
    }

    #[test]
    fn unranged_video_get_is_200_and_does_not_read_whole_file() {
        let ten_gb = 10 * 1024 * 1024 * 1024;
        let plan = plan_media_read(ten_gb, None, MediaKind::Video).unwrap();
        assert_eq!(plan.status, 200);
        assert!(!plan.reads_entire_file());
        assert_eq!(plan.len(), MAX_RANGE_BYTES);
        assert!(plan.len() < ten_gb);
    }

    #[test]
    fn range_request_is_capped_and_does_not_cover_whole_file() {
        let ten_gb = 10 * 1024 * 1024 * 1024;
        let plan = plan_media_read(ten_gb, Some("bytes=0-"), MediaKind::Video).unwrap();
        assert_eq!(plan.status, 206);
        assert_eq!(plan.len(), MAX_RANGE_BYTES);
    }

    #[test]
    fn reads_image_larger_than_two_mib_fully_from_disk() {
        let mut file = NamedTempFile::new().unwrap();
        let size = 2 * 1024 * 1024 + 64;
        file.write_all(&vec![9u8; size]).unwrap();
        let plan = plan_media_read(size as u64, None, MediaKind::Image).unwrap();
        let bytes = read_planned_bytes(file.path(), &plan).unwrap();
        assert_eq!(bytes.len(), size);
    }

    #[test]
    fn chunked_read_never_needs_the_whole_video_buffer_up_front() {
        let mut file = NamedTempFile::new().unwrap();
        let size = 2 * 1024 * 1024 + 32;
        file.write_all(&vec![3u8; size]).unwrap();
        let plan = plan_media_read(size as u64, None, MediaKind::Video).unwrap();
        assert_eq!(plan.status, 200);
        assert!(!plan.reads_entire_file());
        let bytes = read_planned_bytes(file.path(), &plan).unwrap();
        assert_eq!(bytes.len() as u64, plan.len());
        assert!(bytes.len() < size);
    }

    #[test]
    fn preview_access_follows_current_root_only() {
        let root = Path::new("/library/current");
        let cache = Path::new("/cache/thumbs");
        assert!(preview_path_allowed(
            Some(root),
            cache,
            Path::new("/library/current/a.mp4")
        ));
        assert!(!preview_path_allowed(
            Some(root),
            cache,
            Path::new("/library/previous/a.mp4")
        ));
        assert!(preview_path_allowed(
            Some(root),
            cache,
            Path::new("/cache/thumbs/x.png")
        ));
    }

    #[test]
    fn cloud_only_files_are_rejected_before_content_read() {
        assert!(should_reject_cloud_only(true));
        assert!(!should_reject_cloud_only(false));
    }
}
