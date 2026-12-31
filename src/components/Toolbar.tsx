import { breadcrumbs } from "../lib/paths";
import { THUMB_SIZE_MAX, THUMB_SIZE_MIN } from "../lib/layout";
import type { FolderFilter } from "../lib/filter";
import type { SortKey, SortState } from "../lib/sort";
import { Button } from "./Button";
import { SearchFilter } from "./SearchFilter";

type Props = {
  root: string;
  currentPath: string;
  thumbSize: number;
  sort: SortState;
  filter: FolderFilter;
  allTags: string[];
  matchCount: number;
  totalCount: number;
  onOpenFolder: () => void;
  onNavigate: (path: string) => void;
  onThumbSize: (size: number) => void;
  onSort: (key: SortKey) => void;
  onFilter: (next: FolderFilter) => void;
};

const SORT_OPTIONS: Array<{ key: SortKey; label: string }> = [
  { key: "name", label: "名前" },
  { key: "modified", label: "更新日時" },
  { key: "size", label: "サイズ" },
];

export function Toolbar({
  root,
  currentPath,
  thumbSize,
  sort,
  filter,
  allTags,
  matchCount,
  totalCount,
  onOpenFolder,
  onNavigate,
  onThumbSize,
  onSort,
  onFilter,
}: Props) {
  const crumbs = breadcrumbs(root, currentPath);

  return (
    <header className="toolbar" data-app-header data-tauri-drag-region>
      <Button variant="primary" onClick={onOpenFolder}>
        フォルダを開く
      </Button>
      <nav className="breadcrumbs" aria-label="パンくずリスト">
        {crumbs.map((crumb, index) => (
          <span key={crumb.path} className="breadcrumb-item">
            {index > 0 && <span className="breadcrumb-sep">/</span>}
            <button
              className={`breadcrumb-link ${index === crumbs.length - 1 ? "current" : ""}`}
              onClick={() => onNavigate(crumb.path)}
            >
              {crumb.name}
            </button>
          </span>
        ))}
      </nav>
      <SearchFilter
        filter={filter}
        allTags={allTags}
        matchCount={matchCount}
        totalCount={totalCount}
        onChange={onFilter}
      />
      <label className="toolbar-slider">
        <span>サイズ</span>
        <input
          type="range"
          min={THUMB_SIZE_MIN}
          max={THUMB_SIZE_MAX}
          value={thumbSize}
          onChange={(event) => onThumbSize(Number(event.currentTarget.value))}
        />
      </label>
      <div className="sort-group" role="group" aria-label="並び替え">
        {SORT_OPTIONS.map((option) => {
          const active = sort.key === option.key;
          return (
            <Button
              key={option.key}
              variant="normal"
              className={`btn-sort ${active ? "active" : ""}`}
              aria-pressed={active}
              onClick={() => onSort(option.key)}
            >
              {option.label}
              {active ? (sort.direction === "asc" ? " ↑" : " ↓") : ""}
            </Button>
          );
        })}
      </div>
    </header>
  );
}
