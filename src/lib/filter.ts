import type { DirEntry } from "./types";

export type FolderFilter = {
  query: string;
  tags: string[];
};

export function emptyFilter(): FolderFilter {
  return { query: "", tags: [] };
}

export function isFilterActive(filter: FolderFilter): boolean {
  return filter.query.trim().length > 0 || filter.tags.length > 0;
}

export function normalizeQuery(query: string): string {
  return query.trim().toLocaleLowerCase();
}

export function filenameMatches(name: string, query: string): boolean {
  const needle = normalizeQuery(query);
  if (!needle) {
    return true;
  }
  return name.toLocaleLowerCase().includes(needle);
}

export function tagsMatchAll(fileTags: string[] | undefined, required: string[]): boolean {
  if (required.length === 0) {
    return true;
  }
  const owned = new Set(fileTags ?? []);
  return required.every((tag) => owned.has(tag));
}

export function entryMatchesFilter(
  entry: DirEntry,
  filter: FolderFilter,
  tagsByPath: Record<string, string[]>,
): boolean {
  if (!filenameMatches(entry.name, filter.query)) {
    return false;
  }
  if (filter.tags.length === 0) {
    return true;
  }
  if (entry.kind === "folder") {
    return false;
  }
  return tagsMatchAll(tagsByPath[entry.path], filter.tags);
}

export function filterEntries(
  entries: DirEntry[],
  filter: FolderFilter,
  tagsByPath: Record<string, string[]>,
): DirEntry[] {
  if (!isFilterActive(filter)) {
    return entries;
  }
  return entries.filter((entry) => entryMatchesFilter(entry, filter, tagsByPath));
}

export function addFilterTag(tags: string[], raw: string): string[] {
  const next = raw.trim();
  if (!next || tags.includes(next)) {
    return tags;
  }
  return [...tags, next];
}

export function removeFilterTag(tags: string[], tag: string): string[] {
  return tags.filter((item) => item !== tag);
}

export function tagsByPathFromRows(
  rows: Array<{ path: string; tags: string[] }>,
): Record<string, string[]> {
  const next: Record<string, string[]> = {};
  for (const row of rows) {
    next[row.path] = [...row.tags];
  }
  return next;
}

export function commonTags(
  paths: string[],
  tagsByPath: Record<string, string[]>,
): string[] {
  if (paths.length === 0) {
    return [];
  }
  const [first, ...rest] = paths;
  const counts = new Map<string, number>();
  for (const tag of tagsByPath[first ?? ""] ?? []) {
    counts.set(tag, 1);
  }
  for (const path of rest) {
    for (const tag of tagsByPath[path] ?? []) {
      counts.set(tag, (counts.get(tag) ?? 0) + 1);
    }
  }
  return [...counts.entries()]
    .filter(([, count]) => count === paths.length)
    .map(([tag]) => tag);
}

export function unionTags(
  paths: string[],
  tagsByPath: Record<string, string[]>,
): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const path of paths) {
    for (const tag of tagsByPath[path] ?? []) {
      if (!seen.has(tag)) {
        seen.add(tag);
        out.push(tag);
      }
    }
  }
  return out;
}
