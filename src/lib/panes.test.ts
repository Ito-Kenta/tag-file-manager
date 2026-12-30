import { describe, expect, it } from "vitest";
import {
  DEFAULT_PANE_WIDTHS,
  PANE_STORAGE_KEY,
  clampPaneWidths,
  displayPaneWidths,
  loadPaneWidths,
  loadPreferredPaneWidths,
  savePaneWidths,
  type StorageLike,
} from "./panes";

function memoryStorage(initial: Record<string, string> = {}): StorageLike {
  const data = { ...initial };
  return {
    getItem(key) {
      return data[key] ?? null;
    },
    setItem(key, value) {
      data[key] = value;
    },
  };
}

describe("pane width persistence", () => {
  it("returns defaults when nothing is stored", () => {
    expect(loadPaneWidths(memoryStorage(), 1280)).toEqual(DEFAULT_PANE_WIDTHS);
  });

  it("restores saved widths on the next launch", () => {
    const storage = memoryStorage();
    savePaneWidths(storage, { sidebar: 300, inspector: 320 });
    expect(storage.getItem(PANE_STORAGE_KEY)).toContain("300");
    expect(loadPaneWidths(storage, 1280)).toEqual({
      sidebar: 300,
      inspector: 320,
    });
  });

  it("clamps restored widths so the grid keeps a usable center pane", () => {
    const clamped = clampPaneWidths({ sidebar: 800, inspector: 800 }, 900);
    expect(clamped.sidebar).toBeGreaterThanOrEqual(180);
    expect(clamped.inspector).toBeGreaterThanOrEqual(200);
    expect(clamped.sidebar + clamped.inspector + 320).toBeLessThanOrEqual(900);
  });

  it("ignores corrupt stored values", () => {
    const storage = memoryStorage({ [PANE_STORAGE_KEY]: "{not json" });
    expect(loadPaneWidths(storage, 1280)).toEqual(DEFAULT_PANE_WIDTHS);
  });

  it("keeps preferred widths when the window shrinks", () => {
    const storage = memoryStorage();
    const preferred = { sidebar: 360, inspector: 320 };
    savePaneWidths(storage, preferred);
    const display = displayPaneWidths(preferred, 900);
    expect(display.sidebar + display.inspector).toBeLessThan(
      preferred.sidebar + preferred.inspector,
    );
    expect(loadPreferredPaneWidths(storage)).toEqual(preferred);
    expect(storage.getItem(PANE_STORAGE_KEY)).toBe(JSON.stringify(preferred));
  });
});
