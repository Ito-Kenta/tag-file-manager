use crate::access::path_is_within;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Upper bound for a single media response body. Large videos are never fully buffered.
pub const MAX_RANGE_BYTES: u64 = 1024 * 1024;
/// Unranged GET of files larger than this is served as a partial first window.
pub const MAX_UNRANGED_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaReadPlan {
    pub start: u64,
    pub end: u64,
    pub partial: bool,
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
}

pub fn plan_media_read(total: u64, range_header: Option<&str>) -> Result<MediaReadPlan, ()> {
    if total == 0 {
        return Ok(MediaReadPlan {
            start: 0,
            end: 0,
            partial: false,
            total: 0,
        });
    }

    if let Some(header) = range_header {
        let (start, end) = parse_range(header, total)?;
        let capped_end = start + (end - start).min(MAX_RANGE_BYTES - 1);
        return Ok(MediaReadPlan {
            start,
            end: capped_end,
            partial: true,
            total,
        });
    }

    if total > MAX_UNRANGED_BYTES {
        let end = (MAX_RANGE_BYTES - 1).min(total - 1);
        return Ok(MediaReadPlan {
            start: 0,
            end,
            partial: true,
            total,
        });
    }

    Ok(MediaReadPlan {
        start: 0,
        end: total - 1,
        partial: false,
        total,
    })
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
    if plan.total == 0 {
        return Ok(Vec::new());
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(plan.start))?;
    let mut buf = vec![0; plan.len() as usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn unranged_get_of_huge_video_reads_only_a_window() {
        let ten_gb = 10 * 1024 * 1024 * 1024;
        let plan = plan_media_read(ten_gb, None).unwrap();
        assert!(plan.partial);
        assert_eq!(plan.start, 0);
        assert_eq!(plan.len(), MAX_RANGE_BYTES);
        assert!(plan.len() < ten_gb);
    }

    #[test]
    fn range_request_is_capped_and_does_not_cover_whole_file() {
        let ten_gb = 10 * 1024 * 1024 * 1024;
        let plan = plan_media_read(ten_gb, Some("bytes=0-")).unwrap();
        assert!(plan.partial);
        assert_eq!(plan.len(), MAX_RANGE_BYTES);
    }

    #[test]
    fn small_unranged_file_can_be_read_fully() {
        let plan = plan_media_read(128, None).unwrap();
        assert!(!plan.partial);
        assert_eq!(plan.len(), 128);
    }

    #[test]
    fn reads_only_planned_slice_from_disk() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(&vec![7u8; 4096]).unwrap();
        let plan = MediaReadPlan {
            start: 10,
            end: 19,
            partial: true,
            total: 4096,
        };
        let bytes = read_planned_bytes(file.path(), &plan).unwrap();
        assert_eq!(bytes.len(), 10);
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
}
