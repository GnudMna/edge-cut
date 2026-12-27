// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { captureCommands, snapshot } from "../test/helpers";
import { StatusBar } from "./StatusBar";

afterEach(cleanup);

describe("StatusBar", () => {
  it("エラー件数と背景色の手動指定を押すとコマンドを送る", () => {
    const commands = captureCommands();
    const s = snapshot({
      batch: { running: false, processed: 2, total: 2, errors: ["a", "b"], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false },
      background: { color: [0, 0, 0, 255], manual: true, picking: false },
    });
    render(<StatusBar s={s} />);
    fireEvent.click(screen.getByRole("button", { name: "エラー 2 件" }));
    fireEvent.click(screen.getByRole("button", { name: "背景色: 手動指定" }));
    expect(commands()).toEqual([{ type: "showBatchErrors" }, { type: "resetBackground" }]);
  });

  it("アスペクト比を固定できなかった件数を押すと一覧を開くコマンドを送る", () => {
    const commands = captureCommands();
    const batch = { running: false, processed: 2, total: 2, errors: [], aspectSkipped: ["a", "b"], extraFramesDropped: [], errorsOpen: false };
    render(<StatusBar s={snapshot({ batch })} />);
    fireEvent.click(screen.getByRole("button", { name: "アスペクト比未適用 2 件" }));
    expect(commands()).toEqual([{ type: "showBatchErrors" }]);
  });

  it("先頭フレームのみ保存した件数を押すと一覧を開くコマンドを送る", () => {
    const commands = captureCommands();
    const batch = { running: false, processed: 1, total: 1, errors: [], aspectSkipped: [], extraFramesDropped: ["a"], errorsOpen: false };
    render(<StatusBar s={snapshot({ batch })} />);
    fireEvent.click(screen.getByRole("button", { name: "先頭フレームのみ 1 件" }));
    expect(commands()).toEqual([{ type: "showBatchErrors" }]);
  });

  it("設定の保存に失敗している間は理由つきで表示する", () => {
    render(<StatusBar s={snapshot({ settingsSaveError: "設定を保存できない: 理由" })} />);
    expect(screen.getByTitle("設定を保存できない: 理由").textContent).toBe("設定を保存できません");
  });

  it("一括処理中は進捗を表示する", () => {
    render(<StatusBar s={snapshot({ batch: { running: true, processed: 1, total: 4, errors: [], aspectSkipped: [], extraFramesDropped: [], errorsOpen: false } })} />);
    expect(screen.queryByText("1/4")).not.toBeNull();
  });
});
