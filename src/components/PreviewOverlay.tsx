import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import type { DirEntry } from "../lib/types";

type Props = {
  entry: DirEntry;
  onClose: () => void;
};

export function PreviewOverlay({ entry, onClose }: Props) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [duration, setDuration] = useState(0);
  const [current, setCurrent] = useState(0);
  const [videoError, setVideoError] = useState(false);
  const src = convertFileSrc(entry.path, "media");

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
      }
      if (event.key === " " && entry.kind === "video") {
        event.preventDefault();
        const video = videoRef.current;
        if (!video) {
          return;
        }
        if (video.paused) {
          void video.play();
        } else {
          video.pause();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [entry.kind, onClose]);

  function togglePlay() {
    const video = videoRef.current;
    if (!video) {
      return;
    }
    if (video.paused) {
      void video.play();
    } else {
      video.pause();
    }
  }

  return (
    <div className="preview" role="dialog" aria-modal="true">
      <div className="preview-bar">
        <button className="btn" onClick={onClose}>
          閉じる
        </button>
        <strong>{entry.name}</strong>
      </div>
      <div className="preview-stage">
        {entry.kind === "image" ? (
          <img src={src} alt={entry.name} />
        ) : videoError ? (
          <div className="preview-error">
            この動画は再生できません。H.264 または HEVC の MP4 / MOV
            のみ再生できます。ほかのファイルの閲覧はそのまま続けられます。
          </div>
        ) : (
          <video
            ref={videoRef}
            src={src}
            preload="metadata"
            onPlay={() => setPlaying(true)}
            onPause={() => setPlaying(false)}
            onLoadedMetadata={(event) =>
              setDuration(event.currentTarget.duration || 0)
            }
            onTimeUpdate={(event) => setCurrent(event.currentTarget.currentTime)}
            onError={() => setVideoError(true)}
          />
        )}
      </div>
      {entry.kind === "video" && !videoError && (
        <div className="preview-controls">
          <button className="btn" onClick={togglePlay}>
            {playing ? "一時停止" : "再生"}
          </button>
          <input
            className="seek"
            type="range"
            min={0}
            max={duration || 0}
            step={0.1}
            value={current}
            onChange={(event) => {
              const next = Number(event.currentTarget.value);
              if (videoRef.current) {
                videoRef.current.currentTime = next;
              }
              setCurrent(next);
            }}
          />
        </div>
      )}
    </div>
  );
}
