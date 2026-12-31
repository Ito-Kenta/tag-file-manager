/** @vitest-environment jsdom */
/// <reference types="node" />
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "./App";
import { PANE_STORAGE_KEY } from "./lib/panes";
import { installJsdomLayout } from "./test/jsdomLayout";

const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "index.css"), "utf8");

function pane(name: "sidebar" | "center" | "inspector"): HTMLElement {
  const node = document.querySelector(`[data-scroll-pane="${name}"]`);
  if (!(node instanceof HTMLElement)) {
    throw new Error(`missing scroll pane: ${name}`);
  }
  return node;
}

describe("app shell layout", () => {
  beforeEach(() => {
    installJsdomLayout();
    localStorage.clear();
    window.innerWidth = 1280;
  });

  afterEach(() => {
    cleanup();
  });

  it("keeps the header outside the center scroll pane", async () => {
    render(<App />);
    const header = document.querySelector("[data-app-header]");
    const center = await waitFor(() => pane("center"));
    expect(header).toBeTruthy();
    expect(header?.textContent).toContain("フォルダを開く");
    expect(screen.getByRole("button", { name: "無視パターン" })).toBeTruthy();
    expect(header?.querySelector("[aria-label='パンくずリスト']")).toBeTruthy();
    expect(header?.querySelector("input[type='range']")).toBeTruthy();
    expect(header?.querySelector("[aria-label='並び替え']")).toBeTruthy();
    expect(center.contains(header)).toBe(false);
    expect(header?.contains(center)).toBe(false);
  });

  it("lets each pane scroll without moving the others", async () => {
    render(<App />);
    const sidebar = pane("sidebar");
    const inspector = pane("inspector");
    const center = await waitFor(() => pane("center"));

    sidebar.scrollTop = 48;
    inspector.scrollTop = 32;
    center.scrollTop = 96;

    expect(sidebar.scrollTop).toBe(48);
    expect(inspector.scrollTop).toBe(32);
    expect(center.scrollTop).toBe(96);

    center.scrollTop = 180;
    expect(sidebar.scrollTop).toBe(48);
    expect(inspector.scrollTop).toBe(32);

    sidebar.scrollTop = 72;
    expect(center.scrollTop).toBe(180);
    expect(inspector.scrollTop).toBe(32);

    inspector.scrollTop = 20;
    expect(center.scrollTop).toBe(180);
    expect(sidebar.scrollTop).toBe(72);
  });

  it("prevents the window body from scrolling", () => {
    render(<App />);
    expect(css).toMatch(/html,\s*body,\s*#root\s*\{[^}]*overflow:\s*hidden;/s);
    expect(css).toMatch(/\.app-shell\s*\{[^}]*overflow:\s*hidden;/s);
    expect(css).toMatch(/\.pane-scroll\s*\{[^}]*overflow:\s*auto;/s);
    expect(css).toMatch(/\.grid-scroll\s*\{[^}]*overflow:\s*auto;/s);
    const shell = document.querySelector("[data-app-shell]");
    expect(shell).toBeTruthy();
    expect(pane("sidebar").classList.contains("pane-scroll")).toBe(true);
    expect(pane("inspector").classList.contains("pane-scroll")).toBe(true);
  });

  it("keeps the Overlay title bar drag region and leaves controls interactive", async () => {
    render(<App />);
    const header = document.querySelector("[data-app-header]");
    expect(header?.hasAttribute("data-tauri-drag-region")).toBe(true);
    expect(document.querySelector(".sidebar-title")?.hasAttribute("data-tauri-drag-region")).toBe(
      true,
    );
    expect(
      document.querySelector(".inspector-header")?.hasAttribute("data-tauri-drag-region"),
    ).toBe(true);

    const openButton = screen.getByRole("button", { name: "フォルダを開く" });
    const slider = document.querySelector(".toolbar-slider input");
    expect(openButton.hasAttribute("data-tauri-drag-region")).toBe(false);
    expect(slider?.hasAttribute("data-tauri-drag-region")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "名前 ↑" }));
    expect(screen.getByRole("button", { name: "名前 ↓" })).toBeTruthy();
  });

  it("resizes panes by dragging and saves the widths", async () => {
    render(<App />);
    const splitter = screen.getByRole("separator", { name: "サイドバーの幅" });
    const shell = document.querySelector("[data-app-shell]") as HTMLElement;
    expect(shell.style.gridTemplateColumns.startsWith("240px")).toBe(true);

    fireEvent.pointerDown(splitter, { clientX: 240, pointerId: 1, button: 0 });
    fireEvent.pointerMove(window, { clientX: 300, pointerId: 1 });
    fireEvent.pointerUp(window, { pointerId: 1 });

    await waitFor(() => {
      expect(shell.style.gridTemplateColumns.startsWith("300px")).toBe(true);
    });
    expect(localStorage.getItem(PANE_STORAGE_KEY)).toContain("300");
  });

  it("uses the three shared button variants", () => {
    render(<App />);
    expect(screen.getByRole("button", { name: "フォルダを開く" }).className).toContain(
      "btn-primary",
    );
    expect(screen.getByRole("button", { name: "名前 ↑" }).className).toContain("btn-normal");
    expect(screen.getByRole("button", { name: "折りたたむ" }).className).toContain("btn-icon");
  });
});
