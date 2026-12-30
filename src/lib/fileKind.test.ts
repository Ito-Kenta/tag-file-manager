import { describe, expect, it } from "vitest";
import {
  canOpenPreview,
  classifyName,
  extensionOf,
  isPreviewableVideo,
  listingMessage,
} from "./fileKind";
import type { DirEntry } from "./types";

function entry(partial: Partial<DirEntry> & Pick<DirEntry, "name" | "kind">): DirEntry {
  return {
    path: `/tmp/${partial.name}`,
    extension: extensionOf(partial.name),
    identity: { size: 1, modifiedMs: 1, inode: 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: partial.kind === "image" || partial.kind === "video",
    previewable: true,
    ...partial,
  };
}

describe("file kind classification", () => {
  it("detects images including HEIC", () => {
    expect(classifyName("a.JPG", false)).toBe("image");
    expect(classifyName("b.png", false)).toBe("image");
    expect(classifyName("c.gif", false)).toBe("image");
    expect(classifyName("d.webp", false)).toBe("image");
    expect(classifyName("e.HEIC", false)).toBe("image");
  });

  it("detects videos and previewable containers", () => {
    expect(classifyName("clip.mp4", false)).toBe("video");
    expect(classifyName("clip.MOV", false)).toBe("video");
    expect(classifyName("clip.mkv", false)).toBe("video");
    expect(isPreviewableVideo("clip.mp4")).toBe(true);
    expect(isPreviewableVideo("clip.mov")).toBe(true);
    expect(isPreviewableVideo("clip.mkv")).toBe(false);
  });

  it("treats folders and unknown files separately", () => {
    expect(classifyName("Album", true)).toBe("folder");
    expect(classifyName("notes.txt", false)).toBe("other");
    expect(extensionOf(".gitignore")).toBeNull();
  });
});

describe("preview eligibility", () => {
  it("opens images and mp4/mov only", () => {
    expect(canOpenPreview(entry({ name: "a.jpg", kind: "image" }))).toBe(true);
    expect(canOpenPreview(entry({ name: "a.mp4", kind: "video" }))).toBe(true);
    expect(canOpenPreview(entry({ name: "a.mov", kind: "video" }))).toBe(true);
    expect(canOpenPreview(entry({ name: "a.mkv", kind: "video" }))).toBe(false);
    expect(
      canOpenPreview(entry({ name: "a.jpg", kind: "image", dataless: true })),
    ).toBe(false);
  });
});

describe("listing messages", () => {
  it("explains empty and permission errors", () => {
    expect(listingMessage(null, true)).toContain("空");
    expect(listingMessage("permission_denied", false)).toContain("権限");
    expect(listingMessage(null, false)).toBeNull();
  });
});
