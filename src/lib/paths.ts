export function folderTitle(path: string): string {
  const parts = path.split(/[/\\]/).filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export type Breadcrumb = {
  name: string;
  path: string;
};

export function breadcrumbs(root: string, current: string): Breadcrumb[] {
  const normalize = (value: string) =>
    value.replace(/\\/g, "/").replace(/\/+$/, "");
  const rootNorm = normalize(root);
  const currentNorm = normalize(current);
  const rootName = folderTitle(rootNorm);
  if (currentNorm === rootNorm || !currentNorm.startsWith(`${rootNorm}/`)) {
    return [{ name: rootName, path: root }];
  }
  const rest = currentNorm.slice(rootNorm.length).split("/").filter(Boolean);
  const crumbs: Breadcrumb[] = [{ name: rootName, path: root }];
  let walked = rootNorm;
  for (const part of rest) {
    walked = `${walked}/${part}`;
    crumbs.push({ name: part, path: walked });
  }
  return crumbs;
}
