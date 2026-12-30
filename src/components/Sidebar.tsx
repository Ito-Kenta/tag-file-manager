import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { FolderNode } from "../lib/types";
import { folderTitle, isTauriRuntime } from "../lib/paths";
import { DEMO_FOLDERS } from "../demo/library";

type Props = {
  root: string;
  currentPath: string;
  onOpen: (path: string) => void;
};

type TreeProps = {
  path: string;
  name: string;
  currentPath: string;
  onOpen: (path: string) => void;
  depth: number;
};

function FolderTreeNode({ path, name, currentPath, onOpen, depth }: TreeProps) {
  const [expanded, setExpanded] = useState(depth === 0);
  const [children, setChildren] = useState<FolderNode[] | null>(null);

  useEffect(() => {
    if (!expanded || children !== null) {
      return;
    }
    let cancelled = false;
    const load = isTauriRuntime()
      ? invoke<FolderNode[]>("list_folders", { path })
      : Promise.resolve(depth === 0 ? DEMO_FOLDERS : []);
    load
      .then((nodes) => {
        if (!cancelled) {
          setChildren(nodes);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setChildren([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [expanded, children, path, depth]);

  return (
    <div>
      <div className="tree-row">
        <button
          className="tree-toggle"
          onClick={() => setExpanded((value) => !value)}
          aria-label={expanded ? "折りたたむ" : "展開"}
        >
          {expanded ? "▾" : "▸"}
        </button>
        <button
          className={`tree-item ${currentPath === path ? "active" : ""}`}
          onClick={() => onOpen(path)}
        >
          {name}
        </button>
      </div>
      {expanded && children && (
        <div className="tree-children">
          {children.map((child) => (
            <FolderTreeNode
              key={child.path}
              path={child.path}
              name={child.name}
              currentPath={currentPath}
              onOpen={onOpen}
              depth={depth + 1}
            />
          ))}
        </div>
      )}
    </div>
  );
}

export function Sidebar({ root, currentPath, onOpen }: Props) {
  return (
    <aside className="sidebar">
      <div className="sidebar-title" data-tauri-drag-region>
        ライブラリ
      </div>
      <FolderTreeNode
        path={root}
        name={folderTitle(root)}
        currentPath={currentPath}
        onOpen={onOpen}
        depth={0}
      />
    </aside>
  );
}
