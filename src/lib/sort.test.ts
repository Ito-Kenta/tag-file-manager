import { describe, expect, it } from "vitest";
import { nextSortState, sortEntries } from "./sort";
import type { DirEntry } from "./types";

function entry(
  name: string,
  kind: DirEntry["kind"],
  size: number,
  modifiedMs: number | null,
): DirEntry {
  return {
    name,
    path: `/lib/${name}`,
    kind,
    extension: name.includes(".") ? name.split(".").pop() ?? null : null,
    identity: { size, modifiedMs, inode: 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: kind === "image" || kind === "video",
    previewable: kind === "image",
  };
}

const sample = [
  entry("img10.jpg", "image", 300, 30),
  entry("zeta", "folder", 0, 10),
  entry("img2.jpg", "image", 100, 50),
  entry("Alpha", "folder", 0, 20),
  entry("clip.mp4", "video", 900, 40),
];

describe("entry sorting", () => {
  it("keeps folders first and sorts names naturally", () => {
    expect(sortEntries(sample, { key: "name", direction: "asc" }).map((e) => e.name)).toEqual([
      "Alpha",
      "zeta",
      "clip.mp4",
      "img2.jpg",
      "img10.jpg",
    ]);
  });

  it("sorts by modified time and size while keeping folders first", () => {
    expect(
      sortEntries(sample, { key: "modified", direction: "desc" }).map((e) => e.name),
    ).toEqual(["Alpha", "zeta", "img2.jpg", "clip.mp4", "img10.jpg"]);
    expect(
      sortEntries(sample, { key: "size", direction: "asc" }).map((e) => e.name),
    ).toEqual(["Alpha", "zeta", "img2.jpg", "img10.jpg", "clip.mp4"]);
  });

  it("toggles direction when the same key is chosen again", () => {
    expect(nextSortState({ key: "name", direction: "asc" }, "name")).toEqual({
      key: "name",
      direction: "desc",
    });
    expect(nextSortState({ key: "name", direction: "asc" }, "size")).toEqual({
      key: "size",
      direction: "desc",
    });
  });
});
