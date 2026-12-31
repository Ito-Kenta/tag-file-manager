/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "./App";
import { resetDemoMetadataForTests } from "./lib/metadataApi";
import { installJsdomLayout } from "./test/jsdomLayout";

function cardByName(name: string): HTMLButtonElement {
  const card = screen.getByText(name).closest("button");
  if (!(card instanceof HTMLButtonElement)) {
    throw new Error(`missing card: ${name}`);
  }
  return card;
}

describe("folder search and multi-select", () => {
  beforeEach(() => {
    installJsdomLayout();
    resetDemoMetadataForTests();
    localStorage.clear();
    window.innerWidth = 1280;
  });

  afterEach(() => {
    cleanup();
  });

  it("filters the current folder by filename and AND tags, then restores the list", async () => {
    const user = userEvent.setup();
    render(<App />);
    const search = await screen.findByLabelText("ファイル名またはタグで絞り込み");
    await waitFor(() => {
      expect(document.querySelectorAll(".card").length).toBeGreaterThan(0);
    });
    await user.type(search, "square");
    await waitFor(() => {
      expect(screen.getByRole("status").textContent).toContain("フィルタ中:");
      expect(screen.getByText("square.png")).toBeTruthy();
      expect(screen.queryByText("portrait.jpg")).toBeNull();
    });
    await user.clear(search);
    await user.type(search, "旅");
    await user.click(await screen.findByRole("option", { name: "旅行" }));
    await waitFor(() => {
      expect(screen.getByText("square.png")).toBeTruthy();
      expect(screen.getByText("landscape.jpg")).toBeTruthy();
      expect(screen.queryByText("notes.txt")).toBeNull();
    });
    await user.click(screen.getByRole("button", { name: "クリア" }));
    await waitFor(() => {
      expect(screen.queryByRole("status")).toBeNull();
      expect(document.querySelectorAll(".card").length).toBeGreaterThan(0);
    });
  });

  it("supports Cmd click, Shift click, Cmd+A, and Esc", async () => {
    const user = userEvent.setup();
    render(<App />);
    const search = await screen.findByLabelText("ファイル名またはタグで絞り込み");
    await user.type(search, ".jpg");
    await waitFor(() => {
      expect(screen.getByText("landscape.jpg")).toBeTruthy();
      expect(screen.getByText("portrait.jpg")).toBeTruthy();
    });
    fireEvent.click(cardByName("landscape.jpg"));
    fireEvent.click(cardByName("portrait.jpg"), { metaKey: true });
    expect(await screen.findByText("2 件選択中")).toBeTruthy();
    fireEvent.click(cardByName("landscape.jpg"), { shiftKey: true });
    expect(screen.getByText(/件選択中/)).toBeTruthy();
    fireEvent.keyDown(window, { key: "a", metaKey: true });
    expect(await screen.findByText(/件選択中/)).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => {
      expect(screen.getByText("項目を選択すると詳細を表示します。")).toBeTruthy();
    });
  });
});
