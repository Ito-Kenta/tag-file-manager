import { useEffect, useRef, useState } from "react";
import type { DirEntry } from "../lib/types";
import { mediaSrc } from "../lib/mediaSrc";
import { Button } from "./Button";

type Props = {
  entry: DirEntry;
  src?: string;
  onClose: () => void;
};

export function PreviewOverlay({ entry, src, onClose }: Props) {
  const videoRef = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [duration, setDuration] = useState(0);
  const [current, setCurrent] = useState(0);
  const [videoError, setVideoError] = useState(false);
  const mediaUrl = src ?? mediaSrc(entry.path, "media");
  const showVideoControls = entry.kind === "video" && !videoError;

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
        <Button variant="normal" onClick={onClose}>
          閉じる
        </Button>
        <strong>{entry.name}</strong>
      </div>
      <div className="preview-stage">
        {entry.kind === "image" ? (
          <img className="preview-media" src={mediaUrl} alt={entry.name} />
        ) : videoError ? (
          <div className="preview-error">
            この動画は再生できません。H.264 または HEVC の MP4 / MOV
            のみ再生できます。ほかのファイルの閲覧はそのまま続けられます。
          </div>
        ) : src ? (
          <img className="preview-media" src={src} alt={entry.name} />
        ) : (
          <video
            ref={videoRef}
            className="preview-media"
            src={mediaUrl}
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
      {showVideoControls && (
        <div className="preview-controls">
          <Button variant="normal" onClick={togglePlay}>
            {playing ? "一時停止" : "再生"}
          </Button>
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
