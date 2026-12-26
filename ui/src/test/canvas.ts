// jsdom に無い、プレビューのペインが使うブラウザ機能の代わり (描画はしない)

import { vi } from "vitest";

/** ペインを左上 (0, 0)・400×300 の大きさにする。後始末は `vi.restoreAllMocks` と `vi.unstubAllGlobals` */
export function stubPaneEnvironment(): void {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    "OffscreenCanvas",
    class {
      getContext() {
        return { drawImage: () => {}, getImageData: () => ({ data: [255, 0, 0, 255] }) };
      }
    },
  );
  const colorScheme = new EventTarget();
  vi.stubGlobal("matchMedia", () => colorScheme);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 400, 300));
  HTMLElement.prototype.setPointerCapture = () => {};
}
