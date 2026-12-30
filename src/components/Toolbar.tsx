import { breadcrumbs } from "../lib/paths";
import { THUMB_SIZE_MAX, THUMB_SIZE_MIN } from "../lib/layout";
import type { SortKey, SortState } from "../lib/sort";

type Props = {
  root: string;
  currentPath: string;
  thumbSize: number;
  sort: SortState;
  onOpenFolder: () => void;
  onNavigate: (path: string) => void;
  onThumbSize: (size: number) => void;
  onSort: (key: SortKey) => void;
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
  onOpenFolder,
  onNavigate,
  onThumbSize,
  onSort,
}: Props) {
  const crumbs = breadcrumbs(root, currentPath);

  return (
    <header className="toolbar" data-tauri-drag-region>
      <button className="btn btn-primary" onClick={onOpenFolder}>
        フォルダを開く
      </button>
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
            <button
              key={option.key}
              className={`btn btn-sort ${active ? "active" : ""}`}
              onClick={() => onSort(option.key)}
            >
              {option.label}
              {active ? (sort.direction === "asc" ? " ↑" : " ↓") : ""}
            </button>
          );
        })}
      </div>
    </header>
  );
}
