import { describe, expect, it } from "vitest";

import type { Prefs } from "../types";
import {
  areaChangePercent,
  baseName,
  cssColor,
  formatBytes,
  formatChange,
  outputSummary,
  parseHex,
  rgbHex,
  trimDetailSummary,
} from "./format";

describe("areaChangePercent", () => {
  it("面積の比率を四捨五入して増減にすること", () => {
    expect(areaChangePercent([100, 100], [44, 44])).toBe(-81);
    expect(areaChangePercent([100, 100], [110, 110])).toBe(21);
    expect(areaChangePercent([100, 100], [100, 100])).toBe(0);
  });

  it("元画像の面積が 0 のときは null を返すこと", () => {
    expect(areaChangePercent([0, 10], [1, 1])).toBeNull();
  });
});

describe("formatChange", () => {
  it("符号を付けて表示すること", () => {
    expect(formatChange(-81)).toBe("−81%");
    expect(formatChange(21)).toBe("+21%");
    expect(formatChange(0)).toBe("±0%");
  });
});

describe("formatBytes", () => {
  it("単位を切り替えること", () => {
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
    expect(formatBytes(5 * 1024 * 1024)).toBe("5.0 MB");
  });
});

describe("hex", () => {
  it("RGB を往復できること", () => {
    expect(rgbHex([255, 0, 16, 200])).toBe("#ff0010");
    expect(parseHex("#ff0010", 200)).toEqual([255, 0, 16, 200]);
    expect(parseHex("ff001080", 255)).toEqual([255, 0, 16, 128]);
  });

  it("全角は半角として解釈すること", () => {
    expect(parseHex("＃ＦＦ００１０", 200)).toEqual([255, 0, 16, 200]);
  });

  it("解釈できない文字列は null を返すこと", () => {
    expect(parseHex("#ggg", 255)).toBeNull();
    expect(parseHex("#12345", 255)).toBeNull();
  });
});

describe("cssColor", () => {
  it("アルファを 0〜1 にして rgba 表記にすること", () => {
    expect(cssColor([10, 20, 30, 255])).toBe("rgba(10, 20, 30, 1.000)");
    expect(cssColor([0, 0, 0, 0])).toBe("rgba(0, 0, 0, 0.000)");
  });
});

describe("baseName", () => {
  it("区切り文字の種類によらずファイル名を返すこと", () => {
    expect(baseName("C:\\a\\b\\pic.png")).toBe("pic.png");
    expect(baseName("a/b/pic.png")).toBe("pic.png");
    expect(baseName("pic.png")).toBe("pic.png");
  });
});

describe("trimDetailSummary / outputSummary", () => {
  const prefs = {
    ignorePixels: 0,
    sides: { top: true, right: true, bottom: true, left: true },
    aspectEnabled: false,
    aspectW: 16,
    aspectH: 9,
    outputFormat: "Png",
    autoSave: false,
  } as unknown as Prefs;

  it("既定のままなら詳細設定の要約は空にすること", () => {
    expect(trimDetailSummary(prefs)).toBe("");
  });

  it("既定から変えた項目だけを並べること", () => {
    const changed = { ...prefs, ignorePixels: 3, sides: { ...prefs.sides, left: false }, aspectEnabled: true };
    expect(trimDetailSummary(changed)).toBe("ノイズ 3 px · 一部の辺を維持 · 16:9");
  });

  it("出力設定の要約に形式と自動保存を含めること", () => {
    expect(outputSummary(prefs)).toBe("PNG");
    expect(outputSummary({ ...prefs, outputFormat: "Original", autoSave: true })).toBe("元の形式 · 自動保存");
  });
});
