/** @vitest-environment jsdom */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SearchFilter } from "./SearchFilter";

describe("SearchFilter", () => {
  afterEach(() => {
    cleanup();
  });

  it("picks a tag suggestion and shows the active match count", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(
      <SearchFilter
        filter={{ query: "", tags: [] }}
        allTags={["旅行", "仕事"]}
        matchCount={12}
        totalCount={12}
        onChange={onChange}
      />,
    );
    await user.type(screen.getByLabelText("ファイル名またはタグで絞り込み"), "旅");
    expect(onChange).toHaveBeenCalled();
    rerender(
      <SearchFilter
        filter={{ query: "旅", tags: [] }}
        allTags={["旅行", "仕事"]}
        matchCount={12}
        totalCount={12}
        onChange={onChange}
      />,
    );
    await user.click(screen.getByRole("option", { name: "旅行" }));
    expect(onChange).toHaveBeenCalledWith({ query: "", tags: ["旅行"] });
    rerender(
      <SearchFilter
        filter={{ query: "", tags: ["旅行"] }}
        allTags={["旅行", "仕事"]}
        matchCount={3}
        totalCount={12}
        onChange={onChange}
      />,
    );
    expect(screen.getByRole("status").textContent).toContain("フィルタ中: 3 / 12 件");
    await user.click(screen.getByRole("button", { name: "クリア" }));
    expect(onChange).toHaveBeenCalledWith({ query: "", tags: [] });
  });

  it("does not confirm a tag while IME composition is active", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <SearchFilter
        filter={{ query: "旅", tags: [] }}
        allTags={["旅行"]}
        matchCount={4}
        totalCount={10}
        onChange={onChange}
      />,
    );
    const input = screen.getByLabelText("ファイル名またはタグで絞り込み");
    await user.click(input);
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(onChange).not.toHaveBeenCalledWith({ query: "", tags: ["旅行"] });
  });
});
