import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { Button } from "./components/Button";
import { IgnoreSettingsDialog } from "./components/IgnoreSettingsDialog";
import { FileGrid } from "./components/FileGrid";
import { useFsWatch } from "./hooks/useFsWatch";
import { Inspector } from "./components/Inspector";
import { PaneSplitter } from "./components/PaneSplitter";
import { PreviewOverlay } from "./components/PreviewOverlay";
import { Sidebar } from "./components/Sidebar";
import { Toolbar } from "./components/Toolbar";
import {
  DEMO_ENTRIES,
  DEMO_RESOLUTIONS,
  DEMO_ROOT,
  DEMO_THUMBS,
  demoPreviewSrc,
} from "./demo/library";
import { useFolderTags } from "./hooks/useFolderTags";
import { diffVisibleThumbnails, isCurrentLoad, sidebarInstanceKey } from "./lib/browser";
import { emptyFilter, filterEntries, isFilterActive, type FolderFilter } from "./lib/filter";
import { keepThumbnailsForEntries } from "./lib/fsWatch";
import {
  applyItemClick,
  emptySelection,
  isTypingTarget,
  keepSelectionAfterReload as keepMultiSelectionAfterReload,
  primarySelectedPath,
  selectAllVisible,
  selectionSet,
  type SelectionState,
} from "./lib/selection";
import { canOpenPreview, listingMessage } from "./lib/fileKind";
import { clampThumbSize, THUMB_SIZE_DEFAULT } from "./lib/layout";
import { mediaSrc } from "./lib/mediaSrc";
import {
  browserStorage,
  clampPreferredPaneWidths,
  displayPaneWidths,
  loadPreferredPaneWidths,
  savePaneWidths,
  type PaneWidths,
} from "./lib/panes";
import { isTauriRuntime } from "./lib/paths";
import { DEFAULT_SORT, nextSortState, sortEntries, type SortKey, type SortState } from "./lib/sort";
import type {
  DirEntry,
  ListDirectoryResponse,
  ThumbnailResponse,
} from "./lib/types";
import { isCommandError } from "./lib/types";

const THUMB_SIZE_KEY = "tfm.thumbSize";

function readThumbSize(): number {
  const raw = browserStorage()?.getItem(THUMB_SIZE_KEY);
  return clampThumbSize(raw ? Number(raw) : THUMB_SIZE_DEFAULT);
}

function applyThemeFromQuery() {
  const theme = new URLSearchParams(window.location.search).get("theme");
  if (theme === "light" || theme === "dark") {
    document.documentElement.dataset.theme = theme;
  } else {
    delete document.documentElement.dataset.theme;
  }
}

export default function App() {
  const demo = !isTauriRuntime();
  const [root, setRoot] = useState<string | null>(demo ? DEMO_ROOT : null);
  const [currentPath, setCurrentPath] = useState<string | null>(
    demo ? DEMO_ROOT : null,
  );
  const [entries, setEntries] = useState<DirEntry[]>(demo ? DEMO_ENTRIES : []);
  const [errorCode, setErrorCode] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [selection, setSelection] = useState<SelectionState>(emptySelection);
  const [filter, setFilter] = useState<FolderFilter>(emptyFilter);
  const selectedPath = primarySelectedPath(selection);
  const [preview, setPreview] = useState<DirEntry | null>(null);
  const [thumbnails, setThumbnails] = useState<Record<string, string>>(
    demo ? DEMO_THUMBS : {},
  );
  const [thumbSize, setThumbSize] = useState(readThumbSize);
  const [sort, setSort] = useState<SortState>(DEFAULT_SORT);
  const [preferredPanes, setPreferredPanes] = useState<PaneWidths>(() =>
    loadPreferredPaneWidths(browserStorage()),
  );
  const [windowWidth, setWindowWidth] = useState(() => window.innerWidth);
  const panes = displayPaneWidths(preferredPanes, windowWidth);
  const [resolution, setResolution] = useState<{
    width: number;
    height: number;
  } | null>(null);
  const generationRef = useRef(0);
  const loadIdRef = useRef(0);
  const refreshIdRef = useRef(0);
  const requestedRef = useRef(new Set<string>());
  const tokenRef = useRef(0);
  const pathTokensRef = useRef(new Map<string, number>());
  const currentPathRef = useRef(currentPath);
  const selectedPathRef = useRef(selectedPath);
  const visibleEntriesRef = useRef<DirEntry[]>([]);
  const previewRef = useRef<DirEntry | null>(null);
  const scrollTopRef = useRef(0);
  const [restoreScrollTop, setRestoreScrollTop] = useState<number | null>(null);
  const [ignoreSettingsOpen, setIgnoreSettingsOpen] = useState(false);
  const [ignoreEpoch, setIgnoreEpoch] = useState(0);

  const sortedEntries = useMemo(() => sortEntries(entries, sort), [entries, sort]);
  const { tagsByPath, allTags } = useFolderTags(sortedEntries, Boolean(currentPath));
  const visibleEntries = useMemo(
    () => filterEntries(sortedEntries, filter, tagsByPath),
    [sortedEntries, filter, tagsByPath],
  );
  const selectedEntries = useMemo(
    () =>
      selection.paths
        .map((path) => visibleEntries.find((entry) => entry.path === path))
        .filter((entry): entry is NonNullable<typeof entry> => Boolean(entry)),
    [selection.paths, visibleEntries],
  );
  const selectedEntry = selectedEntries.length === 1 ? (selectedEntries[0] ?? null) : null;
  const inspectorResolution = !selectedEntry
    ? null
    : demo
      ? (DEMO_RESOLUTIONS[selectedEntry.path] ?? null)
      : resolution;

  const loadFolder = useCallback(async (path: string) => {
    if (!isTauriRuntime()) {
      setCurrentPath(path);
      setEntries(path === DEMO_ROOT ? DEMO_ENTRIES : []);
      setSelection(emptySelection());
      setFilter(emptyFilter());
      setPreview(null);
      setThumbnails(path === DEMO_ROOT ? DEMO_THUMBS : {});
      return;
    }
    const loadId = loadIdRef.current + 1;
    loadIdRef.current = loadId;
    refreshIdRef.current += 1;
    scrollTopRef.current = 0;
    setRestoreScrollTop(null);
    setLoading(true);
    setErrorCode(null);
    setSelection(emptySelection());
    setFilter(emptyFilter());
    setPreview(null);
    requestedRef.current = new Set();
    pathTokensRef.current = new Map();
    setThumbnails({});
    try {
      const generation = await invoke<number>("cancel_thumbnails");
      if (!isCurrentLoad(loadId, loadIdRef.current)) {
        return;
      }
      generationRef.current = generation;
      const listing = await invoke<ListDirectoryResponse>("list_folder", {
        path,
      });
      if (!isCurrentLoad(loadId, loadIdRef.current)) {
        return;
      }
      setCurrentPath(listing.path);
      setEntries(listing.entries);
      const mediaPaths = listing.entries
        .filter((entry) => entry.kind === "image" || entry.kind === "video")
        .map((entry) => entry.path);
      if (mediaPaths.length > 0) {
        void invoke<Array<{ path: string; dataless: boolean }>>("probe_cloud_files", {
          paths: mediaPaths,
        }).then((rows) => {
          if (!isCurrentLoad(loadId, loadIdRef.current)) {
            return;
          }
          const cloud = new Map(rows.map((row) => [row.path, row.dataless]));
          setEntries((current) =>
            current.map((entry) => {
              const dataless = cloud.get(entry.path);
              if (dataless === undefined) {
                return entry;
              }
              return {
                ...entry,
                dataless,
                thumbnailEligible: entry.thumbnailEligible && !dataless,
                previewable: entry.previewable && !dataless,
              };
            }),
          );
        });
      }
    } catch (error) {
      if (!isCurrentLoad(loadId, loadIdRef.current)) {
        return;
      }
      setEntries([]);
      setCurrentPath(path);
      setErrorCode(isCommandError(error) ? error.code : "io");
    } finally {
      if (isCurrentLoad(loadId, loadIdRef.current)) {
        setLoading(false);
      }
    }
  }, []);

  const refreshFolder = useCallback(async (nextSelectedPath: string | null) => {
    const path = currentPathRef.current;
    if (!path || !isTauriRuntime()) {
      return;
    }
    const loadId = loadIdRef.current;
    const refreshId = refreshIdRef.current + 1;
    refreshIdRef.current = refreshId;
    try {
      const listing = await invoke<ListDirectoryResponse>("list_folder", {
        path,
      });
      if (
        refreshId !== refreshIdRef.current ||
        !isCurrentLoad(loadId, loadIdRef.current) ||
        currentPathRef.current !== path
      ) {
        return;
      }
      const entryPaths = listing.entries.map((entry) => entry.path);
      const scrollTop = scrollTopRef.current;
      setCurrentPath(listing.path);
      setEntries(listing.entries);
      setSelection((current) => {
        const kept = keepMultiSelectionAfterReload(current, entryPaths);
        if (kept.paths.length > 0) {
          return kept;
        }
        if (nextSelectedPath && entryPaths.includes(nextSelectedPath)) {
          return { paths: [nextSelectedPath], anchor: nextSelectedPath };
        }
        return kept;
      });
      setThumbnails((current) => keepThumbnailsForEntries(current, entryPaths));
      const listed = new Set(entryPaths);
      requestedRef.current = new Set(
        [...requestedRef.current].filter((requested) => listed.has(requested)),
      );
      setRestoreScrollTop(scrollTop);
      const mediaPaths = listing.entries
        .filter((entry) => entry.kind === "image" || entry.kind === "video")
        .map((entry) => entry.path);
      if (mediaPaths.length > 0) {
        void invoke<Array<{ path: string; dataless: boolean }>>("probe_cloud_files", {
          paths: mediaPaths,
        }).then((rows) => {
          if (
            refreshId !== refreshIdRef.current ||
            !isCurrentLoad(loadId, loadIdRef.current)
          ) {
            return;
          }
          const cloud = new Map(rows.map((row) => [row.path, row.dataless]));
          setEntries((current) =>
            current.map((entry) => {
              const dataless = cloud.get(entry.path);
              if (dataless === undefined) {
                return entry;
              }
              return {
                ...entry,
                dataless,
                thumbnailEligible: entry.thumbnailEligible && !dataless,
                previewable: entry.previewable && !dataless,
              };
            }),
          );
        });
      }
    } catch (error) {
      if (
        refreshId !== refreshIdRef.current ||
        !isCurrentLoad(loadId, loadIdRef.current)
      ) {
        return;
      }
      setErrorCode(isCommandError(error) ? error.code : "io");
    }
  }, []);

  useFsWatch({
    enabled: !demo && Boolean(root && currentPath),
    root,
    currentPath,
    selectedPath,
    onReload: (nextSelectedPath) => {
      void refreshFolder(nextSelectedPath ?? selectedPathRef.current);
    },
  });

  async function openFolder() {
    if (!isTauriRuntime()) {
      setRoot(DEMO_ROOT);
      await loadFolder(DEMO_ROOT);
      return;
    }
    const selected = await open({
      directory: true,
      multiple: false,
      title: "フォルダを選択",
    });
    if (typeof selected !== "string") {
      return;
    }
    const canonical = await invoke<string>("activate_root", { path: selected });
    setRoot(canonical);
    await loadFolder(canonical);
  }

  const requestVisibleThumbnails = useCallback((visible: DirEntry[]) => {
    if (!isTauriRuntime()) {
      return;
    }
    const generation = generationRef.current;
    const diff = diffVisibleThumbnails(requestedRef.current, visible);
    if (diff.cancel.length > 0) {
      const items = diff.cancel.map((path) => {
        requestedRef.current.delete(path);
        return [path, pathTokensRef.current.get(path) ?? 0] as [string, number];
      });
      void invoke("cancel_thumbnail_paths", { items });
    }
    for (const entry of diff.request) {
      requestedRef.current.add(entry.path);
      const token = tokenRef.current + 1;
      tokenRef.current = token;
      pathTokensRef.current.set(entry.path, token);
      void invoke<ThumbnailResponse>("request_thumbnail", {
        path: entry.path,
        generation,
        token,
      }).then((response) => {
        if (
          generation !== generationRef.current ||
          !requestedRef.current.has(entry.path) ||
          response.status !== "ready" ||
          !response.cachePath
        ) {
          return;
        }
        setThumbnails((current) => ({
          ...current,
          [entry.path]: response.cachePath as string,
        }));
      });
    }
  }, []);

  function openEntry(entry: DirEntry) {
    if (entry.kind === "folder") {
      void loadFolder(entry.path);
      return;
    }
    if (canOpenPreview(entry) || (entry.kind === "video" && !entry.dataless)) {
      setPreview(entry);
    }
  }

  useEffect(() => {
    currentPathRef.current = currentPath;
    selectedPathRef.current = selectedPath;
    visibleEntriesRef.current = visibleEntries;
    previewRef.current = preview;
  }, [currentPath, selectedPath, visibleEntries, preview]);

  useEffect(() => {
    applyThemeFromQuery();
  }, []);

  useEffect(() => {
    if (restoreScrollTop === null) {
      return;
    }
    const frame = window.requestAnimationFrame(() => {
      setRestoreScrollTop(null);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [restoreScrollTop]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        if (previewRef.current) {
          setPreview(null);
          return;
        }
        if (!isTypingTarget(event.target)) {
          setSelection(emptySelection());
        }
        return;
      }
      if (
        (event.metaKey || event.ctrlKey) &&
        event.key.toLowerCase() === "a" &&
        !isTypingTarget(event.target)
      ) {
        event.preventDefault();
        setSelection(
          selectAllVisible(visibleEntriesRef.current.map((entry) => entry.path)),
        );
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    const onResize = () => {
      setWindowWidth(window.innerWidth);
    };
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  useEffect(() => {
    savePaneWidths(browserStorage(), preferredPanes);
  }, [preferredPanes]);

  useEffect(() => {
    browserStorage()?.setItem(THUMB_SIZE_KEY, String(thumbSize));
  }, [thumbSize]);

  useEffect(() => {
    if (
      demo ||
      !selectedEntry ||
      (selectedEntry.kind !== "image" && selectedEntry.kind !== "video")
    ) {
      return;
    }
    let cancelled = false;
    const src = mediaSrc(selectedEntry.path, "media");
    if (selectedEntry.kind === "image") {
      const image = new Image();
      image.onload = () => {
        if (!cancelled) {
          setResolution({ width: image.naturalWidth, height: image.naturalHeight });
        }
      };
      image.onerror = () => {
        if (!cancelled) {
          setResolution(null);
        }
      };
      image.src = src;
    } else {
      const video = document.createElement("video");
      video.preload = "metadata";
      video.onloadedmetadata = () => {
        if (!cancelled) {
          setResolution({ width: video.videoWidth, height: video.videoHeight });
        }
      };
      video.onerror = () => {
        if (!cancelled) {
          setResolution(null);
        }
      };
      video.src = src;
    }
    return () => {
      cancelled = true;
    };
  }, [demo, selectedEntry]);

  function resizeSidebar(delta: number) {
    setPreferredPanes((current) => {
      const displayed = displayPaneWidths(current, window.innerWidth);
      return clampPreferredPaneWidths({
        ...current,
        sidebar: displayed.sidebar + delta,
      });
    });
  }

  function resizeInspector(delta: number) {
    setPreferredPanes((current) => {
      const displayed = displayPaneWidths(current, window.innerWidth);
      return clampPreferredPaneWidths({
        ...current,
        inspector: displayed.inspector - delta,
      });
    });
  }

  if (!root || !currentPath) {
    return (
      <div className="welcome">
        <div className="welcome-card">
          <h1>フォルダブラウザ</h1>
          <p>
            既存のフォルダ構成はそのままに、画像と動画を閲覧します。ファイルの移動や変更は行いません。
          </p>
          <Button variant="primary" onClick={() => void openFolder()}>
            フォルダを開く
          </Button>
          <Button variant="normal" onClick={() => setIgnoreSettingsOpen(true)}>
            無視パターン
          </Button>
        </div>
        {ignoreSettingsOpen && (
          <IgnoreSettingsDialog
            onClose={() => setIgnoreSettingsOpen(false)}
            onSaved={() => undefined}
          />
        )}
      </div>
    );
  }

  const message = listingMessage(errorCode, !loading && entries.length === 0);

  return (
    <div
      className="app-shell"
      data-app-shell
      style={{
        gridTemplateColumns: `${panes.sidebar}px var(--pane-gap) minmax(0, 1fr) var(--pane-gap) ${panes.inspector}px`,
      }}
    >
      <Sidebar
        key={`${sidebarInstanceKey(root)}:${ignoreEpoch}`}
        root={root}
        currentPath={currentPath}
        onOpen={(path) => void loadFolder(path)}
      />
      <PaneSplitter label="サイドバーの幅" onDrag={resizeSidebar} />
      <section className="main">
        <div className="main-header">
          <Toolbar
            root={root}
            currentPath={currentPath}
            thumbSize={thumbSize}
            sort={sort}
            filter={filter}
            allTags={allTags}
            matchCount={visibleEntries.length}
            totalCount={sortedEntries.length}
            onOpenFolder={() => void openFolder()}
            onNavigate={(path) => void loadFolder(path)}
            onThumbSize={(size) => setThumbSize(clampThumbSize(size))}
            onSort={(key: SortKey) => setSort((current) => nextSortState(current, key))}
            onFilter={setFilter}
          />
          <Button variant="normal" onClick={() => setIgnoreSettingsOpen(true)}>
            無視パターン
          </Button>
        </div>
        <div className="content">
          {loading ? (
            <div className="message">読み込み中…</div>
          ) : message ? (
            <div className="message">
              <div>
                <strong>
                  {errorCode === "permission_denied"
                    ? "読み取れません"
                    : errorCode
                      ? "フォルダを開けません"
                      : "空のフォルダ"}
                </strong>
                {message}
              </div>
            </div>
          ) : isFilterActive(filter) && visibleEntries.length === 0 ? (
            <div className="message">
              <div>
                <strong>一致する項目がありません</strong>
                フィルタをクリアすると一覧に戻ります。
              </div>
            </div>
          ) : (
            <FileGrid
              entries={visibleEntries}
              selectedPaths={selectionSet(selection)}
              thumbnails={thumbnails}
              thumbSize={thumbSize}
              restoreScrollTop={restoreScrollTop}
              onScrollTop={(scrollTop) => {
                scrollTopRef.current = scrollTop;
              }}
              onSelect={(entry, modifiers) => {
                setSelection((current) =>
                  applyItemClick(
                    current,
                    entry.path,
                    modifiers ?? { metaKey: false, shiftKey: false },
                    visibleEntries.map((item) => item.path),
                  ),
                );
                setResolution(null);
              }}
              onOpen={openEntry}
              onVisibleEntries={requestVisibleThumbnails}
            />
          )}
        </div>
      </section>
      <PaneSplitter label="インスペクタの幅" onDrag={resizeInspector} />
      <Inspector
        entry={selectedEntry}
        selectedEntries={selectedEntries}
        resolution={inspectorResolution}
      />
      {preview && (
        <PreviewOverlay
          entry={preview}
          src={demo ? demoPreviewSrc(preview.path) : undefined}
          onClose={() => setPreview(null)}
        />
      )}
      {ignoreSettingsOpen && (
        <IgnoreSettingsDialog
          onClose={() => setIgnoreSettingsOpen(false)}
          onSaved={() => {
            setIgnoreEpoch((value) => value + 1);
            void refreshFolder(selectedPathRef.current);
          }}
        />
      )}
    </div>
  );
}
