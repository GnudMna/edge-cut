// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { captureCommands } from "../test/helpers";
import { installUpdaterBridge } from "./bridge";
import type { UpdaterPage } from "./types";
import { UpdaterApp } from "./UpdaterApp";

afterEach(cleanup);

describe("UpdaterApp", () => {
  it("ダウンロード中は進捗を表示し、中止できる", () => {
    const commands = captureCommands();
    installUpdaterBridge();
    render(<UpdaterApp />);
    act(() =>
      window.__edgecutUpdater?.receive({
        version: "1.0.0",
        portable: false,
        page: { kind: "downloading", latest: "1.1.0", received: 25, total: 100 },
      }),
    );
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("25");
    fireEvent.click(screen.getByRole("button", { name: "中止" }));
    expect(commands()).toEqual([{ type: "ready" }, { type: "cancel" }]);
  });

  it("ページが変わると主ボタンにフォーカスし、主ボタンが無ければフォーカスしない", () => {
    captureCommands();
    installUpdaterBridge();
    render(<UpdaterApp />);
    const show = (page: UpdaterPage) => act(() => window.__edgecutUpdater?.receive({ version: "1.0.0", portable: false, page }));
    show({ kind: "available", current: "1.0.0", latest: "1.1.0", size: 1024 });
    expect(document.activeElement?.textContent).toBe("更新する");
    show({ kind: "downloading", latest: "1.1.0", received: 0, total: 100 });
    expect(document.activeElement).toBe(document.body);
    show({ kind: "installed", latest: "1.1.0" });
    expect(document.activeElement?.textContent).toBe("閉じる");
  });

  it("ready を送り、ボタンに応じた操作を送る", () => {
    const commands = captureCommands();
    installUpdaterBridge();
    render(<UpdaterApp />);
    act(() =>
      window.__edgecutUpdater?.receive({
        version: "1.0.0",
        portable: false,
        page: { kind: "upToDate", current: "1.0.0" },
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "閉じる" }));
    expect(commands()).toEqual([{ type: "ready" }, { type: "choose", action: "close" }]);
  });
});
