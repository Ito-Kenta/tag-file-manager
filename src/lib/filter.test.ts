import { describe, expect, it } from "vitest";
import {
  addFilterTag,
  commonTags,
  emptyFilter,
  entryMatchesFilter,
  filenameMatches,
  filterEntries,
  isFilterActive,
  tagsByPathFromRows,
  tagsMatchAll,
  unionTags,
} from "./filter";
import type { DirEntry } from "./types";

function entry(name: string, kind: DirEntry["kind"] = "image"): DirEntry {
  return {
    name,
    path: `/Demo/${name}`,
    kind,
    extension: name.includes(".") ? (name.split(".").pop() ?? null) : null,
    identity: { size: 1, modifiedMs: 1, inode: 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: kind === "image",
    previewable: kind === "image",
  };
}

describe("folder filter", () => {
  it("matches filenames by partial case-insensitive text", () => {
    expect(filenameMatches("Portrait.JPG", "trait")).toBe(true);
    expect(filenameMatches("notes.txt", "写真")).toBe(false);
    expect(filenameMatches("square.png", "  ")).toBe(true);
  });

  it("requires every selected tag (AND)", () => {
    expect(tagsMatchAll(["旅行", "海"], ["旅行", "海"])).toBe(true);
    expect(tagsMatchAll(["旅行"], ["旅行", "海"])).toBe(false);
    expect(tagsMatchAll(undefined, [])).toBe(true);
  });

  it("filters the current folder by name and tags together", () => {
    const entries = [
      entry("旅行", "folder"),
      entry("beach.jpg"),
      entry("city.jpg"),
      entry("notes.txt", "other"),
    ];
    const tagsByPath = tagsByPathFromRows([
      { path: "/Demo/beach.jpg", tags: ["旅行", "海"] },
      { path: "/Demo/city.jpg", tags: ["旅行"] },
      { path: "/Demo/notes.txt", tags: ["仕事"] },
    ]);
    expect(
      filterEntries(entries, { query: "jpg", tags: ["旅行", "海"] }, tagsByPath).map(
        (item) => item.name,
      ),
    ).toEqual(["beach.jpg"]);
    expect(filterEntries(entries, emptyFilter(), tagsByPath)).toHaveLength(4);
    expect(isFilterActive({ query: "", tags: ["旅行"] })).toBe(true);
    expect(entryMatchesFilter(entry("旅行", "folder"), { query: "", tags: ["旅行"] }, tagsByPath)).toBe(
      false,
    );
  });

  it("adds unique filter tags and reports common or union tags", () => {
    expect(addFilterTag(["旅行"], " 海 ")).toEqual(["旅行", "海"]);
    expect(addFilterTag(["旅行"], "旅行")).toEqual(["旅行"]);
    const tagsByPath = {
      "/a": ["旅行", "海"],
      "/b": ["旅行", "仕事"],
    };
    expect(commonTags(["/a", "/b"], tagsByPath)).toEqual(["旅行"]);
    expect(unionTags(["/a", "/b"], tagsByPath)).toEqual(["旅行", "海", "仕事"]);
  });
});
