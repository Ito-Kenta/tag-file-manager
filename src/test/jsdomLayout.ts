export class TestResizeObserver {
  private readonly callback: ResizeObserverCallback;

  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
  }

  observe(target: Element) {
    const width = (target as HTMLElement).clientWidth || 800;
    const height = (target as HTMLElement).clientHeight || 600;
    this.callback(
      [
        {
          target,
          contentRect: {
            width,
            height,
            top: 0,
            left: 0,
            bottom: height,
            right: width,
            x: 0,
            y: 0,
            toJSON() {
              return {};
            },
          },
        } as ResizeObserverEntry,
      ],
      this as unknown as ResizeObserver,
    );
  }

  unobserve() {}

  disconnect() {}
}

export function installJsdomLayout() {
  globalThis.ResizeObserver = TestResizeObserver as unknown as typeof ResizeObserver;

  for (const [prop, value] of [
    ["clientHeight", 600],
    ["offsetHeight", 600],
    ["clientWidth", 800],
    ["offsetWidth", 800],
    ["scrollHeight", 4000],
    ["scrollWidth", 800],
  ] as const) {
    Object.defineProperty(HTMLElement.prototype, prop, {
      configurable: true,
      get() {
        return value;
      },
    });
  }

  HTMLElement.prototype.setPointerCapture = function setPointerCapture() {};
  HTMLElement.prototype.releasePointerCapture = function releasePointerCapture() {};
  HTMLElement.prototype.hasPointerCapture = function hasPointerCapture() {
    return false;
  };
}
