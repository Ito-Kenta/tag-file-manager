import type { DirEntry } from "./types";

export type SortKey = "name" | "modified" | "size";
export type SortDirection = "asc" | "desc";

export type SortState = {
  key: SortKey;
  direction: SortDirection;
};

export const DEFAULT_SORT: SortState = {
  key: "name",
  direction: "asc",
};

export function compareNames(a: string, b: string): number {
  const natural = a.localeCompare(b, "ja", {
    numeric: true,
    sensitivity: "base",
  });
  if (natural !== 0) {
    return natural;
  }
  return a.localeCompare(b, "ja");
}

function compareNullableNumber(
  a: number | null,
  b: number | null,
  direction: SortDirection,
): number {
  if (a === null && b === null) {
    return 0;
  }
  if (a === null) {
    return 1;
  }
  if (b === null) {
    return -1;
  }
  return direction === "asc" ? a - b : b - a;
}

export function sortEntries(
  entries: DirEntry[],
  sort: SortState = DEFAULT_SORT,
): DirEntry[] {
  const copy = [...entries];
  copy.sort((a, b) => {
    const aFolder = a.kind === "folder";
    const bFolder = b.kind === "folder";
    if (aFolder !== bFolder) {
      return aFolder ? -1 : 1;
    }
    let result: number;
    if (sort.key === "name") {
      result = compareNames(a.name, b.name);
      if (sort.direction === "desc") {
        result = -result;
      }
    } else if (sort.key === "size") {
      result = compareNullableNumber(
        a.identity.size,
        b.identity.size,
        sort.direction,
      );
    } else {
      result = compareNullableNumber(
        a.identity.modifiedMs,
        b.identity.modifiedMs,
        sort.direction,
      );
    }
    if (result !== 0) {
      return result;
    }
    return compareNames(a.name, b.name);
  });
  return copy;
}

export function nextSortState(current: SortState, key: SortKey): SortState {
  if (current.key === key) {
    return {
      key,
      direction: current.direction === "asc" ? "desc" : "asc",
    };
  }
  return {
    key,
    direction: key === "name" ? "asc" : "desc",
  };
}
