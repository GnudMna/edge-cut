// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { stubPaneEnvironment } from "./test/canvas";
import { captureCommands, IMAGE, snapshot } from "./test/helpers";
import type { Snapshot } from "./types";

let commands: () => unknown[];

beforeEach(() => {
  commands = captureCommands();
  stubPaneEnvironment();
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  delete document.documentElement.dataset.theme;
});

/** 画面を表示して状態を届け、`ready` より後に送ったコマンドを返す関数を返す */
function open(s: Snapshot): () => unknown[] {
  render(<App />);
  act(() => window.__edgecut?.receive(s));
  return () => commands().slice(1);
}

/** プレビューが配色を読むたびに、その時点の `data-theme` を記録する */
function recordDrawnThemes(): (string | undefined)[] {
  // 何を呼んでも何もしない描画コンテキスト
  const ctx = new Proxy({}, { get: () => () => null, set: () => true });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
  const drawn: (string | undefined)[] = [];
  const original = window.getComputedStyle.bind(window);
  vi.spyOn(window, "getComputedStyle").mockImplementation((el) => {
    if (el.classList.contains("pane")) drawn.push(document.documentElement.dataset.theme);
    return original(el);
  });
  return drawn;
}

const running = { running: true, processed: 0, total: 2, errors: [], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false };

describe("App", () => {
  it("表示の準備ができたら ready を送る", () => {
    render(<App />);
    expect(commands()).toEqual([{ type: "ready" }]);
  });

  it("配色テーマを html に反映する", () => {
    const s = snapshot();
    open({ ...s, prefs: { ...s.prefs, theme: "Dark" } });
    expect(document.documentElement.dataset.theme).toBe("dark");
  });

  it("テーマを切り替えると、切り替え後の配色でプレビューを描き直す", () => {
    const drawn = recordDrawnThemes();
    const s = snapshot({ image: IMAGE });
    open(s);
    act(() => window.__edgecut?.receive({ ...s, prefs: { ...s.prefs, theme: "Dark" } }));
    expect(drawn.at(-1)).toBe("dark");
    act(() => window.__edgecut?.receive({ ...s, prefs: { ...s.prefs, theme: "Light" } }));
    expect(drawn.at(-1)).toBe("light");
  });

  it("OS の配色が変わると、プレビューを描き直す", () => {
    const drawn = recordDrawnThemes();
    open(snapshot({ image: IMAGE }));
    const count = drawn.length;
    act(() => {
      window.matchMedia("(prefers-color-scheme: dark)").dispatchEvent(new Event("change"));
    });
    expect(drawn.length).toBeGreaterThan(count);
  });

  it("Esc で一括トリミングを中止する", () => {
    const sent = open(snapshot({ batch: running }));
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(sent()).toEqual([{ type: "cancelBatch" }]);
  });

  it("数値入力中の Esc では一括トリミングを中止しない", () => {
    const sent = open(snapshot({ batch: running }));
    const input = screen.getByRole("textbox", { name: "許容度" });
    act(() => input.focus());
    fireEvent.keyDown(input, { key: "Escape" });
    expect(sent()).toEqual([]);
  });

  it("数値入力中の Ctrl+S は値を確定させてから保存する", () => {
    const sent = open(snapshot());
    const input = screen.getByRole("textbox", { name: "許容度" });
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "s", ctrlKey: true });
    expect(sent()).toEqual([{ type: "setTrim", patch: { tolerance: 20 }, live: false }, { type: "save" }]);
  });

  it("背景色の編集中の Ctrl+S は色を送ってから保存する", () => {
    const sent = open(snapshot({ background: { color: [255, 255, 255, 255], manual: true, picking: false } }));
    fireEvent.click(screen.getByTitle("クリックして背景色を直接編集"));
    const input = screen.getByRole("textbox", { name: "R" });
    act(() => input.focus());
    fireEvent.change(input, { target: { value: "20" } });
    fireEvent.keyDown(input, { key: "s", ctrlKey: true });
    expect(sent()).toEqual([expect.objectContaining({ type: "setBackground" }), { type: "save" }]);
  });

  it.each([
    ["数値入力欄", "textbox", "許容度"],
    ["スライダー", "slider", "許容度"],
    ["スイッチ", "switch", "自動保存"],
    ["選択肢", "radio", "PNG"],
    ["チェックボックス", "checkbox", "上"],
  ])("%sの操作中は Delete で画像を閉じない", (_, role, name) => {
    // 閉じている「詳細設定」を開いた状態にする
    localStorage.setItem("section.details", "1");
    const sent = open(snapshot());
    fireEvent.keyDown(screen.getByRole(role, { name }), { key: "Delete" });
    expect(sent()).toEqual([]);
  });

  it("通常のボタンでは Delete で画像を閉じる", () => {
    const sent = open(snapshot());
    fireEvent.keyDown(screen.getByRole("button", { name: "開く" }), { key: "Delete" });
    expect(sent()).toEqual([{ type: "clear" }]);
  });

  it("ウィンドウ上端の左ドラッグで大きさを変え、最大化中は出さない", () => {
    const sent = open(snapshot());
    const edge = document.querySelector(".resize-nw") as HTMLElement;
    fireEvent.pointerDown(edge, { button: 2 });
    fireEvent.pointerDown(edge, { button: 0 });
    expect(sent()).toEqual([{ type: "window", action: { kind: "resize", edge: "northWest" } }]);
    act(() => window.__edgecut?.receive(snapshot({ window: { maximized: true, dragHover: false } })));
    expect(document.querySelector(".resize-edge")).toBeNull();
  });

  it("キーの押し続けは受け付けない", () => {
    const sent = open(snapshot());
    fireEvent.keyDown(document.body, { key: "o", ctrlKey: true, repeat: true });
    expect(sent()).toEqual([]);
  });
});
