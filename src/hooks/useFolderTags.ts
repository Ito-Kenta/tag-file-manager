import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { tagsByPathFromRows } from "../lib/filter";
import {
  getTagsForPaths,
  listAllTags,
  METADATA_CHANGED_EVENT,
  subscribeDemoMetadataChanged,
} from "../lib/metadataApi";
import { isTauriRuntime } from "../lib/paths";
import type { DirEntry } from "../lib/types";

async function loadFolderTags(entries: DirEntry[]) {
  const paths = entries
    .filter((entry) => entry.kind !== "folder")
    .map((entry) => entry.path);
  const [rows, tags] = await Promise.all([getTagsForPaths(paths), listAllTags()]);
  return { tagsByPath: tagsByPathFromRows(rows), allTags: tags };
}

export function useFolderTags(entries: DirEntry[], enabled: boolean) {
  const [tagsByPath, setTagsByPath] = useState<Record<string, string[]>>({});
  const [allTags, setAllTags] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    if (!enabled) {
      return;
    }
    void loadFolderTags(entries).then((loaded) => {
      if (!cancelled) {
        setTagsByPath(loaded.tagsByPath);
        setAllTags(loaded.allTags);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [enabled, entries]);

  useEffect(() => {
    if (!enabled) {
      return;
    }
    const refresh = () => {
      void loadFolderTags(entries).then((loaded) => {
        setTagsByPath(loaded.tagsByPath);
        setAllTags(loaded.allTags);
      });
    };
    if (!isTauriRuntime()) {
      return subscribeDemoMetadataChanged(refresh);
    }
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void listen<string[]>(METADATA_CHANGED_EVENT, refresh).then((fn) => {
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
  }, [enabled, entries]);

  return { tagsByPath, allTags };
}
