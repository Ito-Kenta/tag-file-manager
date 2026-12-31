/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Inspector } from "./Inspector";
import { NOTES_AUTOSAVE_MS } from "../lib/metadataApi";
import type { DirEntry } from "../lib/types";

const invoke = vi.fn();
const listeners: Array<(event: { payload: string[] }) => void> = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => invoke(...args),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (_name: string, handler: (event: { payload: string[] }) => void) => {
    listeners.push(handler);
    return () => {
      const index = listeners.indexOf(handler);
      if (index >= 0) {
        listeners.splice(index, 1);
      }
    };
  }),
}));

vi.mock("../lib/paths", async () => {
  const actual = await vi.importActual<typeof import("../lib/paths")>("../lib/paths");
  return {
    ...actual,
    isTauriRuntime: () => true,
  };
});

function fileEntry(path = "/Photos/a.jpg"): DirEntry {
  return {
    name: "a.jpg",
    path,
    kind: "image",
    extension: "jpg",
    identity: { size: 1200, modifiedMs: 1_710_000_000_000, inode: 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: true,
    previewable: true,
  };
}

function folderEntry(): DirEntry {
  return {
    name: "旅行",
    path: "/Photos/旅行",
    kind: "folder",
    extension: null,
    identity: { size: 0, modifiedMs: 1_710_000_000_000, inode: 2 },
    hidden: false,
    dataless: false,
    thumbnailEligible: false,
    previewable: false,
  };
}

function metadata(overrides: Record<string, unknown> = {}) {
  return {
    path: "/Photos/a.jpg",
    tags: ["旅行"],
    notes: "既存メモ",
    rating: 3,
    sourceUrl: "https://example.com/a",
    binding: "bound",
    candidates: [],
    ...overrides,
  };
}

describe("Inspector metadata editor", () => {
  beforeEach(() => {
    listeners.length = 0;
    invoke.mockReset();
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata();
      }
      if (command === "list_all_tags") {
        return ["仕事", "旅行", "海"];
      }
      if (command === "set_file_metadata") {
        return metadata({
          tags: args?.tags,
          notes: args?.notes ?? null,
          rating: args?.rating ?? null,
          sourceUrl: args?.sourceUrl ?? null,
        });
      }
      if (command === "get_tags_for_paths") {
        const paths = (args?.paths as string[]) ?? [];
        return paths.map((path) => ({ path, tags: path.endsWith("b.jpg") ? ["仕事"] : ["旅行"] }));
      }
      if (command === "bulk_add_tags" || command === "bulk_remove_tags") {
        return args?.paths ?? [];
      }
      if (command === "open_source_url") {
        return undefined;
      }
      throw new Error(`unexpected command ${command}`);
    });
  });

  afterEach(() => {
    cleanup();
  });

  it("shows metadata fields for a selected file", async () => {
    render(<Inspector entry={fileEntry()} resolution={{ width: 100, height: 80 }} />);
    expect(await screen.findByDisplayValue("既存メモ")).toBeTruthy();
    expect(screen.getByText("旅行")).toBeTruthy();
    expect(screen.getByLabelText("3つ星").getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByDisplayValue("https://example.com/a")).toBeTruthy();
  });

  it("hides edit fields when nothing or a folder is selected", () => {
    const { rerender } = render(<Inspector entry={null} resolution={null} />);
    expect(screen.queryByLabelText("タグ")).toBeNull();
    rerender(<Inspector entry={folderEntry()} resolution={null} />);
    expect(screen.queryByLabelText("タグ")).toBeNull();
    expect(screen.getByText("旅行")).toBeTruthy();
  });

  it("adds a tag with Enter and removes it with the × button or Backspace", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const input = await screen.findByLabelText("タグ");
    await user.type(input, "海");
    expect(await screen.findByRole("option", { name: "海" })).toBeTruthy();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ tags: ["旅行", "海"] }),
      );
    });
    await user.click(screen.getByRole("button", { name: "海を削除" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ tags: ["旅行"] }),
      );
    });
    await user.click(input);
    await user.keyboard("{Backspace}");
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ tags: [] }),
      );
    });
  });

  it("sets and clears a rating by clicking stars", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    await screen.findByDisplayValue("既存メモ");
    await user.click(screen.getByLabelText("5つ星"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ rating: 5 }),
      );
    });
    await user.click(screen.getByLabelText("5つ星"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ rating: null }),
      );
    });
  });

  it("does not save a non-http source URL", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const input = await screen.findByLabelText("参照元URL");
    await user.clear(input);
    await user.type(input, "javascript:alert(1)");
    await user.tab();
    expect((await screen.findByRole("alert")).textContent).toContain("http または https");
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ sourceUrl: "javascript:alert(1)" }),
    );
  });

  it("opens a saved http URL through the Rust command", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    await user.click(await screen.findByRole("button", { name: "https://example.com/a" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("open_source_url", {
        url: "https://example.com/a",
      });
    });
  });

  it("autosaves notes after typing stops", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const notes = await screen.findByLabelText("ノート");
    await user.clear(notes);
    await user.type(notes, "更新したメモ");
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ notes: "更新したメモ" }),
    );
    await waitFor(
      () => {
        expect(invoke).toHaveBeenCalledWith(
          "set_file_metadata",
          expect.objectContaining({ notes: "更新したメモ" }),
        );
      },
      { timeout: NOTES_AUTOSAVE_MS + 1500 },
    );
  });

  it("reloads the selected file when metadata-changed includes its path", async () => {
    render(<Inspector entry={fileEntry()} resolution={null} />);
    expect(await screen.findByDisplayValue("既存メモ")).toBeTruthy();
    invoke.mockImplementation(async (command: string) => {
      if (command === "get_file_metadata") {
        return metadata({ notes: "監視後のメモ", tags: ["更新"] });
      }
      if (command === "list_all_tags") {
        return ["更新"];
      }
      return metadata();
    });
    listeners.forEach((handler) => handler({ payload: ["/Photos/other.jpg"] }));
    expect(screen.getByDisplayValue("既存メモ")).toBeTruthy();
    listeners.forEach((handler) => handler({ payload: ["/Photos/a.jpg"] }));
    expect(await screen.findByDisplayValue("監視後のメモ")).toBeTruthy();
    expect(screen.getByText("更新")).toBeTruthy();
  });

  it("saves a rating even when the URL field has an invalid value", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "ftp://invalid");
    await user.click(screen.getByLabelText("5つ星"));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({
          rating: 5,
          sourceUrl: "https://example.com/a",
        }),
      );
    });
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ sourceUrl: "ftp://invalid" }),
    );
  });

  it("keeps edited notes when unmounting with an invalid URL", async () => {
    const user = userEvent.setup();
    const view = render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    const notes = screen.getByLabelText("ノート");
    await user.clear(url);
    await user.type(url, "ftp://invalid");
    await user.clear(notes);
    await user.type(notes, "残すメモ");
    view.unmount();
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({
          notes: "残すメモ",
          sourceUrl: "https://example.com/a",
        }),
      );
    });
  });

  it("ignores IME composition Enter in the tag and URL fields", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const tags = await screen.findByLabelText("タグ");
    await user.type(tags, "海");
    fireEvent.keyDown(tags, { key: "Enter", isComposing: true });
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ tags: ["旅行", "海"] }),
    );
    const url = screen.getByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "https://example.com/next");
    fireEvent.keyDown(url, { key: "Enter", isComposing: true });
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ sourceUrl: "https://example.com/next" }),
    );
  });

  it("adds the typed tag when no suggestion is selected", async () => {
    const user = userEvent.setup();
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata({ tags: [] });
      }
      if (command === "list_all_tags") {
        return ["旅行写真"];
      }
      if (command === "set_file_metadata") {
        return metadata({
          tags: args?.tags,
          notes: args?.notes ?? null,
          rating: args?.rating ?? null,
          sourceUrl: args?.sourceUrl ?? null,
        });
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const input = await screen.findByLabelText("タグ");
    await user.type(input, "写真");
    expect(await screen.findByRole("option", { name: "旅行写真" })).toBeTruthy();
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith(
        "set_file_metadata",
        expect.objectContaining({ tags: ["写真"] }),
      );
    });
    expect(invoke).not.toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ tags: ["旅行写真"] }),
    );
  });

  it("disables inputs while metadata is loading", async () => {
    let resolveGet: ((value: unknown) => void) | undefined;
    invoke.mockImplementation(async (command: string) => {
      if (command === "get_file_metadata") {
        return new Promise((resolve) => {
          resolveGet = resolve;
        });
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      return metadata();
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    expect(await screen.findByLabelText("タグ")).toHaveProperty("disabled", true);
    expect(screen.getByLabelText("ノート")).toHaveProperty("disabled", true);
    expect(screen.getByLabelText("参照元URL")).toHaveProperty("disabled", true);
    expect(screen.getByLabelText("5つ星")).toHaveProperty("disabled", true);
    resolveGet?.(metadata());
    await waitFor(() => {
      expect(screen.getByLabelText("タグ")).toHaveProperty("disabled", false);
    });
    expect(screen.getByDisplayValue("既存メモ")).toBeTruthy();
  });

  it("does not overwrite unsaved notes or tag input on metadata-changed", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const notes = await screen.findByLabelText("ノート");
    const tags = screen.getByLabelText("タグ");
    await user.clear(notes);
    await user.type(notes, "編集中のメモ");
    await user.type(tags, "入力中");
    invoke.mockImplementation(async (command: string) => {
      if (command === "get_file_metadata") {
        return metadata({ notes: "監視後のメモ", tags: ["更新"] });
      }
      if (command === "list_all_tags") {
        return ["更新"];
      }
      return metadata();
    });
    listeners.forEach((handler) => handler({ payload: ["/Photos/a.jpg"] }));
    await waitFor(() => {
      expect(screen.getByText("更新")).toBeTruthy();
    });
    expect(screen.getByDisplayValue("編集中のメモ")).toBeTruthy();
    expect(screen.getByDisplayValue("入力中")).toBeTruthy();
  });

  it("keeps a newly committed URL when rating is saved immediately after", async () => {
    const user = userEvent.setup();
    let releaseFirst: (() => void) | undefined;
    let saveCount = 0;
    const stored: {
      tags: string[];
      notes: string | null;
      rating: number | null;
      sourceUrl: string | null;
    } = {
      tags: ["旅行"],
      notes: "既存メモ",
      rating: 3,
      sourceUrl: "https://example.com/a",
    };
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata(stored);
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      if (command === "set_file_metadata") {
        saveCount += 1;
        if (saveCount === 1) {
          await new Promise<void>((resolve) => {
            releaseFirst = resolve;
          });
        }
        stored.tags = (args?.tags as string[]) ?? stored.tags;
        stored.notes = (args?.notes as string | null) ?? null;
        stored.rating = (args?.rating as number | null) ?? null;
        stored.sourceUrl = (args?.sourceUrl as string | null) ?? null;
        return metadata(stored);
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "https://example.com/new");
    await user.tab();
    await waitFor(() => {
      expect(releaseFirst).toBeTypeOf("function");
    });
    await user.click(screen.getByLabelText("2つ星"));
    releaseFirst?.();
    await waitFor(() => {
      expect(stored.sourceUrl).toBe("https://example.com/new");
      expect(stored.rating).toBe(2);
    });
    const saves = invoke.mock.calls.filter((call) => call[0] === "set_file_metadata");
    expect(saves[saves.length - 1]?.[1]).toEqual(
      expect.objectContaining({
        rating: 2,
        sourceUrl: "https://example.com/new",
      }),
    );
  });

  it("keeps a cleared URL when another field is saved immediately after", async () => {
    const user = userEvent.setup();
    let releaseFirst: (() => void) | undefined;
    let saveCount = 0;
    const stored: {
      tags: string[];
      notes: string | null;
      rating: number | null;
      sourceUrl: string | null;
    } = {
      tags: ["旅行"],
      notes: "既存メモ",
      rating: 3,
      sourceUrl: "https://example.com/a",
    };
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata(stored);
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      if (command === "set_file_metadata") {
        saveCount += 1;
        if (saveCount === 1) {
          await new Promise<void>((resolve) => {
            releaseFirst = resolve;
          });
        }
        stored.rating = (args?.rating as number | null) ?? null;
        stored.sourceUrl = (args?.sourceUrl as string | null) ?? null;
        stored.tags = (args?.tags as string[]) ?? stored.tags;
        stored.notes = (args?.notes as string | null) ?? null;
        return metadata(stored);
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.tab();
    await waitFor(() => {
      expect(releaseFirst).toBeTypeOf("function");
    });
    await user.click(screen.getByLabelText("2つ星"));
    releaseFirst?.();
    await waitFor(() => {
      expect(stored.sourceUrl).toBeNull();
      expect(stored.rating).toBe(2);
    });
    const saves = invoke.mock.calls.filter((call) => call[0] === "set_file_metadata");
    expect(saves[saves.length - 1]?.[1]).toEqual(
      expect.objectContaining({
        rating: 2,
        sourceUrl: null,
      }),
    );
  });

  it("rolls back a rejected URL so later rating and notes saves succeed", async () => {
    const user = userEvent.setup();
    const stored: {
      tags: string[];
      notes: string | null;
      rating: number | null;
      sourceUrl: string | null;
    } = {
      tags: ["旅行"],
      notes: "既存メモ",
      rating: 3,
      sourceUrl: "https://example.com/a",
    };
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata(stored);
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      if (command === "set_file_metadata") {
        if (args?.sourceUrl === "https://example.com/bad") {
          throw { code: "io", message: "この参照元URLは保存できません" };
        }
        stored.tags = (args?.tags as string[]) ?? stored.tags;
        stored.notes = (args?.notes as string | null) ?? null;
        stored.rating = (args?.rating as number | null) ?? null;
        stored.sourceUrl = (args?.sourceUrl as string | null) ?? null;
        return metadata(stored);
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "https://example.com/bad");
    await user.tab();
    expect((await screen.findByRole("alert")).textContent).toContain(
      "この参照元URLは保存できません",
    );
    await user.click(screen.getByLabelText("2つ星"));
    await waitFor(() => {
      expect(stored.rating).toBe(2);
      expect(stored.sourceUrl).toBe("https://example.com/a");
    });
    const notes = screen.getByLabelText("ノート");
    await user.clear(notes);
    await user.type(notes, "失敗後のメモ");
    await waitFor(
      () => {
        expect(stored.notes).toBe("失敗後のメモ");
        expect(stored.sourceUrl).toBe("https://example.com/a");
      },
      { timeout: NOTES_AUTOSAVE_MS + 1500 },
    );
  });

  it("keeps a newer URL committed while a rejected URL save is in flight", async () => {
    const user = userEvent.setup();
    let releaseFirst: (() => void) | undefined;
    const stored: {
      tags: string[];
      notes: string | null;
      rating: number | null;
      sourceUrl: string | null;
    } = {
      tags: ["旅行"],
      notes: "既存メモ",
      rating: 3,
      sourceUrl: "https://example.com/a",
    };
    invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === "get_file_metadata") {
        return metadata(stored);
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      if (command === "set_file_metadata") {
        if (args?.sourceUrl === "https://example.com/bad") {
          await new Promise<void>((resolve) => {
            releaseFirst = resolve;
          });
          throw { code: "io", message: "この参照元URLは保存できません" };
        }
        stored.sourceUrl = (args?.sourceUrl as string | null) ?? null;
        stored.rating = (args?.rating as number | null) ?? null;
        stored.notes = (args?.notes as string | null) ?? null;
        stored.tags = (args?.tags as string[]) ?? stored.tags;
        return metadata(stored);
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "https://example.com/bad");
    await user.tab();
    await waitFor(() => {
      expect(releaseFirst).toBeTypeOf("function");
    });
    await user.clear(url);
    await user.type(url, "https://example.com/newer");
    await user.tab();
    releaseFirst?.();
    await waitFor(() => {
      expect(stored.sourceUrl).toBe("https://example.com/newer");
    });
    await user.click(screen.getByLabelText("4つ星"));
    await waitFor(() => {
      expect(stored.rating).toBe(4);
      expect(stored.sourceUrl).toBe("https://example.com/newer");
    });
  });

  it("saves a committed URL with exactly one backend call", async () => {
    const user = userEvent.setup();
    render(<Inspector entry={fileEntry()} resolution={null} />);
    const url = await screen.findByLabelText("参照元URL");
    await user.clear(url);
    await user.type(url, "https://example.com/once");
    await user.tab();
    await waitFor(() => {
      expect(
        invoke.mock.calls.filter((call) => call[0] === "set_file_metadata"),
      ).toHaveLength(1);
    });
    expect(invoke).toHaveBeenCalledWith(
      "set_file_metadata",
      expect.objectContaining({ sourceUrl: "https://example.com/once" }),
    );
  });

  it("shows bulk tagging when two or more items are selected", async () => {
    const user = userEvent.setup();
    const second = fileEntry("/Photos/b.jpg");
    second.name = "b.jpg";
    render(
      <Inspector
        entry={null}
        selectedEntries={[fileEntry(), second]}
        resolution={null}
      />,
    );
    expect(await screen.findByText("2 件選択中")).toBeTruthy();
    expect(screen.queryByLabelText("ノート")).toBeNull();
    expect(screen.queryByLabelText("評価")).toBeNull();
    const input = await screen.findByLabelText("タグ");
    await user.type(input, "海");
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("bulk_add_tags", {
        paths: ["/Photos/a.jpg", "/Photos/b.jpg"],
        tags: ["海"],
      });
    });
    await user.click(screen.getByRole("button", { name: "旅行を削除" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("bulk_remove_tags", {
        paths: ["/Photos/a.jpg", "/Photos/b.jpg"],
        tags: ["旅行"],
      });
    });
  });

  it("ignores IME composition Enter in the bulk tag field", async () => {
    const user = userEvent.setup();
    const second = fileEntry("/Photos/b.jpg");
    render(
      <Inspector
        entry={null}
        selectedEntries={[fileEntry(), second]}
        resolution={null}
      />,
    );
    const input = await screen.findByLabelText("タグ");
    await user.type(input, "海");
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(invoke).not.toHaveBeenCalledWith(
      "bulk_add_tags",
      expect.objectContaining({ tags: ["海"] }),
    );
  });

  it("shows a readable error when saving fails", async () => {
    const user = userEvent.setup();
    invoke.mockImplementation(async (command: string) => {
      if (command === "get_file_metadata") {
        return metadata();
      }
      if (command === "list_all_tags") {
        return ["旅行"];
      }
      if (command === "set_file_metadata") {
        throw { code: "io", message: "メタ情報DBを開けません: locked" };
      }
      return undefined;
    });
    render(<Inspector entry={fileEntry()} resolution={null} />);
    await screen.findByDisplayValue("既存メモ");
    await user.click(screen.getByLabelText("1つ星"));
    expect((await screen.findByRole("alert")).textContent).toContain(
      "メタ情報のデータベースを開けませんでした。",
    );
  });
});
