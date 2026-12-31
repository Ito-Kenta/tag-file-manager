export const FS_WATCH_EVENT = "fs-watch-changes";
export const METADATA_CHANGED_EVENT = "metadata-changed";

export const RELOAD_DEBOUNCE_MS = 300;
export const RELOAD_MAX_WAIT_MS = 1000;

export type FsChangeKind = "created" | "modified" | "moved" | "removed";

export type FsChange = {
  path: string;
  kind: FsChangeKind;
  fromPath: string | null;
  inode: number | null;
  isDir: boolean;
};

export type FsWatchBatch = {
  root: string;
  changes: FsChange[];
  lastEventId: number;
  overflow: boolean;
  rescanRequired: boolean;
  source: string;
  generation: number;
};

export function shouldIgnoreWatchGeneration(
  eventGeneration: number,
  currentGeneration: number,
): boolean {
  return eventGeneration < currentGeneration;
}

export function nextWatchGeneration(
  eventGeneration: number,
  currentGeneration: number,
): number {
  return eventGeneration > currentGeneration ? eventGeneration : currentGeneration;
}

export function normalizeFolderPath(path: string): string {
  if (path === "/") {
    return path;
  }
  return path.replace(/\/+$/, "");
}

export function parentFolderPath(path: string): string {
  const normalized = normalizeFolderPath(path);
  if (normalized === "/" || normalized === "") {
    return "/";
  }
  const index = normalized.lastIndexOf("/");
  if (index <= 0) {
    return "/";
  }
  return normalized.slice(0, index);
}

export function pathAffectsFolder(folder: string, path: string): boolean {
  const current = normalizeFolderPath(folder);
  const candidate = normalizeFolderPath(path);
  return candidate === current || parentFolderPath(candidate) === current;
}

export function folderNeedsReload(currentPath: string, batch: FsWatchBatch): boolean {
  if (batch.overflow || batch.rescanRequired || batch.source === "scan") {
    return true;
  }
  return batch.changes.some((change) => {
    if (pathAffectsFolder(currentPath, change.path)) {
      return true;
    }
    return change.fromPath ? pathAffectsFolder(currentPath, change.fromPath) : false;
  });
}

export function pendingSelectionForBatch(
  pendingSelection: string | null,
  selectedPath: string | null,
  batch: FsWatchBatch,
): string | null {
  return renamedSelection(pendingSelection ?? selectedPath, batch);
}

export function renamedSelection(
  selectedPath: string | null,
  batch: FsWatchBatch,
): string | null {
  if (!selectedPath) {
    return null;
  }
  for (const change of batch.changes) {
    if (change.kind === "moved" && change.fromPath === selectedPath) {
      return change.path;
    }
  }
  return selectedPath;
}

export function keepSelectionAfterReload(
  selectedPath: string | null,
  entryPaths: Iterable<string>,
): string | null {
  if (!selectedPath) {
    return null;
  }
  const paths = entryPaths instanceof Set ? entryPaths : new Set(entryPaths);
  return paths.has(selectedPath) ? selectedPath : null;
}

export function keepThumbnailsForEntries(
  thumbnails: Record<string, string>,
  entryPaths: Iterable<string>,
): Record<string, string> {
  const paths = entryPaths instanceof Set ? entryPaths : new Set(entryPaths);
  const next: Record<string, string> = {};
  for (const [path, cachePath] of Object.entries(thumbnails)) {
    if (paths.has(path)) {
      next[path] = cachePath;
    }
  }
  return next;
}

export type ReloadThrottleState = {
  firstPendingAt: number | null;
  lastEventAt: number | null;
};

export function emptyReloadThrottle(): ReloadThrottleState {
  return { firstPendingAt: null, lastEventAt: null };
}

export function noteReloadEvent(
  state: ReloadThrottleState,
  now: number,
): { state: ReloadThrottleState; delayMs: number } {
  const firstPendingAt = state.firstPendingAt ?? now;
  const debounceAt = now + RELOAD_DEBOUNCE_MS;
  const maxAt = firstPendingAt + RELOAD_MAX_WAIT_MS;
  const fireAt = Math.min(debounceAt, maxAt);
  return {
    state: { firstPendingAt, lastEventAt: now },
    delayMs: Math.max(0, fireAt - now),
  };
}

export function markReloadFired(): ReloadThrottleState {
  return emptyReloadThrottle();
}

export function overflowReloadCount(batches: FsWatchBatch[]): number {
  return batches.some(
    (batch) => batch.overflow || batch.rescanRequired || batch.source === "scan",
  )
    ? 1
    : 0;
}
