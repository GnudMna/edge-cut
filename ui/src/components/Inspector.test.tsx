// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { IMAGE, captureCommands, snapshot } from "../test/helpers";
import type { Prefs, Snapshot } from "../types";
import { Inspector } from "./Inspector";

let commands: () => unknown[];

beforeEach(() => {
  commands = captureCommands();
});
afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.useRealTimers();
});

describe("Inspector", () => {
  it("辺ごとの余白は 1 辺だけを変え、除去しない辺は入力できない", () => {
    const s = snapshot();
    const sides = { ...s.prefs.sides, left: false };
    render(<Inspector s={{ ...s, prefs: { ...s.prefs, linkMargins: false, sides } }} />);
    expect(screen.getByRole<HTMLInputElement>("textbox", { name: "左の余白" }).disabled).toBe(true);
    fireEvent.keyDown(screen.getByRole("textbox", { name: "上の余白" }), { key: "ArrowUp" });
    expect(commands()).toEqual([
      { type: "setTrim", patch: { margins: { top: 2, right: 2, bottom: 3, left: 4 } }, live: false },
    ]);
  });

  it("背景色の直接編集は、値が止まってから最後の値だけを送る", () => {
    vi.useFakeTimers();
    render(<Inspector s={snapshot({ background: { color: [0, 0, 0, 255], manual: true, picking: false } })} />);
    fireEvent.click(screen.getByTitle("クリックして背景色を直接編集"));
    const hex = screen.getByRole("textbox", { name: "16 進数の色" });
    fireEvent.change(hex, { target: { value: "#111111" } });
    act(() => {
      vi.advanceTimersByTime(100);
    });
    fireEvent.change(hex, { target: { value: "#222222" } });
    act(() => {
      vi.advanceTimersByTime(149);
    });
    expect(commands()).toEqual([]);
    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(commands()).toEqual([{ type: "setBackground", rgba: [34, 34, 34, 255] }]);
  });

  /** 背景色の編集欄を開く */
  function openColorEditor() {
    vi.useFakeTimers();
    render(<Inspector s={snapshot({ background: { color: [0, 0, 0, 255], manual: true, picking: false } })} />);
    fireEvent.click(screen.getByTitle("クリックして背景色を直接編集"));
  }

  it("背景色を変えた直後に編集欄を閉じても送る", () => {
    openColorEditor();
    fireEvent.change(screen.getByRole("textbox", { name: "16 進数の色" }), { target: { value: "#111111" } });
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.queryByRole("textbox", { name: "16 進数の色" })).toBeNull();
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(commands()).toEqual([{ type: "setBackground", rgba: [17, 17, 17, 255] }]);
  });

  it("16 進数の色は、日本語入力の変換が確定してから反映する", () => {
    openColorEditor();
    const hex = screen.getByRole<HTMLInputElement>("textbox", { name: "16 進数の色" });
    fireEvent.compositionStart(hex);
    fireEvent.input(hex, { target: { value: "＃１１１１１１" }, isComposing: true });
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(hex.value).toBe("＃１１１１１１");
    expect(commands()).toEqual([]);
    fireEvent.compositionEnd(hex);
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(hex.value).toBe("#111111");
    expect(commands()).toEqual([{ type: "setBackground", rgba: [17, 17, 17, 255] }]);
  });

  it("背景色の数値を入力したまま外側をクリックしても確定して送る", () => {
    openColorEditor();
    const red = screen.getByRole("textbox", { name: "R" });
    act(() => red.focus());
    fireEvent.change(red, { target: { value: "128" } });
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("textbox", { name: "R" })).toBeNull();
    act(() => {
      vi.advanceTimersByTime(150);
    });
    expect(commands()).toEqual([{ type: "setBackground", rgba: [128, 0, 0, 255] }]);
  });

  it("パネル幅はドラッグを離したときに送り、ダブルクリックで既定に戻す", () => {
    render(<Inspector s={snapshot()} />);
    const resizer = screen.getByRole("separator");
    // jsdom には setPointerCapture が無い
    resizer.setPointerCapture = vi.fn();
    fireEvent.pointerDown(resizer, { clientX: 500 });
    fireEvent.pointerMove(resizer, { clientX: 450 });
    expect(commands()).toEqual([]);
    fireEvent.pointerUp(resizer);
    fireEvent.doubleClick(resizer);
    expect(commands()).toEqual([
      { type: "setPanel", width: 390 },
      { type: "setPanel", width: 340 },
    ]);
  });
});

describe("Inspector の設定操作", () => {
  const trim = (patch: object) => ({ type: "setTrim", patch, live: false });
  const output = (patch: object) => ({ type: "setOutput", patch });
  const click = (role: string, name: string) => fireEvent.click(screen.getByRole(role, { name }));

  /** 「詳細設定」を開いた状態で表示する */
  function open(prefs: Partial<Prefs> = {}, overrides: Partial<Snapshot> = {}) {
    localStorage.setItem("section.details", "1");
    const s = snapshot(overrides);
    render(<Inspector s={{ ...s, prefs: { ...s.prefs, ...prefs } }} />);
  }

  it("除去する辺を切り替える", () => {
    open();
    click("checkbox", "左");
    expect(commands()).toEqual([trim({ sides: { top: true, right: true, bottom: true, left: false } })]);
  });

  it("アスペクト比の固定・プリセット・入れ替え・合わせ方を送る", () => {
    open({ aspectEnabled: true, aspectW: 4, aspectH: 3 });
    click("switch", "アスペクト比を固定");
    click("radio", "16:9");
    fireEvent.click(screen.getByTitle("幅と高さの比を入れ替える"));
    click("radio", "切り詰める");
    expect(commands()).toEqual([
      trim({ aspectEnabled: false }),
      trim({ aspectW: 16, aspectH: 9 }),
      trim({ aspectW: 3, aspectH: 4 }),
      trim({ aspectFit: "Crop" }),
    ]);
  });

  it("出力形式・上書き・自動保存・保存先の操作を送る", () => {
    open();
    click("radio", "WebP");
    click("switch", "同名ファイルを上書き");
    click("switch", "自動保存");
    fireEvent.click(screen.getByTitle("自動保存の保存先フォルダを変更"));
    expect(commands()).toEqual([
      output({ format: "Webp" }),
      output({ overwriteOutput: true }),
      { type: "setAutoSave", enabled: true },
      { type: "pickAutoSaveDir" },
    ]);
  });

  it.each([
    ["JPEG 品質", "jpegQuality"],
    ["WebP 品質", "webpQuality"],
    ["GIF 速度", "gifSpeed"],
  ])("%sはドラッグ中には送らず、離したときに送る", (name, key) => {
    open();
    const range = screen.getByRole("slider", { name });
    fireEvent.pointerDown(range);
    fireEvent.change(range, { target: { value: "20" } });
    expect(commands()).toEqual([]);
    fireEvent.pointerUp(range);
    expect(commands()).toEqual([output({ [key]: 20 })]);
  });

  it("PNG の圧縮を送る", () => {
    open({ outputFormat: "Png" });
    click("radio", "高圧縮");
    expect(commands()).toEqual([output({ pngCompression: "High" })]);
  });

  it("出力形式に関係ない品質は表示しない", () => {
    open({ outputFormat: "Png" });
    expect(screen.queryByRole("slider", { name: "JPEG 品質" })).toBeNull();
    expect(screen.queryByRole("slider", { name: "WebP 品質" })).toBeNull();
    expect(screen.queryByRole("slider", { name: "GIF 速度" })).toBeNull();
    cleanup();
    open({ outputFormat: "Jpeg" });
    expect(screen.queryByRole("radiogroup", { name: "PNG 圧縮" })).toBeNull();
  });

  it("スポイトの開始と背景色の自動検出への復帰を送る", () => {
    open({}, { image: IMAGE, background: { color: [0, 0, 0, 255], manual: true, picking: false } });
    fireEvent.click(screen.getByTitle(/元画像をクリックして背景色を取得する/));
    fireEvent.click(screen.getByTitle(/手動指定を解除し/));
    expect(commands()).toEqual([{ type: "setPickMode", enabled: true }, { type: "resetBackground" }]);
  });

  it("出力できる状態のときだけ保存とコピーを送る", () => {
    const busy = { trimming: false, saving: false, loading: false, dialog: false, canOutput: true };
    open({}, { image: IMAGE, busy: { ...busy, dialog: true } });
    click("button", "保存 (.png)");
    click("button", "コピー");
    expect(commands()).toEqual([]);
    cleanup();
    open({}, { image: IMAGE, busy });
    click("button", "保存 (.png)");
    click("button", "コピー");
    expect(commands()).toEqual([{ type: "save" }, { type: "copy" }]);
  });
});
