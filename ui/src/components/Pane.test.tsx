// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { FIT_VIEW, type PaneView } from "../lib/viewport";
import { stubPaneEnvironment } from "../test/canvas";
import { Pane, type PaneProps } from "./Pane";

beforeEach(stubPaneEnvironment);
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// 200×100 の画像は等倍で収まり、左上が (100, 100) に来る
function setup(props: Partial<PaneProps> = {}) {
  const onViewChange = vi.fn<(view: PaneView) => void>();
  const onPick = vi.fn<(x: number, y: number) => void>();
  const { container } = render(
    <Pane
      kind="range"
      bitmap={null}
      width={200}
      height={100}
      trim={null}
      view={FIT_VIEW}
      picking={false}
      onViewChange={onViewChange}
      onPick={onPick}
      {...props}
    />,
  );
  const pane = container.firstElementChild as HTMLElement;
  const at = (clientX: number, clientY: number) => ({ pointerId: 1, button: 0, clientX, clientY });
  return {
    pane,
    onViewChange,
    onPick,
    down: (x: number, y: number) => fireEvent.pointerDown(pane, at(x, y)),
    move: (x: number, y: number) => fireEvent.pointerMove(pane, at(x, y)),
    up: (x: number, y: number) => fireEvent.pointerUp(pane, at(x, y)),
  };
}

describe("Pane", () => {
  it("スポイト中のクリックは元画像の座標を通知する", () => {
    const f = setup({ picking: true });
    f.down(110, 120);
    f.up(110, 120);
    expect(f.onPick.mock.calls).toEqual([[10, 20]]);
  });

  it("画像の外のクリックや、スポイト中でないクリックは通知しない", () => {
    const outside = setup({ picking: true });
    outside.down(10, 10);
    outside.up(10, 10);
    expect(outside.onPick).not.toHaveBeenCalled();
    cleanup();
    const idle = setup();
    idle.down(110, 120);
    idle.up(110, 120);
    expect(idle.onPick).not.toHaveBeenCalled();
  });

  it("内容が縮んで位置が範囲外になっても、端の内側に戻して表示する", () => {
    // 拡大して端へ移動した位置が残ったまま、内容がペインに収まる大きさになった状態
    const f = setup({ picking: true, view: { zoom: 1, offsetX: 1000, offsetY: -1000 } });
    f.down(110, 120);
    f.up(110, 120);
    expect(f.onPick.mock.calls).toEqual([[10, 20]]);
  });

  it("パンできる状態のドラッグは位置を動かし、色を選ばない", () => {
    const f = setup({ picking: true, width: 2000, height: 1000, view: { zoom: 1, offsetX: 0, offsetY: 0 } });
    f.down(200, 150);
    f.move(210, 150);
    f.up(210, 150);
    expect(f.onViewChange.mock.calls).toEqual([[{ zoom: 1, offsetX: 10, offsetY: 0 }]]);
    expect(f.onPick).not.toHaveBeenCalled();
  });

  it("わずかな移動はクリックとみなす", () => {
    const f = setup({ picking: true, width: 2000, height: 1000, view: { zoom: 1, offsetX: 0, offsetY: 0 } });
    f.down(200, 150);
    f.move(201, 150);
    f.up(201, 150);
    expect(f.onViewChange).not.toHaveBeenCalled();
    expect(f.onPick).toHaveBeenCalledOnce();
  });

  it("スポイト中はカーソル位置の色と座標を表示し、離れたら消す", () => {
    const bitmap = { width: 200, height: 100 } as ImageBitmap;
    const f = setup({ picking: true, bitmap });
    f.move(110, 120);
    expect(screen.queryByText("#ff0000")).not.toBeNull();
    expect(screen.queryByText("10, 20")).not.toBeNull();
    fireEvent.pointerLeave(f.pane);
    expect(screen.queryByText("#ff0000")).toBeNull();
  });

  it("拡大ボタンとホイールで倍率を上げ、収まる倍率より小さくはできない", () => {
    const f = setup();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "縮小" }).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "拡大" }));
    fireEvent.wheel(f.pane, { deltaY: -100, clientX: 200, clientY: 150 });
    expect(f.onViewChange.mock.calls.map(([v]) => v.zoom)).toEqual([1.2, 1.2]);
  });

  it("Shift+ホイールと横スクロールは倍率を変えずに左右へ移動する", () => {
    const f = setup({ width: 2000, height: 1000, view: { zoom: 1, offsetX: 0, offsetY: 0 } });
    fireEvent.wheel(f.pane, { deltaX: 100 });
    fireEvent.wheel(f.pane, { deltaY: -100, shiftKey: true });
    fireEvent.wheel(f.pane, { deltaX: 30, deltaY: 5 });
    expect(f.onViewChange.mock.calls.map(([v]) => [v.zoom, v.offsetX, v.offsetY])).toEqual([
      [1, -100, 0],
      [1, 100, 0],
      [1, -30, 0],
    ]);
  });

  it("ホイールの倍率は移動量に応じ、1 回は 1 段まで", () => {
    const f = setup({ width: 2000, height: 1000, view: { zoom: 1, offsetX: 0, offsetY: 0 } });
    fireEvent.wheel(f.pane, { deltaY: -50 });
    fireEvent.wheel(f.pane, { deltaY: -1000 });
    fireEvent.wheel(f.pane, { deltaY: -10, ctrlKey: true });
    const zooms = f.onViewChange.mock.calls.map(([v]) => v.zoom);
    expect(zooms[0]).toBeCloseTo(Math.sqrt(1.2));
    expect(zooms[1]).toBeCloseTo(1.2);
    expect(zooms[2]).toBeCloseTo(Math.exp(0.1));
  });
});
