import type { DirEntry, FileKind } from "./types";

const IMAGE_EXTENSIONS = new Set([
  "jpg",
  "jpeg",
  "jpe",
  "jfif",
  "png",
  "gif",
  "webp",
  "heic",
  "heif",
  "bmp",
  "tif",
  "tiff",
  "ico",
]);

const VIDEO_EXTENSIONS = new Set([
  "mp4",
  "m4v",
  "mov",
  "qt",
  "avi",
  "mkv",
  "webm",
  "mpg",
  "mpeg",
  "wmv",
  "flv",
  "3gp",
]);

const PREVIEW_VIDEO_EXTENSIONS = new Set(["mp4", "m4v", "mov"]);

export function extensionOf(name: string): string | null {
  const fileName = name.split(/[/\\]/).pop() ?? name;
  const dot = fileName.lastIndexOf(".");
  if (dot <= 0 || dot === fileName.length - 1) {
    return null;
  }
  return fileName.slice(dot + 1).toLowerCase();
}

export function classifyName(name: string, isDir: boolean): FileKind {
  if (isDir) {
    return "folder";
  }
  const ext = extensionOf(name);
  if (ext && IMAGE_EXTENSIONS.has(ext)) {
    return "image";
  }
  if (ext && VIDEO_EXTENSIONS.has(ext)) {
    return "video";
  }
  return "other";
}

export function isPreviewableVideo(name: string): boolean {
  const ext = extensionOf(name);
  return ext !== null && PREVIEW_VIDEO_EXTENSIONS.has(ext);
}

export function canOpenPreview(entry: DirEntry): boolean {
  if (entry.dataless) {
    return false;
  }
  if (entry.kind === "image") {
    return true;
  }
  return entry.kind === "video" && isPreviewableVideo(entry.name);
}

export function kindLabel(kind: FileKind, extension: string | null): string {
  if (kind === "folder") {
    return "フォルダ";
  }
  if (extension) {
    return extension.toUpperCase();
  }
  if (kind === "image") {
    return "画像";
  }
  if (kind === "video") {
    return "動画";
  }
  return "ファイル";
}

export function listingMessage(code: string | null, empty: boolean): string | null {
  if (code === "permission_denied") {
    return "このフォルダを読み取る権限がありません。アクセス権を確認してください。";
  }
  if (code === "not_found") {
    return "フォルダが見つかりません。移動または削除された可能性があります。";
  }
  if (code === "outside_root") {
    return "選択したフォルダの外は開けません。";
  }
  if (code === "not_a_directory") {
    return "フォルダではありません。";
  }
  if (code) {
    return "フォルダを読み込めませんでした。";
  }
  if (empty) {
    return "このフォルダは空です。";
  }
  return null;
}
