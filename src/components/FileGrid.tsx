import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { DirEntry } from "../lib/types";
import { kindLabel } from "../lib/fileKind";
import { cardHeight, gridColumnCount } from "../lib/layout";
import { mediaSrc } from "../lib/mediaSrc";
import { FileIcon } from "./FileIcon";

type SelectModifiers = {
  metaKey: boolean;
  shiftKey: boolean;
};

type Props = {
  entries: DirEntry[];
  selectedPath?: string | null;
  selectedPaths?: Iterable<string>;
  thumbnails: Record<string, string>;
  thumbSize: number;
  onSelect: (entry: DirEntry, modifiers?: SelectModifiers) => void;
  onOpen: (entry: DirEntry) => void;
  onVisibleEntries: (entries: DirEntry[]) => void;
  restoreScrollTop?: number | null;
  onScrollTop?: (scrollTop: number) => void;
};

export function FileGrid({
  entries,
  selectedPath = null,
  selectedPaths,
  thumbnails,
  thumbSize,
  onSelect,
  onOpen,
  onVisibleEntries,
  restoreScrollTop = null,
  onScrollTop,
}: Props) {
  const selected = selectedPaths
    ? selectedPaths instanceof Set
      ? selectedPaths
      : new Set(selectedPaths)
    : new Set(selectedPath ? [selectedPath] : []);
  const parentRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);

  useEffect(() => {
    const node = parentRef.current;
    if (!node) {
      return;
    }
    const observer = new ResizeObserver((records) => {
      const next = records[0]?.contentRect.width ?? node.clientWidth;
      setWidth(next);
    });
    observer.observe(node);
    setWidth(node.clientWidth);
    return () => observer.disconnect();
  }, []);

  const columns = gridColumnCount(width, thumbSize);
  const rows = Math.ceil(entries.length / columns);
  const rowHeight = cardHeight(thumbSize);

  // TanStack Virtual returns unmemoizable functions; the grid still virtualizes correctly.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => parentRef.current,
    estimateSize: () => rowHeight,
    overscan: 4,
  });

  useEffect(() => {
    virtualizer.measure();
  }, [rowHeight, columns, virtualizer]);

  const virtualRows = virtualizer.getVirtualItems();

  const visibleEntries = useMemo(() => {
    const visible: DirEntry[] = [];
    for (const row of virtualRows) {
      const start = row.index * columns;
      visible.push(...entries.slice(start, start + columns));
    }
    return visible;
  }, [virtualRows, columns, entries]);

  useEffect(() => {
    onVisibleEntries(visibleEntries);
  }, [visibleEntries, onVisibleEntries]);

  useLayoutEffect(() => {
    const node = parentRef.current;
    if (!node || restoreScrollTop === null) {
      return;
    }
    node.scrollTop = restoreScrollTop;
  }, [entries, restoreScrollTop]);

  return (
    <div
      ref={parentRef}
      className="grid-scroll"
      data-scroll-pane="center"
      onScroll={(event) => onScrollTop?.(event.currentTarget.scrollTop)}
    >
      <div
        style={{
          height: virtualizer.getTotalSize(),
          position: "relative",
        }}
      >
        {virtualRows.map((row) => {
          const start = row.index * columns;
          const rowEntries = entries.slice(start, start + columns);
          return (
            <div
              key={row.key}
              className="grid-row"
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                height: rowHeight,
                transform: `translateY(${row.start}px)`,
                gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              }}
            >
              {rowEntries.map((entry) => {
                const thumb = thumbnails[entry.path];
                const isSelected = selected.has(entry.path);
                return (
                  <button
                    key={entry.path}
                    className={`card ${isSelected ? "selected" : ""}`}
                    aria-selected={isSelected}
                    onClick={(event) =>
                      onSelect(entry, {
                        metaKey: event.metaKey || event.ctrlKey,
                        shiftKey: event.shiftKey,
                      })
                    }
                    onDoubleClick={() => onOpen(entry)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        onOpen(entry);
                      }
                    }}
                  >
                    <div className="thumb" style={{ height: thumbSize }}>
                      {thumb ? (
                        <img src={mediaSrc(thumb)} alt="" />
                      ) : (
                        <FileIcon
                          kind={entry.kind}
                          label={kindLabel(entry.kind, entry.extension)}
                        />
                      )}
                    </div>
                    <div className="card-name">{entry.name}</div>
                    <div className="card-kind">
                      {entry.dataless
                        ? "クラウドのみ"
                        : kindLabel(entry.kind, entry.extension)}
                    </div>
                  </button>
                );
              })}
            </div>
          );
        })}
      </div>
    </div>
  );
}
