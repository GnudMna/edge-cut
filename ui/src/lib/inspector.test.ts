import { describe, expect, it } from "vitest";

import {
  changeTone,
  findAspectPreset,
  marginPatch,
  panelWidthFromDrag,
  qualityControls,
  toggleSidePatch,
  withChannel,
} from "./inspector";

describe("panelWidthFromDrag", () => {
  it("左へ動かすほど広くなること", () => {
    expect(panelWidthFromDrag(340, 500, 450, [260, 640])).toBe(390);
    expect(panelWidthFromDrag(340, 500, 550, [260, 640])).toBe(290);
  });

  it("範囲内に収め整数にすること", () => {
    expect(panelWidthFromDrag(340, 500, 0, [260, 640])).toBe(640);
    expect(panelWidthFromDrag(340, 500, 900, [260, 640])).toBe(260);
    expect(panelWidthFromDrag(340, 500.4, 450, [260, 640])).toBe(390);
  });
});

describe("changeTone", () => {
  it("増減に応じた配色を返すこと", () => {
    expect(changeTone(-1)).toBe("good");
    expect(changeTone(1)).toBe("warn");
    expect(changeTone(0)).toBe("neutral");
  });
});

describe("findAspectPreset", () => {
  it("一致するプリセットを返し、無ければ undefined を返すこと", () => {
    expect(findAspectPreset(16, 9)).toEqual([16, 9]);
    expect(findAspectPreset(9, 16)).toEqual([9, 16]);
    expect(findAspectPreset(5, 7)).toBeUndefined();
  });
});

describe("パッチの組み立て", () => {
  const sides = { top: true, right: true, bottom: false, left: true };

  it("除去する辺を 1 辺だけ反転すること", () => {
    expect(toggleSidePatch(sides, "bottom")).toEqual({ sides: { ...sides, bottom: true } });
    expect(toggleSidePatch(sides, "top")).toEqual({ sides: { ...sides, top: false } });
  });

  it("余白を 1 辺だけ変え、元の値を書き換えないこと", () => {
    const margins = { top: 1, right: 2, bottom: 3, left: 4 };
    expect(marginPatch(margins, "left", 9)).toEqual({ margins: { top: 1, right: 2, bottom: 3, left: 9 } });
    expect(margins.left).toBe(4);
  });
});

describe("qualityControls", () => {
  it("出力形式ごとに品質スライダーを出し分けること", () => {
    expect(qualityControls("Jpeg")).toEqual({ png: false, jpeg: true, webp: false, gif: false });
    expect(qualityControls("Webp")).toEqual({ png: false, jpeg: false, webp: true, gif: false });
    expect(qualityControls("Original")).toEqual({ png: true, jpeg: true, webp: true, gif: true });
    expect(qualityControls("Gif")).toEqual({ png: false, jpeg: false, webp: false, gif: true });
    expect(qualityControls("Png")).toEqual({ png: true, jpeg: false, webp: false, gif: false });
  });
});

describe("withChannel", () => {
  it("指定したチャンネルだけ差し替え、元の色を書き換えないこと", () => {
    const c: [number, number, number, number] = [1, 2, 3, 4];
    expect(withChannel(c, 3, 200)).toEqual([1, 2, 3, 200]);
    expect(c).toEqual([1, 2, 3, 4]);
  });
});
