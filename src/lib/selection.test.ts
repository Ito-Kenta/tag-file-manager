import { describe, expect, it } from "vitest";
import {
  applyItemClick,
  emptySelection,
  isMetaClick,
  keepSelectionAfterReload,
  rangePaths,
  selectAllVisible,
} from "./selection";

const ordered = ["/a", "/b", "/c", "/d", "/e"];

describe("multi-select", () => {
  it("replaces the selection on a plain click", () => {
    const next = applyItemClick(
      { paths: ["/a", "/b"], anchor: "/a" },
      "/c",
      { metaKey: false, shiftKey: false },
      ordered,
    );
    expect(next).toEqual({ paths: ["/c"], anchor: "/c" });
  });

  it("adds or removes an item with Cmd/Ctrl click", () => {
    const added = applyItemClick(
      { paths: ["/a"], anchor: "/a" },
      "/c",
      { metaKey: true, shiftKey: false },
      ordered,
    );
    expect(added.paths).toEqual(["/a", "/c"]);
    const removed = applyItemClick(added, "/a", { metaKey: true, shiftKey: false }, ordered);
    expect(removed.paths).toEqual(["/c"]);
    expect(isMetaClick({ metaKey: false, ctrlKey: true })).toBe(true);
  });

  it("selects a range with Shift click from the anchor", () => {
    const next = applyItemClick(
      { paths: ["/b"], anchor: "/b" },
      "/d",
      { metaKey: false, shiftKey: true },
      ordered,
    );
    expect(next.paths).toEqual(["/b", "/c", "/d"]);
    expect(rangePaths(ordered, "/d", "/b")).toEqual(["/b", "/c", "/d"]);
  });

  it("keeps items that are outside the visible range when toggling", () => {
    const next = applyItemClick(
      { paths: ["/hidden", "/a"], anchor: "/a" },
      "/c",
      { metaKey: true, shiftKey: false },
      ordered,
    );
    expect(next.paths).toEqual(["/a", "/c", "/hidden"]);
  });

  it("selects every visible path and restores after reload", () => {
    expect(selectAllVisible(ordered).paths).toEqual(ordered);
    expect(emptySelection().paths).toEqual([]);
    expect(
      keepSelectionAfterReload({ paths: ["/a", "/gone", "/c"], anchor: "/gone" }, ordered),
    ).toEqual({ paths: ["/a", "/c"], anchor: "/a" });
  });
});
