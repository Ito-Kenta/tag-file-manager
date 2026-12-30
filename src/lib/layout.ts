export type Size = {
  width: number;
  height: number;
};

export type FittedRect = Size & {
  x: number;
  y: number;
};

export const GRID_PADDING = 16;
export const GRID_GAP = 12;
/// Padding, gaps, two-line name, kind label, and borders. Must stay >= 77px
/// so a wrapped filename cannot spill into the next virtualized row.
export const CARD_CHROME_HEIGHT = 80;
export const CARD_NAME_LINE_HEIGHT = 12 * 1.35;
export const CARD_NAME_LINES = 2;
export const CARD_KIND_HEIGHT = 16;
export const CARD_PADDING_Y = 16;
export const CARD_INNER_GAPS = 12;
export const CARD_BORDER_Y = 2;
export const THUMB_SIZE_MIN = 80;
export const THUMB_SIZE_MAX = 240;
export const THUMB_SIZE_DEFAULT = 128;
export const PREVIEW_BAR_HEIGHT = 48;
export const PREVIEW_CONTROLS_HEIGHT = 56;
export const PREVIEW_STAGE_PADDING_X = 24;
export const PREVIEW_STAGE_PADDING_Y = 16;

export function clampThumbSize(value: number): number {
  if (!Number.isFinite(value)) {
    return THUMB_SIZE_DEFAULT;
  }
  return Math.min(THUMB_SIZE_MAX, Math.max(THUMB_SIZE_MIN, Math.round(value)));
}

export function cardMinWidth(thumbSize: number): number {
  return clampThumbSize(thumbSize) + 24;
}

export function cardChromeHeight(): number {
  return (
    CARD_PADDING_Y +
    CARD_INNER_GAPS +
    CARD_NAME_LINE_HEIGHT * CARD_NAME_LINES +
    CARD_KIND_HEIGHT +
    CARD_BORDER_Y
  );
}

export function cardHeight(thumbSize: number): number {
  return clampThumbSize(thumbSize) + Math.max(CARD_CHROME_HEIGHT, Math.ceil(cardChromeHeight()));
}

export function gridColumnCount(viewportWidth: number, thumbSize: number): number {
  const inner = Math.max(0, viewportWidth - GRID_PADDING * 2);
  const min = cardMinWidth(thumbSize);
  return Math.max(1, Math.floor((inner + GRID_GAP) / (min + GRID_GAP)));
}

/** Fit media into a box while preserving aspect ratio and centering the result. */
export function fitContain(
  srcWidth: number,
  srcHeight: number,
  boxWidth: number,
  boxHeight: number,
): FittedRect {
  if (
    srcWidth <= 0 ||
    srcHeight <= 0 ||
    boxWidth <= 0 ||
    boxHeight <= 0 ||
    !Number.isFinite(srcWidth) ||
    !Number.isFinite(srcHeight) ||
    !Number.isFinite(boxWidth) ||
    !Number.isFinite(boxHeight)
  ) {
    return { x: 0, y: 0, width: 0, height: 0 };
  }
  const scale = Math.min(boxWidth / srcWidth, boxHeight / srcHeight);
  const width = srcWidth * scale;
  const height = srcHeight * scale;
  return {
    width,
    height,
    x: (boxWidth - width) / 2,
    y: (boxHeight - height) / 2,
  };
}

export function thumbnailFit(
  srcWidth: number,
  srcHeight: number,
  cellSize: number,
): FittedRect {
  return fitContain(srcWidth, srcHeight, cellSize, cellSize);
}

export type PreviewChrome = {
  topBar: number;
  bottomBar: number;
  paddingX: number;
  paddingY: number;
};

export function previewChrome(hasVideoControls: boolean): PreviewChrome {
  return {
    topBar: PREVIEW_BAR_HEIGHT,
    bottomBar: hasVideoControls ? PREVIEW_CONTROLS_HEIGHT : 0,
    paddingX: PREVIEW_STAGE_PADDING_X,
    paddingY: PREVIEW_STAGE_PADDING_Y,
  };
}

export function previewStageSize(
  windowWidth: number,
  windowHeight: number,
  chrome: PreviewChrome,
): Size {
  return {
    width: Math.max(0, windowWidth - chrome.paddingX * 2),
    height: Math.max(
      0,
      windowHeight - chrome.topBar - chrome.bottomBar - chrome.paddingY * 2,
    ),
  };
}

export function previewFit(
  srcWidth: number,
  srcHeight: number,
  windowWidth: number,
  windowHeight: number,
  hasVideoControls: boolean,
): FittedRect & { stage: Size } {
  const chrome = previewChrome(hasVideoControls);
  const stage = previewStageSize(windowWidth, windowHeight, chrome);
  const fitted = fitContain(srcWidth, srcHeight, stage.width, stage.height);
  return {
    ...fitted,
    x: fitted.x + chrome.paddingX,
    y: fitted.y + chrome.topBar + chrome.paddingY,
    stage,
  };
}

export function isCenteredInWindow(
  fitted: FittedRect,
  windowWidth: number,
  windowHeight: number,
  epsilon = 0.51,
): boolean {
  const cx = fitted.x + fitted.width / 2;
  const cy = fitted.y + fitted.height / 2;
  return (
    Math.abs(cx - windowWidth / 2) <= epsilon &&
    Math.abs(cy - windowHeight / 2) <= epsilon
  );
}
