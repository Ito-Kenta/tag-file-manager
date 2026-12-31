/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { IgnoreSettingsDialog } from "./IgnoreSettingsDialog";

afterEach(() => {
  cleanup();
});

describe("IgnoreSettingsDialog", () => {
  it("does not close or save when Enter confirms IME composition", () => {
    const onClose = vi.fn();
    const onSaved = vi.fn();
    render(<IgnoreSettingsDialog onClose={onClose} onSaved={onSaved} />);

    const textarea = screen.getByLabelText("無視パターン");
    fireEvent.compositionStart(textarea);
    fireEvent.keyDown(textarea, { key: "Enter", isComposing: true });
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape", isComposing: true });
    fireEvent.submit(textarea.closest("form") as HTMLFormElement);

    expect(onClose).not.toHaveBeenCalled();
    expect(onSaved).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog")).toBeTruthy();
  });

  it("saves patterns from the textarea", async () => {
    const onClose = vi.fn();
    const onSaved = vi.fn();
    render(<IgnoreSettingsDialog onClose={onClose} onSaved={onSaved} />);

    fireEvent.change(screen.getByLabelText("無視パターン"), {
      target: { value: "*.tmp\n!keep.tmp\n" },
    });
    fireEvent.click(screen.getByRole("button", { name: "保存" }));

    expect(onSaved).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
