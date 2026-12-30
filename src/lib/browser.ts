import type { DirEntry } from "./types";

export function isCurrentLoad(requestId: number, currentId: number): boolean {
  return requestId === currentId;
}

export function diffVisibleThumbnails(
  previouslyRequested: Iterable<string>,
  visible: DirEntry[],
): { keep: Set<string>; cancel: string[]; request: DirEntry[] } {
  const visibleEligible = visible.filter((entry) => entry.thumbnailEligible);
  const visiblePaths = new Set(visibleEligible.map((entry) => entry.path));
  const previous = new Set(previouslyRequested);
  const cancel: string[] = [];
  for (const path of previous) {
    if (!visiblePaths.has(path)) {
      cancel.push(path);
    }
  }
  const request = visibleEligible.filter((entry) => !previous.has(entry.path));
  return { keep: visiblePaths, cancel, request };
}

export function sidebarInstanceKey(root: string): string {
  return root;
}
