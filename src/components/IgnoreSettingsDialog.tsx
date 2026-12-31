import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { DEFAULT_IGNORE_PATTERNS } from "../lib/ignorePatterns";
import { isTauriRuntime } from "../lib/paths";
import { Button } from "./Button";

type Props = {
  onClose: () => void;
  onSaved: () => void;
};

function patternsFromText(text: string): string[] {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}

function isImeKey(event: KeyboardEvent | globalThis.KeyboardEvent): boolean {
  if ("nativeEvent" in event) {
    return event.nativeEvent.isComposing || event.keyCode === 229;
  }
  return event.isComposing || event.keyCode === 229;
}

export function IgnoreSettingsDialog({ onClose, onSaved }: Props) {
  const [text, setText] = useState(DEFAULT_IGNORE_PATTERNS.join("\n"));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const composingRef = useRef(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    if (!isTauriRuntime()) {
      return;
    }
    let cancelled = false;
    void invoke<string[]>("get_ignore_patterns")
      .then((patterns) => {
        if (!cancelled) {
          setText(patterns.join("\n"));
        }
      })
      .catch(() => {
        if (!cancelled) {
          setError("無視パターンを読み込めません");
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    textareaRef.current?.focus();
  }, []);

  function closeIfIdle(event?: KeyboardEvent | globalThis.KeyboardEvent) {
    if (event && (isImeKey(event) || composingRef.current)) {
      return;
    }
    onClose();
  }

  async function save(event?: FormEvent) {
    event?.preventDefault();
    if (composingRef.current || saving) {
      return;
    }
    setSaving(true);
    setError(null);
    const patterns = patternsFromText(text);
    try {
      if (isTauriRuntime()) {
        await invoke("set_ignore_patterns", { patterns });
      }
      onSaved();
      onClose();
    } catch {
      setError("無視パターンを保存できません");
    } finally {
      setSaving(false);
    }
  }

  function onDialogKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (isImeKey(event) || composingRef.current) {
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      closeIfIdle(event);
    }
  }

  return (
    <div className="settings-overlay" role="presentation" onKeyDown={onDialogKeyDown}>
      <div
        className="settings-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="ignore-settings-title"
      >
        <h2 id="ignore-settings-title">無視するファイル</h2>
        <p className="settings-help">
          1行に1パターン。.gitignore と同じ書き方です（*、**、末尾の /、否定の !）。
        </p>
        <form onSubmit={(event) => void save(event)}>
          <textarea
            ref={textareaRef}
            className="settings-patterns"
            value={text}
            spellCheck={false}
            aria-label="無視パターン"
            onChange={(event) => setText(event.currentTarget.value)}
            onCompositionStart={() => {
              composingRef.current = true;
            }}
            onCompositionEnd={() => {
              composingRef.current = false;
            }}
            onKeyDown={(event) => {
              if (isImeKey(event) || composingRef.current) {
                event.stopPropagation();
              }
            }}
          />
          {error && <p className="settings-error">{error}</p>}
          <div className="settings-actions">
            <Button variant="normal" onClick={() => closeIfIdle()}>
              キャンセル
            </Button>
            <Button variant="primary" type="submit" disabled={saving}>
              保存
            </Button>
          </div>
        </form>
      </div>
    </div>
  );
}
