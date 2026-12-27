// 画面全体の組み立て・テーマ・キーボードショートカット

import { useEffect, useLayoutEffect, useRef } from "react";

import { send, useSnapshot } from "./bridge";
import { Dialogs } from "./components/Dialogs";
import { Inspector } from "./components/Inspector";
import { Preview } from "./components/Preview";
import { StatusBar } from "./components/StatusBar";
import { TitleBar } from "./components/TitleBar";
import { isFormControl, isTextInput, resolveShortcut, shortcutFor } from "./lib/shortcuts";
import type { ResizeEdge, Snapshot } from "./types";

export function App() {
  const s = useSnapshot();

  // 準備ができたことを伝える (Rust はこれを受けてウィンドウを表示し、状態を送る)
  useEffect(() => {
    send({ type: "ready" });
  }, []);

  useTheme(s);
  useShortcuts(s);

  if (!s) return <div className="boot" />;

  return (
    <div className={`app${s.window.maximized ? " is-maximized" : ""}`}>
      {!s.window.maximized && <ResizeEdges />}
      <TitleBar s={s} />
      <div className="workspace">
        <Preview s={s} />
        {s.prefs.panelOpen && <Inspector s={s} />}
      </div>
      <StatusBar s={s} />
      <Dialogs s={s} />
    </div>
  );
}

/** 配色テーマを `<html data-theme>` に反映する (`System` のときは OS の設定に任せる) */
function useTheme(s: Snapshot | null) {
  const theme = s?.prefs.theme;
  // プレビューの canvas は描画の副作用で配色を読むため、子のどの `useEffect` よりも先に反映する
  useLayoutEffect(() => {
    const root = document.documentElement;
    if (!theme || theme === "System") delete root.dataset.theme;
    else root.dataset.theme = theme === "Dark" ? "dark" : "light";
  }, [theme]);
}

/** キーボードショートカット */
function useShortcuts(s: Snapshot | null) {
  const latest = useRef(s);
  // 描画中は ref を書き換えず、描画のあとに最新の画面状態へ更新する
  useEffect(() => {
    latest.current = s;
  });

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const s = latest.current;
      if (!s || e.defaultPrevented || e.repeat) return;
      const shortcut = shortcutFor(e);
      if (!shortcut) return;
      const outcome = resolveShortcut(
        shortcut,
        {
          dialogOpen: s.update.open || s.closeConfirm || s.batch.errorsOpen,
          picking: s.background.picking,
          batchRunning: s.batch.running,
        },
        {
          typing: isTextInput(e.target),
          onControl: isFormControl(e.target),
          hasSelection: (window.getSelection()?.toString() ?? "") !== "",
        },
      );
      if (!outcome.handled) return;
      // 保存・一括処理は入力中の値も反映するため、先にフォーカスを外して確定させる
      if (shortcut === "save" || shortcut === "batchTrim") commitTextInput();
      if (outcome.command) send(outcome.command);
      e.preventDefault();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** 入力中の欄があればフォーカスを外す (各入力欄は `onBlur` で値を確定する) */
function commitTextInput() {
  const active = document.activeElement;
  if (active instanceof HTMLElement && isTextInput(active)) active.blur();
}

/**
 * ウィンドウ上端の大きさ変更 (枠なしのウィンドウでも上端と上の角をドラッグできるようにする)
 *
 * 左右と下端は OS が影の部分で受け付ける
 */
function ResizeEdges() {
  const start = (edge: ResizeEdge) => (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    send({ type: "window", action: { kind: "resize", edge } });
  };
  return (
    <>
      <div className="resize-edge resize-n" onPointerDown={start("north")} />
      <div className="resize-edge resize-nw" onPointerDown={start("northWest")} />
      <div className="resize-edge resize-ne" onPointerDown={start("northEast")} />
    </>
  );
}
