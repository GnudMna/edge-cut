// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Dialog, MenuList, Popover } from "./overlays";

afterEach(cleanup);

describe("Popover", () => {
  function setup(open = true) {
    const onClose = vi.fn();
    render(
      <>
        <Popover open={open} onClose={onClose} anchor={<button type="button">基準</button>}>
          中身
        </Popover>
        <p>外側</p>
      </>,
    );
    return onClose;
  }

  it("外側のクリックと Esc で閉じる", () => {
    const onClose = setup();
    fireEvent.pointerDown(screen.getByText("外側"));
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("日本語入力の変換中の Esc では閉じない", () => {
    const onClose = setup();
    fireEvent.keyDown(document.body, { key: "Escape", isComposing: true });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("内側のクリックでは閉じない", () => {
    const onClose = setup();
    fireEvent.pointerDown(screen.getByText("中身"));
    expect(onClose).not.toHaveBeenCalled();
  });

  it("閉じている間は何も受け付けない", () => {
    const onClose = setup(false);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });
});

describe("MenuList", () => {
  it("項目を選ぶと実行して閉じ、無効な項目は何もしない", () => {
    const onClose = vi.fn();
    const onSelect = vi.fn();
    const disabledSelect = vi.fn();
    render(
      <MenuList
        onClose={onClose}
        items={[
          { label: "実行", onSelect },
          { label: "無効", onSelect: disabledSelect, disabled: true },
        ]}
      />,
    );
    fireEvent.click(screen.getByRole("menuitem", { name: "無効" }));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("menuitem", { name: "実行" }));
    expect(onSelect).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
    expect(disabledSelect).not.toHaveBeenCalled();
  });
});

describe("Dialog", () => {
  function setup(onClose?: () => void) {
    render(
      <Dialog
        title="確認"
        onClose={onClose}
        actions={
          <>
            <button type="button" className="btn">
              後で
            </button>
            <button type="button" className="btn btn-primary">
              実行
            </button>
          </>
        }
      >
        本文
      </Dialog>,
    );
    return screen.getByRole("dialog").parentElement as HTMLElement;
  }

  it("主ボタンにフォーカスする", () => {
    setup();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "実行" }));
  });

  it("主ボタンが無ければ先頭のボタンにフォーカスする", () => {
    render(
      <Dialog
        title="確認"
        actions={
          <>
            <button type="button" className="btn">
              続ける
            </button>
            <button type="button" className="btn">
              中止
            </button>
          </>
        }
      >
        本文
      </Dialog>,
    );
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "続ける" }));
  });

  it("Esc と背景クリックで閉じ、内側のクリックでは閉じない", () => {
    const onClose = vi.fn();
    const backdrop = setup(onClose);
    fireEvent.pointerDown(screen.getByText("本文"));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.pointerDown(backdrop);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("最前面のダイアログ以外を inert にし、閉じたら解除する", () => {
    const view = (lower: boolean, upper: boolean) => (
      <>
        <main>背景</main>
        {lower && (
          <Dialog title="下" actions={null}>
            本文
          </Dialog>
        )}
        {upper && (
          <Dialog title="上" actions={null}>
            本文
          </Dialog>
        )}
      </>
    );
    const isInert = (element: Element | null) => element?.hasAttribute("inert");
    const backdrop = (name: string) => screen.getByRole("dialog", { name }).parentElement;
    const { rerender } = render(view(true, true));
    const background = screen.getByText("背景");

    expect([isInert(background), isInert(backdrop("下")), isInert(backdrop("上"))]).toEqual([true, true, false]);
    rerender(view(true, false));
    expect([isInert(background), isInert(backdrop("下"))]).toEqual([true, false]);
    rerender(view(false, false));
    expect(isInert(background)).toBe(false);
  });

  describe("重なっているとき", () => {
    function view(lower: () => void, upper: (() => void) | undefined) {
      return (
        <>
          <Dialog title="下" onClose={lower} actions={null}>
            本文
          </Dialog>
          <Dialog title="上" onClose={upper} actions={null}>
            本文
          </Dialog>
        </>
      );
    }

    // リスナーは登録順に呼ばれるため、上下どちらを後から登録し直しても結果が変わらないことを確かめる
    it.each(["下", "上"])("Esc は最前面だけを閉じる (%sのリスナーが後)", (last) => {
      const lower = vi.fn();
      const upper = vi.fn();
      const nextLower = vi.fn();
      const nextUpper = vi.fn();
      const { rerender } = render(view(lower, upper));
      rerender(last === "下" ? view(nextLower, upper) : view(lower, nextUpper));
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(lower).not.toHaveBeenCalled();
      expect(nextLower).not.toHaveBeenCalled();
      expect(last === "下" ? upper : nextUpper).toHaveBeenCalledOnce();
    });

    it("Esc の長押し (キーリピート) では閉じない", () => {
      const lower = vi.fn();
      const upper = vi.fn();
      render(view(lower, upper));
      fireEvent.keyDown(document.body, { key: "Escape", repeat: true });
      expect(lower).not.toHaveBeenCalled();
      expect(upper).not.toHaveBeenCalled();
    });

    it("最前面が閉じられないときは、下も閉じない", () => {
      const lower = vi.fn();
      render(view(lower, undefined));
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(lower).not.toHaveBeenCalled();
    });

    it("ポップオーバーより手前のダイアログを先に閉じる", () => {
      const closePopover = vi.fn();
      const closeDialog = vi.fn();
      render(
        <>
          <Popover open onClose={closePopover} anchor={<button type="button">基準</button>}>
            中身
          </Popover>
          <Dialog title="確認" onClose={closeDialog} actions={null}>
            本文
          </Dialog>
        </>,
      );
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(closeDialog).toHaveBeenCalledOnce();
      expect(closePopover).not.toHaveBeenCalled();
    });
  });

  it("onClose が無ければ閉じるボタンを出さない", () => {
    setup();
    expect(screen.queryByRole("button", { name: "閉じる" })).toBeNull();
  });
});
