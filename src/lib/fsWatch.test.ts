import { describe, expect, it } from "vitest";
import {
  emptyReloadThrottle,
  folderNeedsReload,
  keepSelectionAfterReload,
  keepThumbnailsForEntries,
  pendingSelectionForBatch,
  markReloadFired,
  nextWatchGeneration,
  noteReloadEvent,
  overflowReloadCount,
  renamedSelection,
  RELOAD_DEBOUNCE_MS,
  RELOAD_MAX_WAIT_MS,
  shouldIgnoreWatchGeneration,
  type FsWatchBatch,
} from "./fsWatch";

function batch(partial: Partial<FsWatchBatch> = {}): FsWatchBatch {
  return {
    root: "/lib",
    changes: [],
    lastEventId: 1,
    overflow: false,
    rescanRequired: false,
    source: "live",
    generation: 1,
    ...partial,
  };
}

describe("watch generation", () => {
  it("ignores events whose generation is older than the current one", () => {
    expect(shouldIgnoreWatchGeneration(2, 3)).toBe(true);
    expect(shouldIgnoreWatchGeneration(3, 3)).toBe(false);
    expect(shouldIgnoreWatchGeneration(4, 3)).toBe(false);
    expect(nextWatchGeneration(4, 3)).toBe(4);
    expect(nextWatchGeneration(2, 3)).toBe(3);
  });
});

describe("current folder reload", () => {
  it("reloads when a direct child of the displayed folder changes", () => {
    expect(
      folderNeedsReload(
        "/lib/album",
        batch({
          changes: [
            {
              path: "/lib/album/a.jpg",
              kind: "created",
              fromPath: null,
              inode: 1,
              isDir: false,
            },
          ],
        }),
      ),
    ).toBe(true);
  });

  it("does not reload when only a nested folder changed", () => {
    expect(
      folderNeedsReload(
        "/lib/album",
        batch({
          changes: [
            {
              path: "/lib/album/nested/a.jpg",
              kind: "modified",
              fromPath: null,
              inode: 1,
              isDir: false,
            },
          ],
        }),
      ),
    ).toBe(false);
  });

  it("reloads when a file moved out of the displayed folder", () => {
    expect(
      folderNeedsReload(
        "/lib/album",
        batch({
          changes: [
            {
              path: "/lib/other/a.jpg",
              kind: "moved",
              fromPath: "/lib/album/a.jpg",
              inode: 1,
              isDir: false,
            },
          ],
        }),
      ),
    ).toBe(true);
  });

  it("reloads the displayed folder once for overflow or scan fallback", () => {
    expect(folderNeedsReload("/lib/album", batch({ overflow: true }))).toBe(true);
    expect(
      folderNeedsReload("/lib/album", batch({ rescanRequired: true, source: "scan" })),
    ).toBe(true);
    expect(
      folderNeedsReload(
        "/lib/album",
        batch({
          source: "scan",
          changes: [
            {
              path: "/lib/other/a.jpg",
              kind: "created",
              fromPath: null,
              inode: 1,
              isDir: false,
            },
          ],
        }),
      ),
    ).toBe(true);
    expect(
      overflowReloadCount([
        batch({ overflow: true }),
        batch({ overflow: true, rescanRequired: true }),
        batch({ source: "scan" }),
      ]),
    ).toBe(1);
  });
});

describe("selection and thumbnails", () => {
  it("keeps the selected path when it is still listed", () => {
    expect(keepSelectionAfterReload("/lib/a.jpg", ["/lib/a.jpg", "/lib/b.jpg"])).toBe(
      "/lib/a.jpg",
    );
    expect(keepSelectionAfterReload("/lib/gone.jpg", ["/lib/a.jpg"])).toBeNull();
  });

  it("follows a rename across debounced batches", () => {
    const first = batch({
      changes: [
        {
          path: "/lib/mid.jpg",
          kind: "moved",
          fromPath: "/lib/old.jpg",
          inode: 9,
          isDir: false,
        },
      ],
    });
    const second = batch({
      changes: [
        {
          path: "/lib/new.jpg",
          kind: "moved",
          fromPath: "/lib/mid.jpg",
          inode: 9,
          isDir: false,
        },
      ],
    });
    const pending = pendingSelectionForBatch(null, "/lib/old.jpg", first);
    expect(pending).toBe("/lib/mid.jpg");
    expect(pendingSelectionForBatch(pending, "/lib/old.jpg", second)).toBe(
      "/lib/new.jpg",
    );
  });

  it("follows a renamed selection to the new path", () => {
    expect(
      renamedSelection(
        "/lib/old.jpg",
        batch({
          changes: [
            {
              path: "/lib/new.jpg",
              kind: "moved",
              fromPath: "/lib/old.jpg",
              inode: 9,
              isDir: false,
            },
          ],
        }),
      ),
    ).toBe("/lib/new.jpg");
  });

  it("drops thumbnails for paths that disappeared", () => {
    expect(
      keepThumbnailsForEntries(
        { "/lib/a.jpg": "cache/a", "/lib/gone.jpg": "cache/gone" },
        ["/lib/a.jpg"],
      ),
    ).toEqual({ "/lib/a.jpg": "cache/a" });
  });
});

describe("reload throttle", () => {
  it("coalesces a burst of copy events into a delayed reload", () => {
    let state = emptyReloadThrottle();
    const delays: number[] = [];
    for (const now of [0, 40, 80, 120, 160]) {
      const planned = noteReloadEvent(state, now);
      state = planned.state;
      delays.push(planned.delayMs);
    }
    expect(delays.every((delay) => delay > 0)).toBe(true);
    expect(delays[delays.length - 1]).toBe(RELOAD_DEBOUNCE_MS);
    const fired = markReloadFired();
    expect(fired.firstPendingAt).toBeNull();
  });

  it("fires by the max wait even if copies keep arriving", () => {
    let state = emptyReloadThrottle();
    let delay = 0;
    for (let now = 0; now <= RELOAD_MAX_WAIT_MS; now += 100) {
      const planned = noteReloadEvent(state, now);
      state = planned.state;
      delay = planned.delayMs;
    }
    expect(delay).toBe(0);
  });
});
