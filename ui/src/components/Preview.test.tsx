// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { stubPaneEnvironment } from "../test/canvas";
import { IMAGE, captureCommands, snapshot } from "../test/helpers";
import type { PreviewMode, Snapshot } from "../types";
import { Preview } from "./Preview";

let commands: () => unknown[];
/** URL ごとの応答を、テストが指定した順で返すための解決関数 */
let responses: Map<string, () => void>;
/** 作成した `ImageBitmap` の解放の記録 (取得した順ではなく作成した順) */
let bitmaps: { close: ReturnType<typeof vi.fn> }[];

beforeEach(() => {
  commands = captureCommands();
  responses = new Map();
  bitmaps = [];
  stubPaneEnvironment();
  vi.stubGlobal(
    "fetch",
    (url: string) =>
      new Promise((resolve) => {
        responses.set(url, () =>
          resolve({ ok: true, headers: new Headers({ "X-Width": "1", "X-Height": "1" }), arrayBuffer: () => Promise.resolve(new ArrayBuffer(4)) }),
        );
      }),
  );
  vi.stubGlobal("ImageData", class {});
  vi.stubGlobal("createImageBitmap", () => {
    const bitmap = { width: 1, height: 1, close: vi.fn() };
    bitmaps.push(bitmap);
    return Promise.resolve(bitmap);
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function opened(id: number, previewMode: PreviewMode = "Range", picking = false): Snapshot {
  const s = snapshot();
  return {
    ...s,
    prefs: { ...s.prefs, previewMode },
    background: { ...s.background, picking },
    image: { ...IMAGE, preview: { id, width: 1, height: 1 } },
  };
}

/** 指定した番号のプレビュー画像の応答を返し、`ImageBitmap` になるまで待つ */
const respond = (id: number) =>
  act(async () => {
    responses.get(`/preview/${id}`)?.();
    await new Promise((resolve) => setTimeout(resolve));
  });

const zoomText = () => screen.getByTitle("ペインに収まる倍率に戻す").textContent;

describe("Preview", () => {
  it("画像が無ければ、開く操作を案内する", () => {
    render(<Preview s={snapshot()} />);
    fireEvent.click(screen.getByRole("button", { name: "画像を開く" }));
    fireEvent.click(screen.getByRole("button", { name: "クリップボードから貼り付け" }));
    expect(commands()).toEqual([{ type: "openImage" }, { type: "paste" }]);
  });

  it("スポイト中に結果の表示なら、範囲の表示へ切り替える", () => {
    render(<Preview s={opened(1, "Result", true)} />);
    expect(commands()).toEqual([{ type: "setPreviewMode", mode: "Range" }]);
  });

  it("別の画像を開くと倍率を戻す", () => {
    const view = render(<Preview s={opened(1)} />);
    fireEvent.click(screen.getByRole("button", { name: "拡大" }));
    expect(zoomText()).toBe("120%");
    view.rerender(<Preview s={opened(2)} />);
    expect(zoomText()).toBe("100%");
  });

  it("画像の差し替えと画面の破棄で、前の ImageBitmap を解放する", async () => {
    const view = render(<Preview s={opened(1)} />);
    await respond(1);
    view.rerender(<Preview s={opened(2)} />);
    // 次の画像を取得するまでは前の画像を残す
    expect(bitmaps[0]?.close).not.toHaveBeenCalled();
    await respond(2);
    expect(bitmaps[0]?.close).toHaveBeenCalledOnce();
    view.unmount();
    expect(bitmaps[1]?.close).toHaveBeenCalledOnce();
  });

  it("差し替え後に届いた古い画像は使わない", async () => {
    const view = render(<Preview s={opened(1)} />);
    view.rerender(<Preview s={opened(2)} />);
    await respond(1);
    expect(bitmaps).toHaveLength(0);
  });
});
