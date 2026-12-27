// コンポーネントのテストで共有する画面状態とコマンドの記録

import { vi } from "vitest";

import type { ImageView, Snapshot } from "../types";

/** Rust へ送ったコマンドを記録する (戻り値は送った順のコマンド) */
export function captureCommands(): () => unknown[] {
  const postMessage = vi.fn<(message: string) => void>();
  window.ipc = { postMessage };
  return () => postMessage.mock.calls.map(([message]) => JSON.parse(message) as unknown);
}

export const IMAGE: ImageView = {
  name: "C:\\images\\photo.png",
  width: 200,
  height: 100,
  preview: null,
  trim: null,
  outputExt: "png",
};

/** 画像を開いていない初期状態。必要な項目だけを上書きする */
export function snapshot(overrides: Partial<Snapshot> = {}): Snapshot {
  return {
    status: "準備完了",
    settingsSaveError: null,
    version: "1.0.0",
    prefs: {
      tolerance: 10,
      ignorePixels: 0,
      padding: 0,
      linkMargins: true,
      margins: { top: 1, right: 2, bottom: 3, left: 4 },
      sides: { top: true, right: true, bottom: true, left: true },
      aspectEnabled: false,
      aspectW: 1,
      aspectH: 1,
      aspectFit: "Expand",
      theme: "System",
      previewMode: "Range",
      outputFormat: "Original",
      jpegQuality: 90,
      webpQuality: 80,
      gifSpeed: 10,
      pngCompression: "Balanced",
      overwriteOutput: false,
      autoSave: false,
      autoSaveDir: "C:\\out",
      panelOpen: true,
      panelWidth: 340,
    },
    image: null,
    background: { color: null, manual: false, picking: false },
    busy: { trimming: false, saving: false, loading: false, dialog: false, canOutput: false },
    batch: { running: false, processed: 0, total: 0, errors: [], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false },
    update: { open: false, applyBlocked: false, phase: { kind: "idle" } },
    closeConfirm: false,
    bundled: { docs: true, license: true, thirdPartyNotices: true },
    window: { maximized: false, dragHover: false },
    limits: {
      tolerance: [0, 100],
      padding: [0, 500],
      ignorePixels: [0, 50],
      aspectPart: [1, 100],
      jpegQuality: [1, 100],
      webpQuality: [1, 100],
      gifSpeed: [1, 30],
      panelWidth: [280, 600],
    },
    ...overrides,
  };
}
