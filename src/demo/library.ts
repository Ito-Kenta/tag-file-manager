import type { DirEntry, FolderNode } from "../lib/types";

function svgThumb(width: number, height: number, fill: string, label: string): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
    <rect width="100%" height="100%" fill="${fill}"/>
    <text x="50%" y="50%" fill="#fff" font-size="${Math.max(12, Math.min(width, height) / 6)}" text-anchor="middle" dominant-baseline="middle">${label}</text>
  </svg>`;
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
}

function entry(
  name: string,
  kind: DirEntry["kind"],
  size: number,
  modifiedMs: number,
): DirEntry {
  return {
    name,
    path: `/Demo/${name}`,
    kind,
    extension: name.includes(".") ? (name.split(".").pop() ?? null) : null,
    identity: { size, modifiedMs, inode: size },
    hidden: false,
    dataless: false,
    thumbnailEligible: kind === "image" || kind === "video",
    previewable: kind === "image" || name.endsWith(".mp4"),
  };
}

export const DEMO_ROOT = "/Demo";

export const DEMO_FOLDERS: FolderNode[] = [
  { name: "旅行", path: "/Demo/旅行" },
  { name: "仕事", path: "/Demo/仕事" },
  { name: "家族", path: "/Demo/家族" },
  { name: "イベント", path: "/Demo/イベント" },
  { name: "素材", path: "/Demo/素材" },
  { name: "アーカイブ", path: "/Demo/アーカイブ" },
  { name: "下書き", path: "/Demo/下書き" },
  { name: "参考", path: "/Demo/参考" },
  { name: "2024", path: "/Demo/2024" },
  { name: "2025", path: "/Demo/2025" },
  { name: "2026", path: "/Demo/2026" },
  { name: "未整理", path: "/Demo/未整理" },
  { name: "会議", path: "/Demo/会議" },
  { name: "領収書", path: "/Demo/領収書" },
  { name: "名刺", path: "/Demo/名刺" },
  { name: "地図", path: "/Demo/地図" },
  { name: "レシピ", path: "/Demo/レシピ" },
  { name: "スケッチ", path: "/Demo/スケッチ" },
  { name: "録音", path: "/Demo/録音" },
  { name: "バックアップ", path: "/Demo/バックアップ" },
  { name: "請求書", path: "/Demo/請求書" },
  { name: "契約", path: "/Demo/契約" },
  { name: "見積", path: "/Demo/見積" },
  { name: "議事録", path: "/Demo/議事録" },
  { name: "提案", path: "/Demo/提案" },
  { name: "素材写真", path: "/Demo/素材写真" },
  { name: "ロゴ", path: "/Demo/ロゴ" },
  { name: "アイコン", path: "/Demo/アイコン" },
];

const DEMO_BASE_ENTRIES: DirEntry[] = [
  entry("旅行", "folder", 0, 1_704_067_200_000),
  entry("仕事", "folder", 0, 1_705_276_800_000),
  entry("square.png", "image", 48_000, 1_710_000_000_000),
  entry("portrait.jpg", "image", 220_000, 1_711_000_000_000),
  entry("landscape.jpg", "image", 180_000, 1_712_000_000_000),
  entry("tall-1x5.png", "image", 90_000, 1_713_000_000_000),
  entry("wide-5x1.png", "image", 88_000, 1_714_000_000_000),
  entry("portrait.mp4", "video", 4_200_000, 1_715_000_000_000),
  entry("landscape.mov", "video", 8_100_000, 1_716_000_000_000),
  entry("notes.txt", "other", 1_200, 1_709_000_000_000),
  entry("とても長いファイル名の縦長写真サンプル.jpg", "image", 64_000, 1_717_000_000_000),
];

const DEMO_SCROLL_ENTRIES: DirEntry[] = Array.from({ length: 36 }, (_, index) =>
  entry(
    `scroll-${String(index + 1).padStart(2, "0")}.jpg`,
    "image",
    50_000 + index * 800,
    1_718_000_000_000 + index * 86_400_000,
  ),
);

export const DEMO_ENTRIES: DirEntry[] = [...DEMO_BASE_ENTRIES, ...DEMO_SCROLL_ENTRIES];

const DEMO_SCROLL_THUMBS: Record<string, string> = Object.fromEntries(
  DEMO_SCROLL_ENTRIES.map((item, index) => [
    item.path,
    svgThumb(240, 240, index % 2 === 0 ? "#3d6df2" : "#2f8f6b", String(index + 1)),
  ]),
);

export const DEMO_THUMBS: Record<string, string> = {
  "/Demo/square.png": svgThumb(256, 256, "#3d6df2", "1:1"),
  "/Demo/portrait.jpg": svgThumb(200, 360, "#c45c26", "2:3"),
  "/Demo/landscape.jpg": svgThumb(360, 200, "#2f8f6b", "3:2"),
  "/Demo/tall-1x5.png": svgThumb(80, 400, "#7a4cc7", "1:5"),
  "/Demo/wide-5x1.png": svgThumb(400, 80, "#b23b5a", "5:1"),
  "/Demo/portrait.mp4": svgThumb(180, 320, "#1f6f8b", "動画 縦"),
  "/Demo/landscape.mov": svgThumb(320, 180, "#3f4f8b", "動画 横"),
  "/Demo/とても長いファイル名の縦長写真サンプル.jpg": svgThumb(200, 360, "#8a4b2f", "長名"),
  ...DEMO_SCROLL_THUMBS,
};

export const DEMO_RESOLUTIONS: Record<string, { width: number; height: number }> = {
  "/Demo/square.png": { width: 1024, height: 1024 },
  "/Demo/portrait.jpg": { width: 1080, height: 1620 },
  "/Demo/landscape.jpg": { width: 1920, height: 1280 },
  "/Demo/tall-1x5.png": { width: 200, height: 1000 },
  "/Demo/wide-5x1.png": { width: 1000, height: 200 },
  "/Demo/portrait.mp4": { width: 1080, height: 1920 },
  "/Demo/landscape.mov": { width: 1920, height: 1080 },
  "/Demo/とても長いファイル名の縦長写真サンプル.jpg": { width: 1080, height: 1920 },
};

export function demoPreviewSrc(path: string): string {
  return DEMO_THUMBS[path] ?? "";
}
