import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { FileGrid } from "./components/FileGrid";
import { PreviewOverlay } from "./components/PreviewOverlay";
import { Sidebar } from "./components/Sidebar";
import { diffVisibleThumbnails, isCurrentLoad, sidebarInstanceKey } from "./lib/browser";
import { canOpenPreview, listingMessage } from "./lib/fileKind";
import { folderTitle, isTauriRuntime } from "./lib/paths";
import type {
  DirEntry,
  ListDirectoryResponse,
  ThumbnailResponse,
} from "./lib/types";
import { isCommandError } from "./lib/types";

export default function App() {
  const [root, setRoot] = useState<string | null>(null);
  const [currentPath, setCurrentPath] = useState<string | null>(null);
  const [parentPath, setParentPath] = useState<string | null>(null);
  const [entries, setEntries] = useState<DirEntry[]>([]);
  const [errorCode, setErrorCode] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [selectedPath, setSelectedPath] = useState<string | null>(null);
  const [preview, setPreview] = useState<DirEntry | null>(null);
  const [thumbnails, setThumbnails] = useState<Record<string, string>>({});
  const generationRef = useRef(0);
  const loadIdRef = useRef(0);
  const requestedRef = useRef(new Set<string>());
  const tokenRef = useRef(0);
  const pathTokensRef = useRef(new Map<string, number>());

  const loadFolder = useCallback(async (path: string) => {
    const loadId = loadIdRef.current + 1;
    loadIdRef.current = loadId;
    setLoading(true);
    setErrorCode(null);
    setSelectedPath(null);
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
      setParentPath(listing.parent);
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
      setParentPath(null);
      setCurrentPath(path);
      setErrorCode(isCommandError(error) ? error.code : "io");
    } finally {
      if (isCurrentLoad(loadId, loadIdRef.current)) {
        setLoading(false);
      }
    }
  }, []);

  async function openFolder() {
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
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setPreview(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  if (!isTauriRuntime()) {
    return (
      <div className="welcome">
        <div className="welcome-card">
          <h1>フォルダブラウザ</h1>
          <p>この画面は macOS アプリとして起動してください。</p>
        </div>
      </div>
    );
  }

  if (!root || !currentPath) {
    return (
      <div className="welcome">
        <div className="welcome-card">
          <h1>フォルダブラウザ</h1>
          <p>
            既存のフォルダ構成はそのままに、画像と動画を閲覧します。ファイルの移動や変更は行いません。
          </p>
          <button className="btn btn-primary" onClick={() => void openFolder()}>
            フォルダを開く
          </button>
        </div>
      </div>
    );
  }

  const message = listingMessage(errorCode, !loading && entries.length === 0);

  return (
    <div className="app-shell">
      <Sidebar
        key={sidebarInstanceKey(root)}
        root={root}
        currentPath={currentPath}
        onOpen={(path) => void loadFolder(path)}
      />
      <section className="main">
        <header className="toolbar">
          <button className="btn btn-primary" onClick={() => void openFolder()}>
            フォルダを開く
          </button>
          <button
            className="btn"
            disabled={!parentPath}
            onClick={() => parentPath && void loadFolder(parentPath)}
          >
            上へ
          </button>
          <div style={{ minWidth: 0 }}>
            <h1>{folderTitle(currentPath)}</h1>
            <div className="path-label">{currentPath}</div>
          </div>
        </header>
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
          ) : (
            <FileGrid
              entries={entries}
              selectedPath={selectedPath}
              thumbnails={thumbnails}
              onSelect={(entry) => setSelectedPath(entry.path)}
              onOpen={openEntry}
              onVisibleEntries={requestVisibleThumbnails}
            />
          )}
        </div>
      </section>
      {preview && (
        <PreviewOverlay entry={preview} onClose={() => setPreview(null)} />
      )}
    </div>
  );
}
