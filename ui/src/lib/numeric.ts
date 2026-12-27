// 数値入力の解釈

/** 範囲内に収める */
export function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/**
 * 入力文字列を整数として解釈し、範囲内に収めて返す
 *
 * 全角の数字・記号は半角として扱う。解釈できない文字列は `fallback` (現在の値) をそのまま返す
 */
export function commitNumber(raw: string, fallback: number, min: number, max: number): number {
  const parsed = Number.parseInt(raw.normalize("NFKC"), 10);
  return Number.isNaN(parsed) ? fallback : clamp(parsed, min, max);
}

/** 矢印キーによる増減量 (Shift で 10 刻み) */
export function arrowStep(key: string, shiftKey: boolean): number | null {
  if (key !== "ArrowUp" && key !== "ArrowDown") return null;
  return (shiftKey ? 10 : 1) * (key === "ArrowUp" ? 1 : -1);
}

/** スライダーの塗り幅 (%)。範囲が無いときは 0 */
export function fillPercent(value: number, min: number, max: number): number {
  return max > min ? ((value - min) / (max - min)) * 100 : 0;
}
