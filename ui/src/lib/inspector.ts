// 設定パネルの表示・入力まわりの判定 (コンポーネントから切り出した純粋関数)

import type { OutputFormat, Rgba, Sides, TrimPatch } from "../types";
import { ASPECT_PRESETS } from "./format";

/** パネル幅の既定値 (px。ダブルクリックで戻す) */
export const DEFAULT_PANEL_WIDTH = 340;

/** 辺の並び順 */
export const SIDE_KEYS = ["top", "right", "bottom", "left"] as const;
export type SideKey = (typeof SIDE_KEYS)[number];

/**
 * ドラッグ中のパネル幅を求める
 *
 * パネルは右端に置くため、左へ動かすほど広くなる。範囲内に収めて整数にする
 */
export function panelWidthFromDrag(
  startWidth: number,
  startX: number,
  currentX: number,
  [min, max]: [number, number],
): number {
  return Math.round(Math.min(max, Math.max(min, startWidth + startX - currentX)));
}

/** 面積の増減に付ける配色 (減ったら良、増えたら警告) */
export function changeTone(change: number): "good" | "warn" | "neutral" {
  if (change < 0) return "good";
  if (change > 0) return "warn";
  return "neutral";
}

/** 現在の比率に一致するプリセット (無ければ `undefined`) */
export function findAspectPreset(w: number, h: number): [number, number] | undefined {
  return ASPECT_PRESETS.find(([pw, ph]) => pw === w && ph === h);
}

/** 除去する辺の切り替えを `setTrim` のパッチにする */
export function toggleSidePatch(sides: Sides<boolean>, side: SideKey): TrimPatch {
  return { sides: { ...sides, [side]: !sides[side] } };
}

/** 辺ごとの余白を 1 辺だけ変えるパッチにする */
export function marginPatch(margins: Sides<number>, side: SideKey, value: number): TrimPatch {
  return { margins: { ...margins, [side]: value } };
}

/** 出力形式に応じて表示する形式ごとの設定 (`Original` はすべて) */
export function qualityControls(format: OutputFormat): { png: boolean; jpeg: boolean; webp: boolean; gif: boolean } {
  return {
    png: format === "Png" || format === "Original",
    jpeg: format === "Jpeg" || format === "Original",
    webp: format === "Webp" || format === "Original",
    gif: format === "Gif" || format === "Original",
  };
}

/** RGBA の 1 チャンネルだけを差し替えた新しい色を返す */
export function withChannel(color: Rgba, index: number, value: number): Rgba {
  const next = [...color] as Rgba;
  next[index] = value;
  return next;
}
