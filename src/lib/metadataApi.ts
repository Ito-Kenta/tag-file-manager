import { invoke } from "@tauri-apps/api/core";
import { isTauriRuntime } from "./paths";
import { isCommandError } from "./types";

export const METADATA_CHANGED_EVENT = "metadata-changed";
export const NOTES_AUTOSAVE_MS = 600;

export type FileMetadata = {
  path: string;
  tags: string[];
  notes: string | null;
  rating: number | null;
  sourceUrl: string | null;
  binding: string;
  candidates: Array<{ id: number }>;
};

export type MetadataDraft = {
  tags: string[];
  notes: string;
  rating: number | null;
  sourceUrl: string;
};

type RawFileMetadata = {
  path: string;
  tags?: string[];
  notes?: string | null;
  rating?: number | null;
  sourceUrl?: string | null;
  binding?: string;
  candidates?: Array<{ id: number }>;
};

const demoMetadata = new Map<string, FileMetadata>();
const demoTags = new Set<string>(["サンプル", "仕事", "旅行"]);

function emptyMetadata(path: string): FileMetadata {
  return {
    path,
    tags: [],
    notes: null,
    rating: null,
    sourceUrl: null,
    binding: "unbound",
    candidates: [],
  };
}

function seedDemoMetadata() {
  if (demoMetadata.size > 0) {
    return;
  }
  const seeded: FileMetadata = {
    path: "/Demo/square.png",
    tags: ["サンプル", "旅行"],
    notes: "デモ用のメモです。",
    rating: 4,
    sourceUrl: "https://example.com/square",
    binding: "bound",
    candidates: [],
  };
  demoMetadata.set(seeded.path, seeded);
}

export function isHttpUrl(value: string): boolean {
  const trimmed = value.trim();
  if (!trimmed) {
    return false;
  }
  try {
    const parsed = new URL(trimmed);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}

export function normalizeSourceUrl(value: string): string | null {
  const trimmed = value.trim();
  if (!trimmed) {
    return null;
  }
  if (!isHttpUrl(trimmed)) {
    throw new Error("参照元URLは http または https のみ保存できます");
  }
  return trimmed;
}

export function metadataErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message.includes("参照元URL")) {
    return error.message;
  }
  if (isCommandError(error)) {
    if (error.code === "forbidden" || error.code === "outside_root") {
      return "選択したフォルダの外のファイルにはメタ情報を保存できません。";
    }
    if (error.code === "not_found") {
      return "ファイルが見つからないため、メタ情報を扱えません。";
    }
    if (error.code === "no_root") {
      return "フォルダが選択されていないため、メタ情報を扱えません。";
    }
    if (error.code === "invalid_url") {
      return "参照元URLは http または https のみ開けます。";
    }
    if (error.message.includes("メタ情報DBを開けません")) {
      return "メタ情報のデータベースを開けませんでした。";
    }
    if (error.message.includes("参照元URL")) {
      return "参照元URLは http または https のみ保存できます。";
    }
    return error.message || "メタ情報の処理に失敗しました。";
  }
  if (error instanceof Error && error.message) {
    return error.message;
  }
  return "メタ情報の処理に失敗しました。";
}

export function draftFromMetadata(metadata: FileMetadata): MetadataDraft {
  return {
    tags: [...metadata.tags],
    notes: metadata.notes ?? "",
    rating: metadata.rating === 0 ? null : metadata.rating,
    sourceUrl: metadata.sourceUrl ?? "",
  };
}

export function sameTags(left: string[], right: string[]): boolean {
  return left.length === right.length && left.every((tag, index) => tag === right[index]);
}

export function mergeReloadedDraft(
  current: MetadataDraft,
  saved: MetadataDraft,
  incoming: MetadataDraft,
): MetadataDraft {
  return {
    tags: sameTags(current.tags, saved.tags) ? incoming.tags : current.tags,
    notes: current.notes !== saved.notes ? current.notes : incoming.notes,
    rating: current.rating !== saved.rating ? current.rating : incoming.rating,
    sourceUrl: current.sourceUrl !== saved.sourceUrl ? current.sourceUrl : incoming.sourceUrl,
  };
}

export function payloadIncludesPath(payload: unknown, path: string): boolean {
  return Array.isArray(payload) && payload.some((item) => item === path);
}

export function addTag(tags: string[], raw: string): string[] {
  const next = raw.trim();
  if (!next || tags.includes(next)) {
    return tags;
  }
  return [...tags, next];
}

export function removeTag(tags: string[], tag: string): string[] {
  return tags.filter((item) => item !== tag);
}

export function toggleRating(current: number | null, next: number): number | null {
  if (next < 1 || next > 5) {
    return current;
  }
  return current === next ? null : next;
}

export function filterTagSuggestions(
  allTags: string[],
  selected: string[],
  query: string,
): string[] {
  const needle = query.trim().toLocaleLowerCase();
  return allTags.filter((tag) => {
    if (selected.includes(tag)) {
      return false;
    }
    if (!needle) {
      return true;
    }
    return tag.toLocaleLowerCase().includes(needle);
  });
}

function asMetadata(raw: RawFileMetadata, path: string): FileMetadata {
  return {
    path: raw.path || path,
    tags: raw.tags ?? [],
    notes: raw.notes ?? null,
    rating: raw.rating ?? null,
    sourceUrl: raw.sourceUrl ?? null,
    binding: raw.binding ?? "unbound",
    candidates: raw.candidates ?? [],
  };
}

export async function getFileMetadata(path: string): Promise<FileMetadata> {
  if (!isTauriRuntime()) {
    seedDemoMetadata();
    return demoMetadata.get(path) ?? emptyMetadata(path);
  }
  const raw = await invoke<RawFileMetadata>("get_file_metadata", { path });
  return asMetadata(raw, path);
}

export async function setFileMetadata(
  path: string,
  draft: MetadataDraft,
): Promise<FileMetadata> {
  const sourceUrl = normalizeSourceUrl(draft.sourceUrl);
  const notes = draft.notes.trim() ? draft.notes : null;
  if (!isTauriRuntime()) {
    seedDemoMetadata();
    const saved: FileMetadata = {
      path,
      tags: [...draft.tags],
      notes,
      rating: draft.rating,
      sourceUrl,
      binding: "bound",
      candidates: [],
    };
    demoMetadata.set(path, saved);
    for (const tag of saved.tags) {
      demoTags.add(tag);
    }
    return saved;
  }
  const raw = await invoke<RawFileMetadata>("set_file_metadata", {
    path,
    tags: draft.tags,
    notes,
    rating: draft.rating,
    sourceUrl,
  });
  return asMetadata(raw, path);
}

export async function listAllTags(): Promise<string[]> {
  if (!isTauriRuntime()) {
    seedDemoMetadata();
    return [...demoTags].sort((left, right) => left.localeCompare(right, "ja"));
  }
  return invoke<string[]>("list_all_tags");
}

export async function openSourceUrl(url: string): Promise<void> {
  const allowed = normalizeSourceUrl(url);
  if (!allowed) {
    throw new Error("参照元URLは http または https のみ開けます");
  }
  if (!isTauriRuntime()) {
    window.open(allowed, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke("open_source_url", { url: allowed });
}

export function resetDemoMetadataForTests() {
  demoMetadata.clear();
  demoTags.clear();
  demoTags.add("サンプル");
  demoTags.add("仕事");
  demoTags.add("旅行");
}
