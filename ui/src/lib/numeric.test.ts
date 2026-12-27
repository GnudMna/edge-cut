import { describe, expect, it } from "vitest";

import { arrowStep, clamp, commitNumber, fillPercent } from "./numeric";

describe("clamp", () => {
  it("範囲内に収めること", () => {
    expect(clamp(5, 0, 10)).toBe(5);
    expect(clamp(-1, 0, 10)).toBe(0);
    expect(clamp(11, 0, 10)).toBe(10);
  });
});

describe("commitNumber", () => {
  it("整数として解釈し範囲内に収めること", () => {
    expect(commitNumber("12", 0, 0, 100)).toBe(12);
    expect(commitNumber("7px", 0, 0, 100)).toBe(7);
    expect(commitNumber("500", 0, 0, 100)).toBe(100);
    expect(commitNumber("-5", 0, 0, 100)).toBe(0);
  });

  it("全角の数字と記号は半角として解釈すること", () => {
    expect(commitNumber("１０", 0, 0, 100)).toBe(10);
    expect(commitNumber("　５０　", 0, 0, 100)).toBe(50);
    expect(commitNumber("－５", 42, 0, 100)).toBe(0);
  });

  it("解釈できない文字列は現在の値を返すこと", () => {
    expect(commitNumber("", 42, 0, 100)).toBe(42);
    expect(commitNumber("abc", 42, 0, 100)).toBe(42);
  });
});

describe("arrowStep", () => {
  it("矢印キーの増減量を返すこと", () => {
    expect(arrowStep("ArrowUp", false)).toBe(1);
    expect(arrowStep("ArrowDown", false)).toBe(-1);
    expect(arrowStep("ArrowUp", true)).toBe(10);
    expect(arrowStep("ArrowDown", true)).toBe(-10);
  });

  it("矢印キー以外は null を返すこと", () => {
    expect(arrowStep("Enter", false)).toBeNull();
  });
});

describe("fillPercent", () => {
  it("範囲に対する割合を返すこと", () => {
    expect(fillPercent(50, 0, 100)).toBe(50);
    expect(fillPercent(15, 10, 20)).toBe(50);
  });

  it("範囲が無いときは 0 を返すこと", () => {
    expect(fillPercent(5, 5, 5)).toBe(0);
  });
});
