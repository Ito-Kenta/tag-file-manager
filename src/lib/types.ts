export type FileKind = "folder" | "image" | "video" | "other";

export type FileIdentity = {
  size: number;
  modifiedMs: number | null;
  inode: number | null;
};

export type DirEntry = {
  name: string;
  path: string;
  kind: FileKind;
  extension: string | null;
  identity: FileIdentity;
  hidden: boolean;
  dataless: boolean;
  thumbnailEligible: boolean;
  previewable: boolean;
};

export type ListDirectoryResponse = {
  path: string;
  parent: string | null;
  entries: DirEntry[];
};

export type FolderNode = {
  name: string;
  path: string;
};

export type ThumbnailStatus =
  | "ready"
  | "unavailable"
  | "skippedDataless"
  | "cancelled";

export type ThumbnailResponse = {
  status: ThumbnailStatus;
  cachePath: string | null;
};

export type CommandError = {
  code: string;
  message: string;
};

export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    "message" in value
  );
}
