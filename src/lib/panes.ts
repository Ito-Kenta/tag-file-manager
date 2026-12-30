export const PANE_STORAGE_KEY = "tfm.paneWidths";

export type PaneWidths = {
  sidebar: number;
  inspector: number;
};

export const DEFAULT_PANE_WIDTHS: PaneWidths = {
  sidebar: 240,
  inspector: 268,
};

export const SIDEBAR_MIN = 180;
export const SIDEBAR_MAX = 420;
export const INSPECTOR_MIN = 200;
export const INSPECTOR_MAX = 420;
export const MAIN_MIN = 320;

export type StorageLike = {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
};

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

export function clampPreferredPaneWidths(widths: PaneWidths): PaneWidths {
  return {
    sidebar: clamp(widths.sidebar, SIDEBAR_MIN, SIDEBAR_MAX),
    inspector: clamp(widths.inspector, INSPECTOR_MIN, INSPECTOR_MAX),
  };
}

export function clampPaneWidths(
  widths: PaneWidths,
  windowWidth: number,
): PaneWidths {
  const available = Math.max(MAIN_MIN + SIDEBAR_MIN + INSPECTOR_MIN, windowWidth);
  let sidebar = clamp(widths.sidebar, SIDEBAR_MIN, SIDEBAR_MAX);
  let inspector = clamp(widths.inspector, INSPECTOR_MIN, INSPECTOR_MAX);
  const overflow = sidebar + inspector + MAIN_MIN - available;
  if (overflow > 0) {
    const inspectorRoom = inspector - INSPECTOR_MIN;
    const shrinkInspector = Math.min(inspectorRoom, overflow);
    inspector -= shrinkInspector;
    const remaining = overflow - shrinkInspector;
    sidebar = Math.max(SIDEBAR_MIN, sidebar - remaining);
  }
  return { sidebar, inspector };
}

export function parsePaneWidths(raw: string | null): PaneWidths | null {
  if (!raw) {
    return null;
  }
  try {
    const value = JSON.parse(raw) as Partial<PaneWidths>;
    if (
      typeof value.sidebar !== "number" ||
      typeof value.inspector !== "number" ||
      !Number.isFinite(value.sidebar) ||
      !Number.isFinite(value.inspector)
    ) {
      return null;
    }
    return { sidebar: value.sidebar, inspector: value.inspector };
  } catch {
    return null;
  }
}

export function loadPreferredPaneWidths(
  storage: StorageLike | null | undefined,
): PaneWidths {
  const parsed = parsePaneWidths(storage?.getItem(PANE_STORAGE_KEY) ?? null);
  return clampPreferredPaneWidths(parsed ?? DEFAULT_PANE_WIDTHS);
}

export function loadPaneWidths(
  storage: StorageLike | null | undefined,
  windowWidth: number,
): PaneWidths {
  return clampPaneWidths(loadPreferredPaneWidths(storage), windowWidth);
}

export function displayPaneWidths(
  preferred: PaneWidths,
  windowWidth: number,
): PaneWidths {
  return clampPaneWidths(preferred, windowWidth);
}

export function savePaneWidths(
  storage: StorageLike | null | undefined,
  widths: PaneWidths,
): void {
  storage?.setItem(PANE_STORAGE_KEY, JSON.stringify(widths));
}

export function browserStorage(): StorageLike | null {
  try {
    if (typeof localStorage === "undefined") {
      return null;
    }
    return localStorage;
  } catch {
    return null;
  }
}
