// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NumberField, Section, Segmented, Slider } from "./controls";

afterEach(() => {
  cleanup();
  localStorage.clear();
});

/** 値 10・範囲 0〜100 の入力欄を描画する。親は値を更新しない (`rerender` で明示的に変える) */
function setup() {
  const onCommit = vi.fn<(value: number) => void>();
  const field = (value: number) => <NumberField value={value} min={0} max={100} label="余白" onCommit={onCommit} />;
  const view = render(field(10));
  const input = screen.getByRole<HTMLInputElement>("textbox", { name: "余白" });
  return {
    input,
    onCommit,
    rerender: (value: number) => view.rerender(field(value)),
    // blur() が実際に onBlur を呼ぶよう、イベントの発火ではなくフォーカスを移す
    focus: () => act(() => input.focus()),
    blur: () => act(() => input.blur()),
    type: (text: string) => fireEvent.change(input, { target: { value: text } }),
    press: (key: string, shiftKey = false) => fireEvent.keyDown(input, { key, shiftKey }),
  };
}

describe("NumberField", () => {
  it("Enter で 1 回だけ確定してフォーカスを外す", () => {
    const f = setup();
    f.focus();
    f.type("42");
    f.press("Enter");
    expect(f.onCommit.mock.calls).toEqual([[42]]);
    expect(document.activeElement).not.toBe(f.input);
    expect(f.input.value).toBe("42");
  });

  it("Esc は入力途中の値を確定せず元の値に戻す", () => {
    const f = setup();
    f.focus();
    f.type("42");
    f.press("Escape");
    expect(f.onCommit).not.toHaveBeenCalled();
    expect(document.activeElement).not.toBe(f.input);
    expect(f.input.value).toBe("10");
  });

  it("Esc で取り消した後の入力は確定できる", () => {
    const f = setup();
    f.focus();
    f.type("42");
    f.press("Escape");
    f.focus();
    f.type("55");
    f.press("Enter");
    expect(f.onCommit.mock.calls).toEqual([[55]]);
  });

  it("フォーカスを外すと範囲内に収めて確定する", () => {
    const f = setup();
    f.focus();
    f.type("999");
    f.blur();
    expect(f.onCommit.mock.calls).toEqual([[100]]);
    expect(f.input.value).toBe("100");
  });

  it("全角数字は半角に直して確定する", () => {
    const f = setup();
    f.focus();
    f.type("４２");
    f.press("Enter");
    expect(f.onCommit.mock.calls).toEqual([[42]]);
    expect(f.input.value).toBe("42");
  });

  it.each(["Enter", "Escape", "ArrowUp", "ArrowDown"])("日本語入力の変換中の %s は無視する", (key) => {
    const f = setup();
    f.focus();
    f.type("４２");
    fireEvent.keyDown(f.input, { key, isComposing: true });
    expect(f.onCommit).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(f.input);
    expect(f.input.value).toBe("４２");
  });

  it("数値でない入力は確定せず元の値に戻す", () => {
    const f = setup();
    f.focus();
    f.type("abc");
    f.press("Enter");
    expect(f.onCommit).not.toHaveBeenCalled();
    expect(f.input.value).toBe("10");
  });

  it.each([
    ["ArrowUp", false, 11],
    ["ArrowDown", false, 9],
    ["ArrowUp", true, 20],
    ["ArrowDown", true, 0],
  ])("%s (Shift: %s) で %i を確定する", (key, shiftKey, expected) => {
    const f = setup();
    f.focus();
    f.press(key, shiftKey);
    expect(f.onCommit.mock.calls).toEqual([[expected]]);
    expect(f.input.value).toBe(String(expected));
  });

  it.each([
    ["50", "ArrowUp", false, 51],
    ["50", "ArrowDown", true, 40],
    ["999", "ArrowDown", false, 99],
    ["abc", "ArrowUp", false, 11],
  ])("入力途中の %s で %s (Shift: %s) を押すと %i を確定する", (text, key, shiftKey, expected) => {
    const f = setup();
    f.focus();
    f.type(text);
    f.press(key, shiftKey);
    expect(f.onCommit.mock.calls).toEqual([[expected]]);
    expect(f.input.value).toBe(String(expected));
  });

  it("入力途中の値を増減して現在の値になる場合は確定しない", () => {
    const f = setup();
    f.focus();
    f.type("11");
    f.press("ArrowDown");
    expect(f.onCommit).not.toHaveBeenCalled();
    expect(f.input.value).toBe("10");
  });

  it("入力中に外から値が変わっても入力途中の文字列を保つ", () => {
    const f = setup();
    f.focus();
    f.type("4");
    f.rerender(70);
    expect(f.input.value).toBe("4");
  });

  it("フォーカスが無ければ外からの値の変更を表示する", () => {
    const f = setup();
    f.rerender(70);
    expect(f.input.value).toBe("70");
  });
});

describe("Slider", () => {
  function setupSlider() {
    const onChange = vi.fn<(value: number, live: boolean) => void>();
    render(<Slider label="許容度" value={10} min={0} max={100} onChange={onChange} />);
    return { range: screen.getByRole<HTMLInputElement>("slider"), onChange };
  }

  it("ドラッグ中は live で送り、離したときに確定する", () => {
    const { range, onChange } = setupSlider();
    fireEvent.pointerDown(range);
    fireEvent.change(range, { target: { value: "30" } });
    expect(range.value).toBe("30");
    fireEvent.pointerUp(range);
    // pointerup に続く lostpointercapture では二重に確定しない
    fireEvent.lostPointerCapture(range);
    expect(onChange.mock.calls).toEqual([
      [30, true],
      [30, false],
    ]);
  });

  it("ドラッグ以外の変更はそのまま確定する", () => {
    const { range, onChange } = setupSlider();
    fireEvent.change(range, { target: { value: "11" } });
    expect(onChange.mock.calls).toEqual([[11, false]]);
  });
});

describe("Segmented", () => {
  it("選択中を示し、押した値を通知する", () => {
    const onChange = vi.fn<(value: "a" | "b") => void>();
    const options = [
      { value: "a" as const, label: "A" },
      { value: "b" as const, label: "B" },
    ];
    render(<Segmented label="種類" value="a" options={options} onChange={onChange} />);
    expect(screen.getByRole("radio", { name: "A" }).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("radio", { name: "B" }));
    expect(onChange.mock.calls).toEqual([["b"]]);
  });
});

describe("Section", () => {
  const section = (
    <Section title="詳細" collapsible defaultOpen={false} storageKey="key" summary="要約">
      中身
    </Section>
  );

  it("開閉状態を覚えて次の表示に使う", () => {
    render(section);
    expect(screen.queryByText("中身")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /詳細/ }));
    expect(screen.queryByText("中身")).not.toBeNull();
    cleanup();
    render(section);
    expect(screen.queryByText("中身")).not.toBeNull();
  });
});
