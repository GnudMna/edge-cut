// キーボードショートカットの判定

import type { Command } from "../types";

export type Shortcut = "open" | "batchTrim" | "paste" | "save" | "copy" | "clear" | "cancel";

interface KeyLike {
  key: string;
  ctrlKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  metaKey: boolean;
}

/** キー入力に対応するショートカットを返す (無ければ `null`) */
export function shortcutFor(e: KeyLike): Shortcut | null {
  if (e.altKey || e.metaKey) return null;
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  if (e.ctrlKey) {
    if (key === "o") return e.shiftKey ? "batchTrim" : "open";
    if (e.shiftKey) return null;
    if (key === "v") return "paste";
    if (key === "s") return "save";
    if (key === "c") return "copy";
    return null;
  }
  if (e.shiftKey) return null;
  if (key === "Delete") return "clear";
  if (key === "Escape") return "cancel";
  return null;
}

/** 文字入力中か (入力欄ではコピー・貼り付け・Esc を入力欄に任せる) */
export function isTextInput(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  if (target instanceof HTMLTextAreaElement) return true;
  return target instanceof HTMLInputElement && ["text", "search", "number", "email", "url"].includes(target.type);
}

/** 入力部品 (入力欄・スライダー・スイッチ・チェックボックス・選択肢) の操作中か (Delete で画像を閉じない) */
export function isFormControl(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.isContentEditable || target.matches('input, textarea, select, [role="radio"]');
}

/** ショートカットの判定に使う画面状態 */
export interface ShortcutState {
  /** 更新・終了確認・一括トリミングのエラー一覧のいずれかのダイアログが開いている */
  dialogOpen: boolean;
  picking: boolean;
  batchRunning: boolean;
}

/** ショートカットの実行結果 */
export type ShortcutOutcome =
  | { handled: false }
  /** `command` を送り、ブラウザ既定の動作を止める。`null` は送るコマンドが無い (一括処理中の再実行など) */
  | { handled: true; command: Command | null };

/**
 * ショートカットに対応するコマンドを決める
 *
 * ダイアログの表示中は受け付けない。文字入力中や文字列の選択中は、コピー・貼り付けを入力欄に任せる。文字入力中の Esc も入力欄に任せる。入力部品の操作中は Delete を受け付けない
 */
export function resolveShortcut(
  shortcut: Shortcut,
  state: ShortcutState,
  ctx: { typing: boolean; onControl: boolean; hasSelection: boolean },
): ShortcutOutcome {
  if (state.dialogOpen) return { handled: false };
  switch (shortcut) {
    case "open":
      return { handled: true, command: { type: "openImage" } };
    case "batchTrim":
      return { handled: true, command: state.batchRunning ? null : { type: "batchTrim" } };
    case "paste":
      return ctx.typing ? { handled: false } : { handled: true, command: { type: "paste" } };
    case "save":
      return { handled: true, command: { type: "save" } };
    case "copy":
      return ctx.typing || ctx.hasSelection ? { handled: false } : { handled: true, command: { type: "copy" } };
    case "clear":
      return ctx.onControl ? { handled: false } : { handled: true, command: { type: "clear" } };
    case "cancel":
      if (ctx.typing) return { handled: false };
      if (state.picking) return { handled: true, command: { type: "setPickMode", enabled: false } };
      if (state.batchRunning) return { handled: true, command: { type: "cancelBatch" } };
      return { handled: false };
  }
}
