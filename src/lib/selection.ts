export type ClickModifiers = {
  metaKey: boolean;
  shiftKey: boolean;
};

export type SelectionState = {
  paths: string[];
  anchor: string | null;
};

export function emptySelection(): SelectionState {
  return { paths: [], anchor: null };
}

export function isMetaClick(event: { metaKey: boolean; ctrlKey?: boolean }): boolean {
  return event.metaKey || Boolean(event.ctrlKey);
}

export function uniquePaths(paths: Iterable<string>): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const path of paths) {
    if (!seen.has(path)) {
      seen.add(path);
      out.push(path);
    }
  }
  return out;
}

export function selectionSet(state: SelectionState): Set<string> {
  return new Set(state.paths);
}

export function primarySelectedPath(state: SelectionState): string | null {
  return state.paths.length === 1 ? (state.paths[0] ?? null) : null;
}

export function rangePaths(ordered: string[], from: string, to: string): string[] {
  const start = ordered.indexOf(from);
  const end = ordered.indexOf(to);
  if (start < 0 || end < 0) {
    return [to];
  }
  const [left, right] = start < end ? [start, end] : [end, start];
  return ordered.slice(left, right + 1);
}

export function applyItemClick(
  state: SelectionState,
  path: string,
  modifiers: ClickModifiers,
  orderedVisible: string[],
): SelectionState {
  if (modifiers.shiftKey) {
    const anchor = state.anchor ?? path;
    return {
      paths: uniquePaths(rangePaths(orderedVisible, anchor, path)),
      anchor,
    };
  }
  if (modifiers.metaKey) {
    const selected = new Set(state.paths);
    if (selected.has(path)) {
      selected.delete(path);
    } else {
      selected.add(path);
    }
    const visible = new Set(orderedVisible);
    return {
      paths: [
        ...orderedVisible.filter((item) => selected.has(item)),
        ...state.paths.filter((item) => selected.has(item) && !visible.has(item)),
      ],
      anchor: path,
    };
  }
  return { paths: [path], anchor: path };
}

export function selectAllVisible(orderedVisible: string[]): SelectionState {
  return {
    paths: uniquePaths(orderedVisible),
    anchor: orderedVisible[0] ?? null,
  };
}

export function keepSelectionAfterReload(
  state: SelectionState,
  entryPaths: Iterable<string>,
): SelectionState {
  const listed = entryPaths instanceof Set ? entryPaths : new Set(entryPaths);
  const paths = state.paths.filter((path) => listed.has(path));
  const anchor = state.anchor && listed.has(state.anchor) ? state.anchor : (paths[0] ?? null);
  return { paths, anchor };
}

export function isTypingTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return (
    tag === "INPUT" ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    target.isContentEditable
  );
}
