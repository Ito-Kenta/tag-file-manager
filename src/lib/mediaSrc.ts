import { convertFileSrc } from "@tauri-apps/api/core";
import { isTauriRuntime } from "./paths";

export function mediaSrc(path: string, protocol?: "media"): string {
  if (
    path.startsWith("data:") ||
    path.startsWith("blob:") ||
    path.startsWith("http://") ||
    path.startsWith("https://")
  ) {
    return path;
  }
  if (!isTauriRuntime()) {
    return path;
  }
  return protocol ? convertFileSrc(path, protocol) : convertFileSrc(path);
}
