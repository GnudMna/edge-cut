import { describe, expect, it } from "vitest";

import type { TrimView } from "../types";
import { canPanContent, contentBounds, insideImage, previewPixel, toRgba } from "./pane";

const trimOf = (x: number, y: number, w: number, h: number): TrimView => ({
  rect: { x, y, w, h },
  crop: { x: 0, y: 0, w, h },
  previewFill: [0, 0, 0, 0],
  fill: [0, 0, 0, 0],
});

describe("contentBounds", () => {
  it("トリミング前は元画像の範囲を返すこと", () => {
    expect(contentBounds("range", 100, 50, null)).toEqual({ x: 0, y: 0, w: 100, h: 50 });
    expect(contentBounds("result", 100, 50, null)).toEqual({ x: 0, y: 0, w: 100, h: 50 });
  });

  it("トリミング後のペインはトリミング範囲を返すこと", () => {
    expect(contentBounds("result", 100, 50, trimOf(10, 5, 30, 20))).toEqual({ x: 10, y: 5, w: 30, h: 20 });
  });

  it("元画像のペインは範囲内なら元画像のままにすること", () => {
    expect(contentBounds("range", 100, 50, trimOf(10, 5, 30, 20))).toEqual({ x: 0, y: 0, w: 100, h: 50 });
  });

  it("範囲外へ広げた余白を含めること", () => {
    expect(contentBounds("range", 100, 50, trimOf(-10, -5, 130, 70))).toEqual({ x: -10, y: -5, w: 130, h: 70 });
  });
});

describe("canPanContent", () => {
  const bounds = { x: 0, y: 0, w: 100, h: 100 };

  it("内容がペインからはみ出すときだけパンできること", () => {
    expect(canPanContent(bounds, 1, { w: 200, h: 200, dpr: 1 })).toBe(false);
    expect(canPanContent(bounds, 4, { w: 200, h: 200, dpr: 1 })).toBe(true);
  });

  it("物理 px を CSS px へ換算して比べること", () => {
    // 100 px × 倍率 2 = 物理 200 px。dpr 2 なら CSS 100 px で、幅 150 のペインに収まる
    expect(canPanContent(bounds, 2, { w: 150, h: 150, dpr: 2 })).toBe(false);
  });

  it("端数の誤差の範囲 (0.5 px) は無視すること", () => {
    expect(canPanContent(bounds, 1, { w: 99.6, h: 100, dpr: 1 })).toBe(false);
    expect(canPanContent(bounds, 1, { w: 99.4, h: 100, dpr: 1 })).toBe(true);
  });
});

describe("insideImage", () => {
  it("画像内の座標だけを true にすること", () => {
    expect(insideImage(0, 0, 10, 10)).toBe(true);
    expect(insideImage(9, 9, 10, 10)).toBe(true);
    expect(insideImage(10, 0, 10, 10)).toBe(false);
    expect(insideImage(0, -1, 10, 10)).toBe(false);
  });
});

describe("previewPixel", () => {
  it("縮小済みプレビュー上の位置へ換算して切り捨てること", () => {
    expect(previewPixel(100, 50, { width: 200, height: 100 }, { width: 100, height: 50 })).toEqual([50, 25]);
    expect(previewPixel(199, 99, { width: 200, height: 100 }, { width: 100, height: 50 })).toEqual([99, 49]);
  });
});

describe("toRgba", () => {
  it("欠けた要素を 0 にすること", () => {
    expect(toRgba([1, 2, 3, 4])).toEqual([1, 2, 3, 4]);
    expect(toRgba([1, 2])).toEqual([1, 2, 0, 0]);
  });
});
