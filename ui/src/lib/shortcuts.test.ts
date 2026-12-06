import { describe, expect, it } from "vitest";

import { resolveShortcut, shortcutFor } from "./shortcuts";

const key = (k: string, mods: Partial<{ ctrl: boolean; shift: boolean; alt: boolean }> = {}) => ({
  key: k,
  ctrlKey: mods.ctrl ?? false,
  shiftKey: mods.shift ?? false,
  altKey: mods.alt ?? false,
  metaKey: false,
});

describe("shortcutFor", () => {
  it("Ctrl の組み合わせを判定すること", () => {
    expect(shortcutFor(key("o", { ctrl: true }))).toBe("open");
    expect(shortcutFor(key("O", { ctrl: true, shift: true }))).toBe("batchTrim");
    expect(shortcutFor(key("v", { ctrl: true }))).toBe("paste");
    expect(shortcutFor(key("s", { ctrl: true }))).toBe("save");
    expect(shortcutFor(key("c", { ctrl: true }))).toBe("copy");
  });

  it("単独のキーを判定すること", () => {
    expect(shortcutFor(key("Delete"))).toBe("clear");
    expect(shortcutFor(key("Escape"))).toBe("cancel");
  });

  it("対応しない組み合わせは無視すること", () => {
    expect(shortcutFor(key("s"))).toBeNull();
    expect(shortcutFor(key("s", { ctrl: true, shift: true }))).toBeNull();
    expect(shortcutFor(key("o", { ctrl: true, alt: true }))).toBeNull();
    expect(shortcutFor(key("Delete", { shift: true }))).toBeNull();
  });
});

describe("resolveShortcut", () => {
  const idle = { dialogOpen: false, picking: false, batchRunning: false };
  const none = { typing: false, onControl: false, hasSelection: false };

  it("対応するコマンドを返すこと", () => {
    expect(resolveShortcut("open", idle, none)).toEqual({ handled: true, command: { type: "openImage" } });
    expect(resolveShortcut("save", idle, none)).toEqual({ handled: true, command: { type: "save" } });
    expect(resolveShortcut("paste", idle, none)).toEqual({ handled: true, command: { type: "paste" } });
    expect(resolveShortcut("copy", idle, none)).toEqual({ handled: true, command: { type: "copy" } });
    expect(resolveShortcut("clear", idle, none)).toEqual({ handled: true, command: { type: "clear" } });
  });

  it("ダイアログの表示中は何も受け付けないこと", () => {
    const open = { ...idle, dialogOpen: true };
    for (const s of ["open", "batchTrim", "paste", "save", "copy", "clear", "cancel"] as const) {
      expect(resolveShortcut(s, open, none)).toEqual({ handled: false });
    }
  });

  it("文字入力中は貼り付け・コピーを入力欄に任せること", () => {
    const typing = { typing: true, onControl: true, hasSelection: false };
    expect(resolveShortcut("paste", idle, typing)).toEqual({ handled: false });
    expect(resolveShortcut("copy", idle, typing)).toEqual({ handled: false });
    // 保存は入力中でも効く
    expect(resolveShortcut("save", idle, typing).handled).toBe(true);
  });

  it("入力部品の操作中は Delete だけを受け付けないこと", () => {
    const onControl = { ...none, onControl: true };
    expect(resolveShortcut("clear", idle, onControl)).toEqual({ handled: false });
    expect(resolveShortcut("paste", idle, onControl).handled).toBe(true);
    expect(resolveShortcut("copy", idle, onControl).handled).toBe(true);
    expect(resolveShortcut("cancel", { ...idle, picking: true }, onControl).handled).toBe(true);
  });

  it("文字入力中の Esc はスポイトの解除も一括処理の中止もしないこと", () => {
    const typing = { typing: true, onControl: true, hasSelection: false };
    expect(resolveShortcut("cancel", { ...idle, picking: true }, typing)).toEqual({ handled: false });
    expect(resolveShortcut("cancel", { ...idle, batchRunning: true }, typing)).toEqual({ handled: false });
  });

  it("文字列の選択中はコピーを既定の動作に任せること", () => {
    expect(resolveShortcut("copy", idle, { ...none, hasSelection: true })).toEqual({ handled: false });
    expect(resolveShortcut("paste", idle, { ...none, hasSelection: true }).handled).toBe(true);
  });

  it("一括トリミングの実行中は再実行せず、既定の動作だけ止めること", () => {
    expect(resolveShortcut("batchTrim", idle, none)).toEqual({ handled: true, command: { type: "batchTrim" } });
    expect(resolveShortcut("batchTrim", { ...idle, batchRunning: true }, none)).toEqual({ handled: true, command: null });
  });

  it("Esc はスポイト、一括処理の順に解除し、どちらも無ければ受け付けないこと", () => {
    expect(resolveShortcut("cancel", { ...idle, picking: true, batchRunning: true }, none)).toEqual({
      handled: true,
      command: { type: "setPickMode", enabled: false },
    });
    expect(resolveShortcut("cancel", { ...idle, batchRunning: true }, none)).toEqual({
      handled: true,
      command: { type: "cancelBatch" },
    });
    expect(resolveShortcut("cancel", idle, none)).toEqual({ handled: false });
  });
});
