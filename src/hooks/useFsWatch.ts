import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  emptyReloadThrottle,
  folderNeedsReload,
  FS_WATCH_EVENT,
  markReloadFired,
  nextWatchGeneration,
  noteReloadEvent,
  pendingSelectionForBatch,
  shouldIgnoreWatchGeneration,
  type FsWatchBatch,
} from "../lib/fsWatch";
import { isTauriRuntime } from "../lib/paths";

type Options = {
  enabled: boolean;
  root: string | null;
  currentPath: string | null;
  selectedPath: string | null;
  onReload: (nextSelectedPath: string | null) => void;
};

export function useFsWatch({
  enabled,
  root,
  currentPath,
  selectedPath,
  onReload,
}: Options) {
  const rootRef = useRef(root);
  const currentPathRef = useRef(currentPath);
  const selectedPathRef = useRef(selectedPath);
  const onReloadRef = useRef(onReload);
  const generationRef = useRef(0);
  const throttleRef = useRef(emptyReloadThrottle());
  const timerRef = useRef<number | null>(null);
  const pendingSelectionRef = useRef<string | null>(null);

  useEffect(() => {
    rootRef.current = root;
    currentPathRef.current = currentPath;
    selectedPathRef.current = selectedPath;
    onReloadRef.current = onReload;
  }, [root, currentPath, selectedPath, onReload]);

  useEffect(() => {
    if (!enabled || !isTauriRuntime()) {
      return;
    }

    let cancelled = false;
    let unlisten: (() => void) | undefined;

    const clearTimer = () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };

    const fireReload = () => {
      timerRef.current = null;
      throttleRef.current = markReloadFired();
      const nextSelected = pendingSelectionRef.current;
      pendingSelectionRef.current = null;
      onReloadRef.current(nextSelected);
    };

    const scheduleReload = (nextSelected: string | null) => {
      pendingSelectionRef.current = nextSelected;
      const planned = noteReloadEvent(throttleRef.current, Date.now());
      throttleRef.current = planned.state;
      clearTimer();
      timerRef.current = window.setTimeout(fireReload, planned.delayMs);
    };

    void listen<FsWatchBatch>(FS_WATCH_EVENT, (event) => {
      const batch = event.payload;
      if (shouldIgnoreWatchGeneration(batch.generation, generationRef.current)) {
        return;
      }
      generationRef.current = nextWatchGeneration(
        batch.generation,
        generationRef.current,
      );
      if (rootRef.current && batch.root !== rootRef.current) {
        return;
      }
      const folder = currentPathRef.current;
      if (!folder || !folderNeedsReload(folder, batch)) {
        return;
      }
      scheduleReload(
        pendingSelectionForBatch(
          pendingSelectionRef.current,
          selectedPathRef.current,
          batch,
        ),
      );
    }).then((fn) => {
      if (cancelled) {
        fn();
        return;
      }
      unlisten = fn;
    });

    return () => {
      cancelled = true;
      clearTimer();
      throttleRef.current = markReloadFired();
      pendingSelectionRef.current = null;
      unlisten?.();
    };
  }, [enabled, root]);
}
