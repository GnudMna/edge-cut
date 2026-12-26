// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { IMAGE, captureCommands, snapshot } from "../test/helpers";
import { TitleBar } from "./TitleBar";

let commands: () => unknown[];

beforeEach(() => {
  commands = captureCommands();
});
afterEach(cleanup);

describe("TitleBar", () => {
  it("空いている部分は、押しただけでは移動せず、動かしたときに移動を始める", () => {
    render(<TitleBar s={snapshot()} />);
    const title = screen.getByText("EdgeCut");
    fireEvent.pointerDown(title, { button: 0 });
    expect(commands()).toEqual([]);
    fireEvent.pointerMove(title, { buttons: 1 });
    fireEvent.pointerMove(title, { buttons: 1 });
    expect(commands()).toEqual([{ type: "window", action: { kind: "drag" } }]);
  });

  it("ボタン上のドラッグとダブルクリックはウィンドウ操作にしない", () => {
    render(<TitleBar s={snapshot()} />);
    const button = screen.getByRole("button", { name: "最小化" });
    fireEvent.pointerDown(button, { button: 0 });
    fireEvent.pointerMove(button, { buttons: 1 });
    fireEvent.doubleClick(button);
    expect(commands()).toEqual([]);
  });

  it("空いている部分のダブルクリックで最大化を切り替える", () => {
    render(<TitleBar s={snapshot()} />);
    fireEvent.doubleClick(screen.getByText("EdgeCut"));
    expect(commands()).toEqual([{ type: "window", action: { kind: "toggleMaximize" } }]);
  });
});

describe("TitleBar の操作", () => {
  const click = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

  it("同梱ファイルが無いメニュー項目は押せない", () => {
    render(<TitleBar s={snapshot({ bundled: { docs: false, license: true, thirdPartyNotices: false } })} />);
    click("メニュー");
    const item = (name: string) => screen.getByRole<HTMLButtonElement>("menuitem", { name });
    expect(item("ドキュメント").disabled).toBe(true);
    expect(item("第三者ライセンス").disabled).toBe(true);
    fireEvent.click(item("ライセンス"));
    expect(commands()).toEqual([{ type: "openBundled", item: "license" }]);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("一括処理中は中止ボタンに切り替える", () => {
    render(<TitleBar s={snapshot({ batch: { running: true, processed: 0, total: 1, errors: [], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false } })} />);
    expect(screen.queryByText("一括トリミング")).toBeNull();
    fireEvent.click(screen.getByText("中止"));
    expect(commands()).toEqual([{ type: "cancelBatch" }]);
  });

  it("設定パネルを閉じている間だけ保存とコピーを出す", () => {
    const busy = { trimming: false, saving: false, loading: false, dialog: false, canOutput: true };
    const s = snapshot({ image: IMAGE, busy });
    const view = render(<TitleBar s={s} />);
    expect(screen.queryByText("保存")).toBeNull();
    view.rerender(<TitleBar s={{ ...s, prefs: { ...s.prefs, panelOpen: false } }} />);
    fireEvent.click(screen.getByText("保存"));
    fireEvent.click(screen.getByText("コピー"));
    expect(commands()).toEqual([{ type: "save" }, { type: "copy" }]);
  });
});
