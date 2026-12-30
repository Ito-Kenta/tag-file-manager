import type { FileKind } from "../lib/types";

type Props = {
  kind: FileKind;
  label: string;
};

export function FileIcon({ kind, label }: Props) {
  const title = kind === "folder" ? "フォルダ" : label;
  return (
    <svg
      className="file-icon"
      width="72"
      height="72"
      viewBox="0 0 56 56"
      role="img"
      aria-label={title}
    >
      {kind === "folder" ? (
        <>
          <path
            d="M8 16h14l4 5h22v23H8z"
            fill="var(--accent)"
            opacity="0.9"
          />
          <path d="M8 21h40v19H8z" fill="var(--folder-body)" />
        </>
      ) : (
        <>
          <rect
            x="12"
            y="8"
            width="32"
            height="40"
            rx="4"
            fill="var(--bg-elevated)"
            stroke="var(--border)"
          />
          {kind === "image" ? (
            <>
              <circle cx="22" cy="22" r="4" fill="var(--accent)" />
              <path d="M16 40l8-10 6 7 4-4 6 7H16z" fill="var(--accent)" />
            </>
          ) : kind === "video" ? (
            <path d="M24 20v16l14-8z" fill="var(--accent)" />
          ) : (
            <path
              d="M20 22h16M20 28h16M20 34h10"
              stroke="var(--fg-muted)"
              strokeWidth="2"
            />
          )}
        </>
      )}
    </svg>
  );
}
