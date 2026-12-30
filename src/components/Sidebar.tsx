import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { FolderNode } from "../lib/types";
import { folderTitle } from "../lib/paths";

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
    invoke<FolderNode[]>("list_folders", { path })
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
  }, [expanded, children, path]);

  return (
    <div>
      <div className="flex items-center">
        <button
          className="btn"
          style={{ padding: "2px 6px", marginRight: 2 }}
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
