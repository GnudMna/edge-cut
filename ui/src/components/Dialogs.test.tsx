// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { captureCommands, snapshot } from "../test/helpers";
import type { UpdatePhase } from "../types";
import { Dialogs } from "./Dialogs";

let commands: () => unknown[];

beforeEach(() => {
  commands = captureCommands();
});
afterEach(cleanup);

const click = (name: string) => fireEvent.click(screen.getByText(name, { selector: "button span" }));
const update = (phase: UpdatePhase, applyBlocked = false) =>
  render(<Dialogs s={snapshot({ update: { open: true, applyBlocked, phase } })} />);

describe("Dialogs", () => {
  const available: UpdatePhase = { kind: "available", current: "1.0.0", latest: "1.1.0", size: 1024 };

  it("更新がある場合は更新を始められる", () => {
    update(available);
    click("更新する");
    click("後で");
    expect(commands()).toEqual([{ type: "applyUpdate" }, { type: "closeUpdate" }]);
  });

  it("確認が終わって表示が切り替わると主ボタンにフォーカスする", () => {
    const view = (phase: UpdatePhase) => <Dialogs s={snapshot({ update: { open: true, applyBlocked: false, phase } })} />;
    const { rerender } = render(view({ kind: "checking" }));
    rerender(view(available));
    expect(document.activeElement?.textContent).toBe("更新する");
    rerender(view({ kind: "checking" }));
    expect(document.activeElement?.textContent).toBe("閉じる");
    rerender(view({ kind: "upToDate", current: "1.1.0" }));
    expect(document.activeElement?.textContent).toBe("閉じる");
  });

  it("更新を始められるようになったら「更新する」にフォーカスする", () => {
    const view = (applyBlocked: boolean) => <Dialogs s={snapshot({ update: { open: true, applyBlocked, phase: available } })} />;
    const { rerender } = render(view(true));
    rerender(view(false));
    expect(document.activeElement?.textContent).toBe("更新する");
  });

  it("上にダイアログがある間はフォーカスを奪わず、閉じたら下のダイアログに戻す", () => {
    const view = (phase: UpdatePhase, closeConfirm: boolean) => (
      <Dialogs s={snapshot({ closeConfirm, update: { open: true, applyBlocked: false, phase } })} />
    );
    const { rerender } = render(view({ kind: "checking" }, true));
    expect(document.activeElement?.textContent).toBe("続ける");
    rerender(view(available, true));
    expect(document.activeElement?.textContent).toBe("続ける");
    rerender(view(available, false));
    expect(document.activeElement?.textContent).toBe("更新する");
  });

  it("一括処理や保存の間は更新を始められない", () => {
    update(available, true);
    // 無効な主ボタンの代わりに、押せるボタンへフォーカスする
    expect(document.activeElement?.textContent).toBe("後で");
    click("更新する");
    expect(commands()).toEqual([]);
  });

  it("更新に失敗した場合は再試行できる", () => {
    update({ kind: "error", message: "接続できない" });
    expect(screen.queryByText("接続できない")).not.toBeNull();
    click("再試行");
    expect(commands()).toEqual([{ type: "checkUpdate" }]);
  });

  it("終了処理中は Esc で閉じられない", () => {
    update({ kind: "exiting" });
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(commands()).toEqual([]);
  });

  it("終了処理中も一括処理を中止できる", () => {
    const batch = { running: true, processed: 1, total: 3, errors: [], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false };
    render(<Dialogs s={snapshot({ batch, update: { open: true, applyBlocked: true, phase: { kind: "exiting" } } })} />);
    // Enter の押下で意図せず中止しないよう、フォーカスしない
    expect(document.activeElement?.textContent).not.toBe("一括トリミングを中止");
    click("一括トリミングを中止");
    expect(commands()).toEqual([{ type: "cancelBatch" }]);
  });

  it("終了確認は Esc で続行し、ボタンで終了する", () => {
    render(<Dialogs s={snapshot({ closeConfirm: true })} />);
    fireEvent.keyDown(document.body, { key: "Escape" });
    click("中止して終了");
    expect(commands()).toEqual([{ type: "cancelClose" }, { type: "confirmClose" }]);
  });

  it("アスペクト比を固定できなかったファイルだけでも一覧にする", () => {
    const batch = { running: false, processed: 1, total: 1, errors: [], aspectSkipped: ["c.png"], extraFramesDropped: [], errorsOpen: true };
    render(<Dialogs s={snapshot({ batch })} />);
    expect(screen.queryByText("一括トリミングの確認事項")).not.toBeNull();
    expect(screen.getAllByRole("listitem").map((li) => li.textContent)).toEqual(["c.png"]);
  });

  it("先頭フレームのみ保存したファイルだけでも一覧にする", () => {
    const batch = { running: false, processed: 1, total: 1, errors: [], aspectSkipped: [], extraFramesDropped: ["d.gif"], errorsOpen: true };
    render(<Dialogs s={snapshot({ batch })} />);
    expect(screen.queryByText("一括トリミングの確認事項")).not.toBeNull();
    expect(screen.getAllByRole("listitem").map((li) => li.textContent)).toEqual(["d.gif"]);
  });

  it("一括トリミングのエラーを一覧にする", () => {
    const batch = { running: false, processed: 2, total: 2, errors: ["a.png", "b.png"], aspectSkipped: [], extraFramesDropped: [], errorsOpen: true };
    render(<Dialogs s={snapshot({ batch })} />);
    expect(screen.getAllByRole("listitem").map((li) => li.textContent)).toEqual(["a.png", "b.png"]);
  });
});
