import { useEffect, useMemo, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { formatBytes, formatModified, formatResolution } from "../lib/format";
import { kindLabel } from "../lib/fileKind";
import { commonTags, unionTags } from "../lib/filter";
import {
  addTag,
  bulkAddTags,
  bulkRemoveTags,
  draftFromMetadata,
  filterTagSuggestions,
  getFileMetadata,
  getTagsForPaths,
  isHttpUrl,
  listAllTags,
  mergeReloadedDraft,
  METADATA_CHANGED_EVENT,
  metadataErrorMessage,
  NOTES_AUTOSAVE_MS,
  openSourceUrl,
  payloadIncludesPath,
  removeTag,
  saveFileMetadataMergingTags,
  subscribeDemoMetadataChanged,
  toggleRating,
  type MetadataDraft,
} from "../lib/metadataApi";
import { isTauriRuntime } from "../lib/paths";
import type { DirEntry } from "../lib/types";

type Props = {
  entry: DirEntry | null;
  selectedEntries?: DirEntry[];
  resolution: { width: number; height: number } | null;
};

const EMPTY_DRAFT: MetadataDraft = {
  tags: [],
  notes: "",
  rating: null,
  sourceUrl: "",
};

export function Inspector({ entry, selectedEntries, resolution }: Props) {
  const selection = selectedEntries ?? (entry ? [entry] : []);
  const bulk = selection.length >= 2;
  const editablePath = !bulk && entry && entry.kind !== "folder" ? entry.path : null;

  return (
    <aside className="inspector">
      <div className="inspector-header pane-header" data-tauri-drag-region>
        <h2>情報</h2>
      </div>
      <div className="pane-scroll inspector-scroll" data-scroll-pane="inspector">
        {bulk ? (
          <BulkTagEditor
            key={selection.map((item) => item.path).join("\0")}
            entries={selection}
          />
        ) : !entry ? (
          <p className="inspector-empty">項目を選択すると詳細を表示します。</p>
        ) : (
          <>
            <dl className="inspector-list">
              <div>
                <dt>ファイル名</dt>
                <dd>{entry.name}</dd>
              </div>
              <div>
                <dt>サイズ</dt>
                <dd>{entry.kind === "folder" ? "—" : formatBytes(entry.identity.size)}</dd>
              </div>
              <div>
                <dt>種類</dt>
                <dd>{kindLabel(entry.kind, entry.extension)}</dd>
              </div>
              <div>
                <dt>更新日時</dt>
                <dd>{formatModified(entry.identity.modifiedMs)}</dd>
              </div>
              <div>
                <dt>解像度</dt>
                <dd>
                  {entry.kind === "image" || entry.kind === "video"
                    ? formatResolution(resolution?.width, resolution?.height)
                    : "—"}
                </dd>
              </div>
            </dl>
            {editablePath ? <MetadataEditor key={editablePath} path={editablePath} /> : null}
          </>
        )}
      </div>
    </aside>
  );
}

function BulkTagEditor({ entries }: { entries: DirEntry[] }) {
  const filePaths = entries
    .filter((entry) => entry.kind !== "folder")
    .map((entry) => entry.path);
  const [tagsByPath, setTagsByPath] = useState<Record<string, string[]>>({});
  const [allTags, setAllTags] = useState<string[]>([]);
  const [tagInput, setTagInput] = useState("");
  const [activeSuggestion, setActiveSuggestion] = useState(-1);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const aliveRef = useRef(true);
  const tagInputRef = useRef(tagInput);
  const pathKey = filePaths.join("\0");

  const sharedTags = useMemo(() => commonTags(filePaths, tagsByPath), [filePaths, tagsByPath]);
  const presentTags = useMemo(() => unionTags(filePaths, tagsByPath), [filePaths, tagsByPath]);
  const suggestions = useMemo(
    () => filterTagSuggestions(allTags, sharedTags, tagInput),
    [allTags, sharedTags, tagInput],
  );

  async function reload(preserveInput: boolean) {
    try {
      const [rows, tags] = await Promise.all([getTagsForPaths(filePaths), listAllTags()]);
      if (!aliveRef.current) {
        return;
      }
      const next: Record<string, string[]> = {};
      for (const row of rows) {
        next[row.path] = row.tags;
      }
      setTagsByPath(next);
      setAllTags(tags);
      setError(null);
      if (!preserveInput) {
        setTagInput("");
        tagInputRef.current = "";
        setActiveSuggestion(-1);
      }
    } catch (cause) {
      if (aliveRef.current) {
        setError(metadataErrorMessage(cause));
      }
    } finally {
      if (aliveRef.current) {
        setLoading(false);
      }
    }
  }

  useEffect(() => {
    aliveRef.current = true;
    let cancelled = false;
    void Promise.all([getTagsForPaths(filePaths), listAllTags()])
      .then(([rows, tags]) => {
        if (cancelled) {
          return;
        }
        const next: Record<string, string[]> = {};
        for (const row of rows) {
          next[row.path] = row.tags;
        }
        setTagsByPath(next);
        setAllTags(tags);
        setError(null);
        setTagInput("");
        tagInputRef.current = "";
        setActiveSuggestion(-1);
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setError(metadataErrorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
      aliveRef.current = false;
    };
    // Reload when the selected file set changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pathKey]);

  useEffect(() => {
    const onChange = (paths: string[]) => {
      if (filePaths.some((path) => paths.includes(path))) {
        void reload(true);
      }
    };
    if (!isTauriRuntime()) {
      return subscribeDemoMetadataChanged(onChange);
    }
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void listen<string[]>(METADATA_CHANGED_EVENT, (event) => {
      onChange(event.payload);
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pathKey]);

  async function addBulkTag(raw: string) {
    const tag = raw.trim();
    setTagInput("");
    tagInputRef.current = "";
    setActiveSuggestion(-1);
    if (!tag || filePaths.length === 0) {
      return;
    }
    try {
      await bulkAddTags(filePaths, [tag]);
      await reload(true);
    } catch (cause) {
      if (aliveRef.current) {
        setError(metadataErrorMessage(cause));
      }
    }
  }

  async function removeBulkTag(tag: string) {
    if (filePaths.length === 0) {
      return;
    }
    try {
      await bulkRemoveTags(filePaths, [tag]);
      await reload(true);
    } catch (cause) {
      if (aliveRef.current) {
        setError(metadataErrorMessage(cause));
      }
    }
  }

  return (
    <div className="inspector-bulk">
      <p className="inspector-bulk-count">{entries.length} 件選択中</p>
      {loading ? <p className="inspector-status">メタ情報を読み込み中…</p> : null}
      {error ? (
        <p className="inspector-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="inspector-field">
        <label htmlFor="inspector-bulk-tags">タグ</label>
        <div className="tag-editor">
          {presentTags.map((tag) => (
            <span className={`tag-chip${sharedTags.includes(tag) ? "" : " partial"}`} key={tag}>
              {tag}
              <button
                type="button"
                className="btn btn-icon tag-remove"
                aria-label={`${tag}を削除`}
                disabled={loading}
                onClick={() => void removeBulkTag(tag)}
              >
                ×
              </button>
            </span>
          ))}
          <input
            id="inspector-bulk-tags"
            value={tagInput}
            placeholder="タグを追加"
            autoComplete="off"
            disabled={loading || filePaths.length === 0}
            onChange={(event) => {
              tagInputRef.current = event.target.value;
              setTagInput(event.target.value);
              setActiveSuggestion(-1);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) {
                return;
              }
              if (event.key === "Enter") {
                event.preventDefault();
                const chosen =
                  activeSuggestion >= 0 && suggestions[activeSuggestion]
                    ? suggestions[activeSuggestion]
                    : tagInput;
                void addBulkTag(chosen);
              } else if (event.key === "ArrowDown" && suggestions.length > 0) {
                event.preventDefault();
                setActiveSuggestion((current) =>
                  current < 0 ? 0 : (current + 1) % suggestions.length,
                );
              } else if (event.key === "ArrowUp" && suggestions.length > 0) {
                event.preventDefault();
                setActiveSuggestion((current) =>
                  current <= 0 ? suggestions.length - 1 : current - 1,
                );
              }
            }}
          />
        </div>
        {tagInput.trim() && suggestions.length > 0 ? (
          <ul className="tag-suggestions" role="listbox">
            {suggestions.map((tag, index) => (
              <li key={tag}>
                <button
                  type="button"
                  role="option"
                  aria-selected={index === activeSuggestion}
                  className={`btn btn-normal${index === activeSuggestion ? " active" : ""}`}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => void addBulkTag(tag)}
                >
                  {tag}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
    </div>
  );
}

function MetadataEditor({ path }: { path: string }) {
  const [draft, setDraft] = useState<MetadataDraft>(EMPTY_DRAFT);
  const [saved, setSaved] = useState<MetadataDraft>(EMPTY_DRAFT);
  const [allTags, setAllTags] = useState<string[]>([]);
  const [tagInput, setTagInput] = useState("");
  const [activeSuggestion, setActiveSuggestion] = useState(-1);
  const [error, setError] = useState<string | null>(null);
  const [urlError, setUrlError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [ready, setReady] = useState(false);
  const draftRef = useRef(draft);
  const savedRef = useRef(saved);
  const aliveRef = useRef(true);
  const readyRef = useRef(false);
  const committedSourceUrlRef = useRef("");
  const urlCommitGenerationRef = useRef(0);
  const saveChain = useRef(Promise.resolve());
  const persistRef = useRef<(next: MetadataDraft, sourceUrl?: string) => Promise<void>>(
    async () => undefined,
  );
  const reloadRef = useRef<() => Promise<void>>(async () => undefined);

  const suggestions = useMemo(
    () => filterTagSuggestions(allTags, draft.tags, tagInput),
    [allTags, draft.tags, tagInput],
  );
  const fieldsDisabled = loading || !ready;

  function rememberDraft(next: MetadataDraft) {
    draftRef.current = next;
    setDraft(next);
  }

  function rememberSaved(next: MetadataDraft) {
    savedRef.current = next;
    setSaved(next);
  }

  function rememberCommittedSourceUrl(next: string) {
    committedSourceUrlRef.current = next;
  }

  function rememberTagInput(next: string) {
    setTagInput(next);
  }

  async function reload(preserveEdits: boolean) {
    try {
      const [metadata, tags] = await Promise.all([
        getFileMetadata(path),
        listAllTags(),
      ]);
      if (!aliveRef.current) {
        return;
      }
      const incoming = draftFromMetadata(metadata);
      if (preserveEdits && readyRef.current) {
        const urlUnchanged =
          draftRef.current.sourceUrl === savedRef.current.sourceUrl &&
          committedSourceUrlRef.current === savedRef.current.sourceUrl;
        rememberDraft(mergeReloadedDraft(draftRef.current, savedRef.current, incoming));
        if (urlUnchanged) {
          rememberCommittedSourceUrl(incoming.sourceUrl);
        }
      } else {
        rememberDraft(incoming);
        rememberCommittedSourceUrl(incoming.sourceUrl);
        rememberTagInput("");
        setActiveSuggestion(-1);
        setUrlError(null);
      }
      rememberSaved(incoming);
      setAllTags(tags);
      setError(null);
      readyRef.current = true;
      setReady(true);
    } catch (cause) {
      if (aliveRef.current) {
        setError(metadataErrorMessage(cause));
      }
    } finally {
      if (aliveRef.current) {
        setLoading(false);
      }
    }
  }

  function persist(next: MetadataDraft, sourceUrl?: string) {
    if (!readyRef.current) {
      return Promise.resolve();
    }
    const urlCommit = sourceUrl !== undefined;
    let generation = urlCommitGenerationRef.current;
    if (urlCommit) {
      generation = urlCommitGenerationRef.current + 1;
      urlCommitGenerationRef.current = generation;
      rememberCommittedSourceUrl(sourceUrl);
    }
    saveChain.current = saveChain.current
      .catch(() => undefined)
      .then(async () => {
        const payload = {
          ...draftRef.current,
          tags: next.tags,
          notes: next.notes,
          rating: next.rating,
          sourceUrl: committedSourceUrlRef.current,
        };
        try {
          const stored = await saveFileMetadataMergingTags(
            path,
            payload,
            savedRef.current.tags,
          );
          if (!aliveRef.current) {
            return;
          }
          rememberSaved(draftFromMetadata(stored));
          setAllTags(await listAllTags());
          setError(null);
        } catch (cause) {
          if (
            urlCommit &&
            generation === urlCommitGenerationRef.current
          ) {
            rememberCommittedSourceUrl(savedRef.current.sourceUrl);
          }
          if (aliveRef.current) {
            setError(metadataErrorMessage(cause));
          }
        }
      });
    return saveChain.current;
  }

  useEffect(() => {
    persistRef.current = persist;
    reloadRef.current = () => reload(true);
  });

  function updateDraft(patch: Partial<MetadataDraft>, saveNow: boolean) {
    if (!readyRef.current) {
      return;
    }
    const next = { ...draftRef.current, ...patch };
    rememberDraft(next);
    if (saveNow) {
      void persist(next);
    }
  }

  useEffect(() => {
    aliveRef.current = true;
    readyRef.current = false;
    let cancelled = false;
    void Promise.all([getFileMetadata(path), listAllTags()])
      .then(([metadata, tags]) => {
        if (cancelled) {
          return;
        }
        const next = draftFromMetadata(metadata);
        rememberDraft(next);
        rememberSaved(next);
        rememberCommittedSourceUrl(next.sourceUrl);
        setAllTags(tags);
        setError(null);
        setUrlError(null);
        rememberTagInput("");
        setActiveSuggestion(-1);
        readyRef.current = true;
        setReady(true);
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setError(metadataErrorMessage(cause));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false);
        }
      });
    return () => {
      cancelled = true;
      aliveRef.current = false;
      if (
        readyRef.current &&
        draftRef.current.notes !== savedRef.current.notes
      ) {
        void persistRef.current(draftRef.current);
      }
    };
  }, [path]);

  useEffect(() => {
    if (!ready || draft.notes === saved.notes) {
      return;
    }
    const timer = window.setTimeout(() => {
      void persistRef.current({ ...draftRef.current, notes: draft.notes });
    }, NOTES_AUTOSAVE_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [draft.notes, ready, saved.notes]);

  useEffect(() => {
    const onChange = (payload: unknown) => {
      if (payloadIncludesPath(payload, path)) {
        void reloadRef.current();
      }
    };
    if (!isTauriRuntime()) {
      return subscribeDemoMetadataChanged((paths) => onChange(paths));
    }
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void listen<string[]>(METADATA_CHANGED_EVENT, (event) => {
      onChange(event.payload);
    }).then((fn) => {
      if (cancelled) {
        fn();
      } else {
        unlisten = fn;
      }
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [path]);

  function commitTag(raw: string) {
    const nextTags = addTag(draftRef.current.tags, raw);
    rememberTagInput("");
    setActiveSuggestion(-1);
    if (nextTags !== draftRef.current.tags) {
      updateDraft({ tags: nextTags }, true);
    }
  }

  function deleteTag(tag: string) {
    updateDraft({ tags: removeTag(draftRef.current.tags, tag) }, true);
  }

  async function commitUrl() {
    if (!readyRef.current) {
      return;
    }
    const value = draftRef.current.sourceUrl.trim();
    if (!value) {
      setUrlError(null);
      if (savedRef.current.sourceUrl || committedSourceUrlRef.current) {
        const next = { ...draftRef.current, sourceUrl: "" };
        rememberDraft(next);
        void persist(next, "");
      }
      return;
    }
    if (!isHttpUrl(value)) {
      setUrlError("参照元URLは http または https のみ保存できます。");
      return;
    }
    setUrlError(null);
    if (value !== committedSourceUrlRef.current) {
      const next = { ...draftRef.current, sourceUrl: value };
      rememberDraft(next);
      void persist(next, value);
    }
  }

  return (
    <form
      className="inspector-editor"
      onSubmit={(event) => {
        event.preventDefault();
      }}
    >
      {loading ? <p className="inspector-status">メタ情報を読み込み中…</p> : null}
      {error ? (
        <p className="inspector-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="inspector-field">
        <label htmlFor="inspector-tags">タグ</label>
        <div className="tag-editor">
          {draft.tags.map((tag) => (
            <span className="tag-chip" key={tag}>
              {tag}
              <button
                type="button"
                className="btn btn-icon tag-remove"
                aria-label={`${tag}を削除`}
                disabled={fieldsDisabled}
                onClick={() => deleteTag(tag)}
              >
                ×
              </button>
            </span>
          ))}
          <input
            id="inspector-tags"
            value={tagInput}
            placeholder="タグを追加"
            autoComplete="off"
            disabled={fieldsDisabled}
            onChange={(event) => {
              rememberTagInput(event.target.value);
              setActiveSuggestion(-1);
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) {
                return;
              }
              if (event.key === "Enter") {
                event.preventDefault();
                const chosen =
                  activeSuggestion >= 0 && suggestions[activeSuggestion]
                    ? suggestions[activeSuggestion]
                    : tagInput;
                commitTag(chosen);
              } else if (event.key === "Backspace" && tagInput === "") {
                const last = draftRef.current.tags[draftRef.current.tags.length - 1];
                if (last) {
                  event.preventDefault();
                  deleteTag(last);
                }
              } else if (event.key === "ArrowDown" && suggestions.length > 0) {
                event.preventDefault();
                setActiveSuggestion((current) =>
                  current < 0 ? 0 : (current + 1) % suggestions.length,
                );
              } else if (event.key === "ArrowUp" && suggestions.length > 0) {
                event.preventDefault();
                setActiveSuggestion((current) =>
                  current <= 0 ? suggestions.length - 1 : current - 1,
                );
              }
            }}
          />
        </div>
        {tagInput.trim() && suggestions.length > 0 ? (
          <ul className="tag-suggestions" role="listbox">
            {suggestions.map((tag, index) => (
              <li key={tag}>
                <button
                  type="button"
                  role="option"
                  aria-selected={index === activeSuggestion}
                  className={`btn btn-normal${index === activeSuggestion ? " active" : ""}`}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => commitTag(tag)}
                >
                  {tag}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
      <div className="inspector-field">
        <span id="inspector-rating-label">評価</span>
        <div
          className="rating-stars"
          role="radiogroup"
          aria-labelledby="inspector-rating-label"
        >
          {[1, 2, 3, 4, 5].map((value) => {
            const filled = (draft.rating ?? 0) >= value;
            return (
              <button
                key={value}
                type="button"
                className={filled ? "btn btn-icon star filled" : "btn btn-icon star"}
                aria-label={`${value}つ星`}
                aria-pressed={filled}
                disabled={fieldsDisabled}
                onClick={() =>
                  updateDraft({ rating: toggleRating(draftRef.current.rating, value) }, true)
                }
              >
                ★
              </button>
            );
          })}
        </div>
      </div>
      <div className="inspector-field">
        <label htmlFor="inspector-notes">ノート</label>
        <textarea
          id="inspector-notes"
          rows={5}
          value={draft.notes}
          disabled={fieldsDisabled}
          onChange={(event) => updateDraft({ notes: event.target.value }, false)}
        />
      </div>
      <div className="inspector-field">
        <label htmlFor="inspector-url">参照元URL</label>
        <div className="url-row">
          <input
            id="inspector-url"
            value={draft.sourceUrl}
            placeholder="https://"
            disabled={fieldsDisabled}
            onChange={(event) => {
              setUrlError(null);
              updateDraft({ sourceUrl: event.target.value }, false);
            }}
            onBlur={() => {
              void commitUrl();
            }}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing) {
                return;
              }
              if (event.key === "Enter") {
                event.preventDefault();
                void commitUrl();
              }
            }}
          />
          {isHttpUrl(draft.sourceUrl) ? (
            <button
              type="button"
              className="btn btn-normal url-open"
              disabled={fieldsDisabled}
              onClick={() => {
                void openSourceUrl(draft.sourceUrl).catch((cause) => {
                  setError(metadataErrorMessage(cause));
                });
              }}
            >
              開く
            </button>
          ) : null}
        </div>
        {urlError ? (
          <p className="inspector-error" role="alert">
            {urlError}
          </p>
        ) : isHttpUrl(saved.sourceUrl ?? "") ? (
          <button
            type="button"
            className="btn btn-normal url-link"
            onClick={() => {
              void openSourceUrl(saved.sourceUrl ?? "").catch((cause) => {
                setError(metadataErrorMessage(cause));
              });
            }}
          >
            {saved.sourceUrl}
          </button>
        ) : null}
      </div>
    </form>
  );
}
