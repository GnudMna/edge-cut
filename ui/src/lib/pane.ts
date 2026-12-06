// プレビュー 1 ペインの表示範囲・操作の判定 (Pane から切り出した純粋関数)

import type { Rect, Rgba, TrimView } from "../types";

export type PaneKind = "range" | "result";

/** 表示する範囲 (元画像の座標) */
export function contentBounds(kind: PaneKind, width: number, height: number, trim: TrimView | null): Rect {
  const image: Rect = { x: 0, y: 0, w: width, h: height };
  if (!trim) return image;
  if (kind === "result") return trim.rect;
  // 範囲外へ広げた余白も見えるよう、元画像とトリミング範囲を合わせた範囲を表示する
  const x0 = Math.min(0, trim.rect.x);
  const y0 = Math.min(0, trim.rect.y);
  const x1 = Math.max(width, trim.rect.x + trim.rect.w);
  const y1 = Math.max(height, trim.rect.y + trim.rect.h);
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/** 内容がペインからはみ出していてパンできるか (`zoom` は物理 px / 元画像 px、ペインは CSS px) */
export function canPanContent(bounds: Rect, zoom: number, pane: { w: number; h: number; dpr: number }): boolean {
  return (bounds.w * zoom) / pane.dpr > pane.w + 0.5 || (bounds.h * zoom) / pane.dpr > pane.h + 0.5;
}

/** 元画像の座標が画像内か */
export function insideImage(x: number, y: number, width: number, height: number): boolean {
  return x >= 0 && y >= 0 && x < width && y < height;
}

/**
 * 元画像の座標を、縮小済みプレビュー画像上の画素の位置にする
 *
 * プレビューは大きな画像を縮小しているため、比率で換算して切り捨てる
 */
export function previewPixel(
  x: number,
  y: number,
  image: { width: number; height: number },
  bitmap: { width: number; height: number },
): [number, number] {
  return [Math.floor((x * bitmap.width) / image.width), Math.floor((y * bitmap.height) / image.height)];
}

/** `getImageData` の結果 (欠けた要素は 0) を RGBA にする */
export function toRgba(data: ArrayLike<number>): Rgba {
  return [data[0] ?? 0, data[1] ?? 0, data[2] ?? 0, data[3] ?? 0];
}
