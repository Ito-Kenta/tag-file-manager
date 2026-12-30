import { formatBytes, formatModified, formatResolution } from "../lib/format";
import { kindLabel } from "../lib/fileKind";
import type { DirEntry } from "../lib/types";

type Props = {
  entry: DirEntry | null;
  resolution: { width: number; height: number } | null;
};

export function Inspector({ entry, resolution }: Props) {
  return (
    <aside className="inspector">
      <h2>情報</h2>
      {!entry ? (
        <p className="inspector-empty">項目を選択すると詳細を表示します。</p>
      ) : (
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
      )}
    </aside>
  );
}
