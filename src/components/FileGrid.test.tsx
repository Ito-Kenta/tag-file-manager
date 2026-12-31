/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FileGrid } from "./FileGrid";
import type { DirEntry } from "../lib/types";
import { installJsdomLayout } from "../test/jsdomLayout";

function makeEntries(count: number): DirEntry[] {
  return Array.from({ length: count }, (_, index) => ({
    name: `file-${index}.jpg`,
    path: `/Demo/file-${index}.jpg`,
    kind: "image" as const,
    extension: "jpg",
    identity: { size: 1000 + index, modifiedMs: 1_710_000_000_000 + index, inode: index + 1 },
    hidden: false,
    dataless: false,
    thumbnailEligible: true,
    previewable: true,
  }));
}

describe("FileGrid virtualization", () => {
  beforeEach(() => {
    installJsdomLayout();
  });

  afterEach(() => {
    cleanup();
  });

  it("uses the center pane as the virtualizer scroll element", async () => {
    const { container } = render(
      <FileGrid
        entries={makeEntries(40)}
        selectedPath={null}
        thumbnails={{}}
        thumbSize={128}
        onSelect={() => undefined}
        onOpen={() => undefined}
        onVisibleEntries={() => undefined}
      />,
    );
    const scroll = container.querySelector("[data-scroll-pane='center']");
    expect(scroll).toBeTruthy();
    expect(scroll?.classList.contains("grid-scroll")).toBe(true);
    await waitFor(() => {
      expect(container.querySelectorAll(".card").length).toBeGreaterThan(0);
    });
  });

  it("virtualizes a 10,000-item folder instead of mounting every card", async () => {
    const { container } = render(
      <FileGrid
        entries={makeEntries(10_000)}
        selectedPath={null}
        thumbnails={{}}
        thumbSize={128}
        onSelect={() => undefined}
        onOpen={() => undefined}
        onVisibleEntries={() => undefined}
      />,
    );
    await waitFor(() => {
      const cards = container.querySelectorAll(".card").length;
      expect(cards).toBeGreaterThan(0);
      expect(cards).toBeLessThan(400);
    });
  });

  it("restores the center pane scroll position after a reload", async () => {
    const onScrollTop = vi.fn();
    const { container, rerender } = render(
      <FileGrid
        entries={makeEntries(80)}
        selectedPath="/Demo/file-3.jpg"
        thumbnails={{}}
        thumbSize={128}
        restoreScrollTop={null}
        onScrollTop={onScrollTop}
        onSelect={() => undefined}
        onOpen={() => undefined}
        onVisibleEntries={() => undefined}
      />,
    );
    const scroll = container.querySelector("[data-scroll-pane='center']") as HTMLElement;
    scroll.scrollTop = 240;
    fireEvent.scroll(scroll);
    expect(onScrollTop).toHaveBeenCalledWith(240);

    rerender(
      <FileGrid
        entries={makeEntries(80)}
        selectedPath="/Demo/file-3.jpg"
        thumbnails={{}}
        thumbSize={128}
        restoreScrollTop={240}
        onScrollTop={onScrollTop}
        onSelect={() => undefined}
        onOpen={() => undefined}
        onVisibleEntries={() => undefined}
      />,
    );
    await waitFor(() => {
      expect(scroll.scrollTop).toBe(240);
    });
  });
});
