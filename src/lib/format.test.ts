import { describe, expect, it } from "vitest";
import { formatBytes, formatResolution } from "./format";
import { breadcrumbs } from "./paths";

describe("inspector formatting", () => {
  it("formats sizes and resolution", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatResolution(1080, 1920)).toBe("1080 × 1920");
    expect(formatResolution(null, 10)).toBe("—");
  });
});

describe("breadcrumbs", () => {
  it("builds crumbs from the selected root", () => {
    expect(breadcrumbs("/Photos", "/Photos/2024/trip")).toEqual([
      { name: "Photos", path: "/Photos" },
      { name: "2024", path: "/Photos/2024" },
      { name: "trip", path: "/Photos/2024/trip" },
    ]);
  });
});
