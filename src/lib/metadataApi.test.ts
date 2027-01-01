import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  addTag,
  filterTagSuggestions,
  isHttpUrl,
  metadataErrorMessage,
  normalizeSourceUrl,
  payloadIncludesPath,
  removeTag,
  mergeConcurrentTags,
  mergeReloadedDraft,
  toggleRating,
} from "./metadataApi";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

describe("source URL validation", () => {
  it("accepts only http and https URLs", () => {
    expect(isHttpUrl("https://example.com/photo")).toBe(true);
    expect(isHttpUrl("http://example.com")).toBe(true);
    expect(isHttpUrl("javascript:alert(1)")).toBe(false);
    expect(isHttpUrl("ftp://example.com")).toBe(false);
    expect(isHttpUrl("not a url")).toBe(false);
    expect(normalizeSourceUrl("")).toBeNull();
    expect(normalizeSourceUrl(" https://example.com ")).toBe("https://example.com");
    expect(() => normalizeSourceUrl("file:///tmp/a")).toThrow(/http/);
  });
});

describe("tag helpers", () => {
  it("adds and removes tags without duplicates", () => {
    expect(addTag(["旅行"], " 海 ")).toEqual(["旅行", "海"]);
    expect(addTag(["旅行"], "旅行")).toEqual(["旅行"]);
    expect(addTag(["旅行"], "  ")).toEqual(["旅行"]);
    expect(removeTag(["旅行", "海"], "旅行")).toEqual(["海"]);
  });

  it("filters existing tags while typing", () => {
    expect(filterTagSuggestions(["旅行", "仕事", "海"], ["旅行"], "xyz")).toEqual([]);
    expect(filterTagSuggestions(["旅行", "仕事", "海"], ["旅行"], "仕")).toEqual(["仕事"]);
    expect(filterTagSuggestions(["旅行", "仕事"], ["旅行"], "")).toEqual(["仕事"]);
  });
});

describe("rating helpers", () => {
  it("sets and clears a star rating", () => {
    expect(toggleRating(null, 4)).toBe(4);
    expect(toggleRating(4, 2)).toBe(2);
    expect(toggleRating(4, 4)).toBeNull();
  });
});

describe("reload merge", () => {
  it("keeps unsaved notes and URL edits when metadata is reloaded", () => {
    const saved = {
      tags: ["旅行"],
      notes: "保存済み",
      rating: 3,
      sourceUrl: "https://example.com/a",
    };
    const current = {
      ...saved,
      notes: "編集中",
      sourceUrl: "ftp://invalid",
    };
    const incoming = {
      tags: ["更新"],
      notes: "監視後",
      rating: 5,
      sourceUrl: "https://example.com/b",
    };
    expect(mergeReloadedDraft(current, saved, incoming)).toEqual({
      tags: ["更新"],
      notes: "編集中",
      rating: 5,
      sourceUrl: "ftp://invalid",
    });
  });
});

describe("concurrent tag merge", () => {
  it("keeps bulk-added tags when a single-item save did not edit tags", () => {
    expect(mergeConcurrentTags(["旅行"], ["旅行"], ["旅行", "仕事"])).toEqual([
      "旅行",
      "仕事",
    ]);
  });

  it("applies the local tag delta on top of the latest stored tags", () => {
    expect(mergeConcurrentTags(["旅行", "海"], ["旅行"], ["旅行", "仕事"])).toEqual([
      "旅行",
      "仕事",
      "海",
    ]);
    expect(mergeConcurrentTags([], ["旅行"], ["旅行", "仕事"])).toEqual(["仕事"]);
  });
});

describe("metadata-changed payload", () => {
  it("detects the selected path in the event payload", () => {
    expect(payloadIncludesPath(["/a.jpg", "/b.jpg"], "/b.jpg")).toBe(true);
    expect(payloadIncludesPath(["/a.jpg"], "/b.jpg")).toBe(false);
    expect(payloadIncludesPath(" /b.jpg", "/b.jpg")).toBe(false);
  });
});

describe("metadata errors", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("maps database and outside-root failures to readable messages", () => {
    expect(
      metadataErrorMessage({
        code: "io",
        message: "メタ情報DBを開けません: permission denied",
      }),
    ).toBe("メタ情報のデータベースを開けませんでした。");
    expect(
      metadataErrorMessage({
        code: "forbidden",
        message: "選択したフォルダの外は開けません",
      }),
    ).toBe("選択したフォルダの外のファイルにはメタ情報を保存できません。");
    expect(
      metadataErrorMessage({
        code: "io",
        message: "この参照元URLは保存できません",
      }),
    ).toBe("この参照元URLは保存できません");
  });
});
