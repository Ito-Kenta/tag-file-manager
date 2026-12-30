use serde::{Deserialize, Serialize};

/// Coarse file classification used by the browser grid and preview.
/// Future metadata storage can key off this without depending on folder layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Folder,
    Image,
    Video,
    Other,
}

const IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "ico",
];

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "qt", "avi", "mkv", "webm", "mpg", "mpeg", "wmv", "flv", "3gp",
];

/// Containers the preview is allowed to try. Playback still depends on the codec
/// (H.264 / HEVC for MP4 and MOV) and is reported by the WebView if it fails.
const PREVIEW_VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mov"];

pub fn extension_of(name: &str) -> Option<String> {
    let file_name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (_, ext) = file_name.rsplit_once('.')?;
    if ext.is_empty() || file_name.starts_with('.') && !file_name[1..].contains('.') {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

pub fn classify_name(name: &str, is_dir: bool) -> FileKind {
    if is_dir {
        return FileKind::Folder;
    }
    match extension_of(name).as_deref() {
        Some(ext) if IMAGE_EXTENSIONS.contains(&ext) => FileKind::Image,
        Some(ext) if VIDEO_EXTENSIONS.contains(&ext) => FileKind::Video,
        _ => FileKind::Other,
    }
}

pub fn is_previewable_image(name: &str) -> bool {
    classify_name(name, false) == FileKind::Image
}

pub fn is_previewable_video(name: &str) -> bool {
    matches!(
        extension_of(name).as_deref(),
        Some(ext) if PREVIEW_VIDEO_EXTENSIONS.contains(&ext)
    )
}

pub fn can_generate_thumbnail(kind: FileKind) -> bool {
    matches!(kind, FileKind::Image | FileKind::Video)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_images() {
        for name in [
            "photo.JPG",
            "a.jpeg",
            "b.png",
            "c.gif",
            "d.webp",
            "e.HEIC",
            "f.heif",
        ] {
            assert_eq!(classify_name(name, false), FileKind::Image, "{name}");
            assert!(is_previewable_image(name), "{name}");
        }
    }

    #[test]
    fn classifies_common_videos() {
        for name in ["clip.MP4", "movie.mov", "a.m4v", "b.mkv", "c.webm"] {
            assert_eq!(classify_name(name, false), FileKind::Video, "{name}");
        }
        assert!(is_previewable_video("clip.mp4"));
        assert!(is_previewable_video("clip.MOV"));
        assert!(!is_previewable_video("clip.mkv"));
        assert!(!is_previewable_video("clip.webm"));
    }

    #[test]
    fn folders_and_unknown_files() {
        assert_eq!(classify_name("Album", true), FileKind::Folder);
        assert_eq!(classify_name("notes.txt", false), FileKind::Other);
        assert_eq!(classify_name("archive", false), FileKind::Other);
        assert_eq!(classify_name(".gitignore", false), FileKind::Other);
        assert!(!can_generate_thumbnail(FileKind::Folder));
        assert!(can_generate_thumbnail(FileKind::Image));
        assert!(can_generate_thumbnail(FileKind::Video));
    }

    #[test]
    fn extension_parsing() {
        assert_eq!(extension_of("Photo.JPEG").as_deref(), Some("jpeg"));
        assert_eq!(extension_of("/tmp/a/b.c.PNG").as_deref(), Some("png"));
        assert_eq!(extension_of("noext"), None);
        assert_eq!(extension_of(".hidden"), None);
    }
}
