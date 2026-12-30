import { describe, expect, it } from "vitest";
import {
  CARD_CHROME_HEIGHT,
  cardChromeHeight,
  cardHeight,
  fitContain,
  gridColumnCount,
  previewFit,
  previewStageSize,
  previewChrome,
  thumbnailFit,
} from "./layout";

describe("thumbnail contain layout", () => {
  it("keeps portrait media fully inside a square cell and centered", () => {
    const fitted = thumbnailFit(200, 400, 120);
    expect(fitted.height).toBe(120);
    expect(fitted.width).toBe(60);
    expect(fitted.x).toBe(30);
    expect(fitted.y).toBe(0);
  });

  it("keeps landscape media fully inside a square cell and centered", () => {
    const fitted = thumbnailFit(400, 200, 120);
    expect(fitted.width).toBe(120);
    expect(fitted.height).toBe(60);
    expect(fitted.x).toBe(0);
    expect(fitted.y).toBe(30);
  });

  it("keeps square media filling the cell", () => {
    const fitted = thumbnailFit(512, 512, 128);
    expect(fitted).toEqual({ x: 0, y: 0, width: 128, height: 128 });
  });

  it("fits extreme 1:5 and 5:1 ratios without cropping", () => {
    const tall = thumbnailFit(100, 500, 100);
    expect(tall.width).toBe(20);
    expect(tall.height).toBe(100);
    expect(tall.x).toBe(40);
    expect(tall.y).toBe(0);

    const wide = thumbnailFit(500, 100, 100);
    expect(wide.width).toBe(100);
    expect(wide.height).toBe(20);
    expect(wide.x).toBe(0);
    expect(wide.y).toBe(40);
  });
});

describe("preview contain layout", () => {
  it("centers a large portrait image in the window stage", () => {
    const fitted = previewFit(1000, 2000, 800, 600, false);
    const chrome = previewChrome(false);
    const stage = previewStageSize(800, 600, chrome);
    expect(fitted.width).toBeLessThanOrEqual(stage.width);
    expect(fitted.height).toBeLessThanOrEqual(stage.height);
    expect(fitted.width / fitted.height).toBeCloseTo(0.5);
    expect(fitted.x).toBeCloseTo((800 - fitted.width) / 2);
    expect(fitted.y).toBeCloseTo(chrome.topBar + chrome.paddingY);
    expect(fitted.height).toBe(stage.height);
  });

  it("centers a large landscape image and stays inside the window", () => {
    const fitted = previewFit(4000, 1000, 800, 600, false);
    expect(fitted.width).toBeLessThanOrEqual(800);
    expect(fitted.height).toBeLessThan(600);
    expect(fitted.x).toBeCloseTo((800 - fitted.width) / 2);
    expect(fitted.y + fitted.height).toBeLessThanOrEqual(600);
  });

  it("keeps portrait video and playback controls inside the window", () => {
    const fitted = previewFit(1080, 1920, 900, 640, true);
    const chrome = previewChrome(true);
    expect(fitted.y).toBeGreaterThanOrEqual(chrome.topBar);
    expect(fitted.y + fitted.height).toBeLessThanOrEqual(
      640 - chrome.bottomBar,
    );
    expect(fitted.x).toBeGreaterThanOrEqual(0);
    expect(fitted.x + fitted.width).toBeLessThanOrEqual(900);
    expect(fitted.width / fitted.height).toBeCloseTo(1080 / 1920);
  });

  it("recenters after the window is resized", () => {
    const first = previewFit(300, 900, 1000, 700, false);
    const second = previewFit(300, 900, 640, 480, false);
    expect(second.x).toBeCloseTo((640 - second.width) / 2);
    expect(second.width).toBeLessThan(first.width);
    expect(second.height).toBeLessThanOrEqual(
      previewStageSize(640, 480, previewChrome(false)).height,
    );
  });

  it("fits extreme preview ratios without overflowing", () => {
    const tall = previewFit(100, 500, 800, 600, false);
    const wide = previewFit(500, 100, 800, 600, true);
    expect(tall.height / tall.width).toBeCloseTo(5);
    expect(wide.width / wide.height).toBeCloseTo(5);
    expect(tall.x).toBeCloseTo((800 - tall.width) / 2);
    expect(wide.x).toBeCloseTo((800 - wide.width) / 2);
  });
});

describe("grid metrics", () => {
  it("changes column count with thumbnail size", () => {
    expect(gridColumnCount(800, 80)).toBeGreaterThan(gridColumnCount(800, 200));
    expect(cardHeight(160)).toBeGreaterThan(cardHeight(80));
  });

  it("reserves enough chrome for a two-line filename", () => {
    expect(cardChromeHeight()).toBeGreaterThanOrEqual(77);
    expect(cardHeight(128)).toBeGreaterThanOrEqual(128 + 77);
    expect(cardHeight(128)).toBe(128 + Math.max(CARD_CHROME_HEIGHT, Math.ceil(cardChromeHeight())));
  });

  it("returns a zero box for invalid sizes", () => {
    expect(fitContain(0, 10, 100, 100)).toEqual({
      x: 0,
      y: 0,
      width: 0,
      height: 0,
    });
  });
});
