import { describe, expect, it } from "vitest";
import { diffVisibleThumbnails, isCurrentLoad, sidebarInstanceKey } from "./browser";
import type { DirEntry } from "./types";

function media(path: string): DirEntry {
  return {
    name: path.split("/").pop() ?? path,
    path,
    kind: "image",
    extension: "jpg",
    identity: { size: 1, modifiedMs: 1, inode: 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: true,
    previewable: true,
  };
}

describe("folder load sequencing", () => {
  it("ignores stale listings after a newer folder request", () => {
    expect(isCurrentLoad(1, 2)).toBe(false);
    expect(isCurrentLoad(2, 2)).toBe(true);
  });
});

describe("sidebar remount key", () => {
  it("changes when the selected root changes", () => {
    expect(sidebarInstanceKey("/a")).not.toBe(sidebarInstanceKey("/b"));
    expect(sidebarInstanceKey("/a")).toBe("/a");
  });
});

describe("visible thumbnail window", () => {
  it("cancels offscreen requests and only asks for newly visible items", () => {
    const visible = [media("/a/1.jpg"), media("/a/2.jpg")];
    const diff = diffVisibleThumbnails(["/a/1.jpg", "/a/99.jpg"], visible);
    expect(diff.cancel).toEqual(["/a/99.jpg"]);
    expect(diff.request.map((entry) => entry.path)).toEqual(["/a/2.jpg"]);
    expect(diff.keep.has("/a/1.jpg")).toBe(true);
  });

  it("does not keep a 10k backlog when the viewport moves", () => {
    const previouslyRequested = Array.from({ length: 200 }, (_, i) => `/f/${i}.jpg`);
    const visible = Array.from({ length: 12 }, (_, i) => media(`/f/${i + 195}.jpg`));
    const diff = diffVisibleThumbnails(previouslyRequested, visible);
    expect(diff.cancel.length).toBe(195);
    expect(diff.request.length).toBe(7);
    expect(diff.keep.size).toBe(12);
  });
});
