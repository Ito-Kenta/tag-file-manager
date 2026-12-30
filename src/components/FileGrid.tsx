import { useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { convertFileSrc } from "@tauri-apps/api/core";
import type { DirEntry } from "../lib/types";
import { kindLabel } from "../lib/fileKind";
import { FileIcon } from "./FileIcon";

type Props = {
  entries: DirEntry[];
  selectedPath: string | null;
  thumbnails: Record<string, string>;
  onSelect: (entry: DirEntry) => void;
  onOpen: (entry: DirEntry) => void;
  onVisibleEntries: (entries: DirEntry[]) => void;
};

const CARD_HEIGHT = 188;

export function FileGrid({
  entries,
  selectedPath,
  thumbnails,
  onSelect,
  onOpen,
  onVisibleEntries,
}: Props) {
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

  const columns = Math.max(1, Math.floor((width - 32) / 160));
  const rows = Math.ceil(entries.length / columns);

  // TanStack Virtual returns unmemoizable functions; the grid still virtualizes correctly.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => parentRef.current,
    estimateSize: () => CARD_HEIGHT,
    overscan: 4,
  });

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

  return (
    <div ref={parentRef} className="grid-scroll">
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
                transform: `translateY(${row.start}px)`,
                gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              }}
            >
              {rowEntries.map((entry) => {
                const thumb = thumbnails[entry.path];
                return (
                  <button
                    key={entry.path}
                    className={`card ${selectedPath === entry.path ? "selected" : ""}`}
                    onClick={() => onSelect(entry)}
                    onDoubleClick={() => onOpen(entry)}
                  >
                    <div className="thumb">
                      {thumb ? (
                        <img src={convertFileSrc(thumb)} alt="" />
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
