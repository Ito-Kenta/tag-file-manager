import { useMemo, useState } from "react";
import { addFilterTag, isFilterActive, removeFilterTag, type FolderFilter } from "../lib/filter";
import { filterTagSuggestions } from "../lib/metadataApi";
import { Button } from "./Button";

type Props = {
  filter: FolderFilter;
  allTags: string[];
  matchCount: number;
  totalCount: number;
  onChange: (next: FolderFilter) => void;
};

export function SearchFilter({
  filter,
  allTags,
  matchCount,
  totalCount,
  onChange,
}: Props) {
  const [activeSuggestion, setActiveSuggestion] = useState(-1);
  const suggestions = useMemo(
    () => filterTagSuggestions(allTags, filter.tags, filter.query),
    [allTags, filter.tags, filter.query],
  );
  const active = isFilterActive(filter);

  function pickTag(tag: string) {
    onChange({
      query: "",
      tags: addFilterTag(filter.tags, tag),
    });
    setActiveSuggestion(-1);
  }

  return (
    <div className="search-filter">
      <div className="search-filter-row">
        <input
          type="search"
          className="search-filter-input"
          value={filter.query}
          placeholder="ファイル名またはタグ"
          aria-label="ファイル名またはタグで絞り込み"
          autoComplete="off"
          onChange={(event) => {
            onChange({ ...filter, query: event.target.value });
            setActiveSuggestion(-1);
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) {
              return;
            }
            if (event.key === "Enter") {
              event.preventDefault();
              const chosen =
                activeSuggestion >= 0 ? suggestions[activeSuggestion] : undefined;
              if (chosen) {
                pickTag(chosen);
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
            } else if (event.key === "Escape") {
              if (filter.query) {
                event.preventDefault();
                onChange({ ...filter, query: "" });
              }
            }
          }}
        />
        {active ? (
          <Button
            variant="normal"
            onClick={() => onChange({ query: "", tags: [] })}
          >
            クリア
          </Button>
        ) : null}
      </div>
      {filter.tags.length > 0 ? (
        <div className="search-filter-tags">
          {filter.tags.map((tag) => (
            <span className="tag-chip" key={tag}>
              {tag}
              <button
                type="button"
                className="btn btn-icon tag-remove"
                aria-label={`${tag}の絞り込みを解除`}
                onClick={() =>
                  onChange({ ...filter, tags: removeFilterTag(filter.tags, tag) })
                }
              >
                ×
              </button>
            </span>
          ))}
        </div>
      ) : null}
      {filter.query.trim() && suggestions.length > 0 ? (
        <ul className="tag-suggestions search-filter-suggestions" role="listbox">
          {suggestions.map((tag, index) => (
            <li key={tag}>
              <button
                type="button"
                role="option"
                aria-selected={index === activeSuggestion}
                className={`btn btn-normal${index === activeSuggestion ? " active" : ""}`}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => pickTag(tag)}
              >
                {tag}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      {active ? (
        <p className="search-filter-status" role="status">
          フィルタ中: {matchCount} / {totalCount} 件
        </p>
      ) : null}
    </div>
  );
}
