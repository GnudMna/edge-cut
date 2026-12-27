// メニュー・ポップオーバー・ダイアログ

import { type ReactNode, useEffect, useRef } from "react";

import { Icon, type IconName } from "./Icon";

/**
 * `isFront` が真のときだけ Esc を受け取り、ほかのリスナーへ渡さず `onClose` を呼ぶ
 *
 * 長押しのキーリピートは無視する (1 回の操作で下の重なりまで閉じないようにする)。
 * 日本語入力の変換中の Esc は変換の取り消しなので、IME に任せる
 *
 * `stopPropagation` は同じ `window` に登録したリスナーを止めず、リスナーの呼び出し順も登録し直すたびに変わる。
 * そのため、手前でない側は自分から無視し、手前の側は `stopImmediatePropagation` で後続を止める
 * (閉じた直後に DOM から消えると、下のダイアログが最前面と判定されるため)
 */
function listenEscape(isFront: () => boolean, onClose: () => void): () => void {
  const onKey = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || e.repeat || e.isComposing || !isFront()) return;
    e.stopImmediatePropagation();
    onClose();
  };
  window.addEventListener("keydown", onKey, true);
  return () => window.removeEventListener("keydown", onKey, true);
}

/** 外側のクリックと Esc で閉じる (Esc はダイアログが開いていれば受け取らない) */
function useDismiss(open: boolean, onClose: () => void, ref: React.RefObject<HTMLElement | null>) {
  useEffect(() => {
    if (!open) return;
    const onPointer = (e: PointerEvent) => {
      if (!ref.current || ref.current.contains(e.target as Node)) return;
      // 閉じると入力欄が取り除かれて onBlur が呼ばれないため、先にフォーカスを外して入力中の値を確定させる
      const active = document.activeElement;
      if (active instanceof HTMLElement && ref.current.contains(active)) active.blur();
      onClose();
    };
    const unlistenEscape = listenEscape(() => topDialog() === undefined, onClose);
    window.addEventListener("pointerdown", onPointer, true);
    window.addEventListener("blur", onClose);
    return () => {
      window.removeEventListener("pointerdown", onPointer, true);
      unlistenEscape();
      window.removeEventListener("blur", onClose);
    };
  }, [open, onClose, ref]);
}

// ======================================================================
// ポップオーバー
// ======================================================================
interface PopoverProps {
  open: boolean;
  onClose: () => void;
  anchor: ReactNode;
  children: ReactNode;
  align?: "start" | "end";
  className?: string;
}

/** 基準の部品の下に開く浮いた枠 */
export function Popover({ open, onClose, anchor, children, align = "start", className }: PopoverProps) {
  const ref = useRef<HTMLDivElement>(null);
  useDismiss(open, onClose, ref);
  return (
    <div className="popover-anchor" ref={ref}>
      {anchor}
      {open && <div className={`popover popover-${align} ${className ?? ""}`}>{children}</div>}
    </div>
  );
}

// ======================================================================
// メニュー
// ======================================================================
export interface MenuItem {
  icon?: IconName;
  label: string;
  hint?: string;
  onSelect?: () => void;
  disabled?: boolean;
  checked?: boolean;
  separator?: boolean;
  note?: string;
}

interface MenuProps {
  items: MenuItem[];
  onClose: () => void;
}

export function MenuList({ items, onClose }: MenuProps) {
  return (
    <div className="menu" role="menu">
      {items.map((item, i) =>
        item.separator ? (
          <div key={`sep-${i}`} className="menu-separator" role="separator" />
        ) : item.onSelect ? (
          <button
            key={item.label}
            type="button"
            role={item.checked === undefined ? "menuitem" : "menuitemradio"}
            aria-checked={item.checked}
            className="menu-item"
            disabled={item.disabled}
            title={item.hint}
            onClick={() => {
              item.onSelect?.();
              onClose();
            }}
          >
            <span className="menu-icon">
              {item.checked ? <Icon name="check" size={14} /> : item.icon && <Icon name={item.icon} size={15} />}
            </span>
            <span className="menu-label">{item.label}</span>
            {item.note && <span className="menu-note">{item.note}</span>}
          </button>
        ) : (
          <div key={item.label} className="menu-caption">
            {item.label}
          </div>
        ),
      )}
    </div>
  );
}

// ======================================================================
// ダイアログ
// ======================================================================
interface DialogProps {
  title: string;
  icon?: IconName;
  tone?: "default" | "danger" | "warn" | "success";
  children: ReactNode;
  actions: ReactNode;
  /** Esc・背景クリックで閉じる。`undefined` のときは閉じられない */
  onClose?: (() => void) | undefined;
  wide?: boolean;
  /** 値が変わるとフォーカスし直す。開いたままボタンが入れ替わるダイアログで指定する */
  focusKey?: string;
}

/** 重なっているうち最前面 (文書順で最後) のダイアログ */
function topDialog(): Element | undefined {
  return Array.from(document.querySelectorAll(".dialog-backdrop > [role=dialog]")).pop();
}

/**
 * 最前面のダイアログ以外を `inert` にして、Tab などで背後へ移れないようにする
 *
 * ダイアログと並ぶ要素 (画面の本体と下に重なるダイアログ) が対象。ダイアログが無ければすべて解除する
 */
function syncInert(container: Element) {
  const top = topDialog()?.parentElement;
  for (const child of container.children) child.toggleAttribute("inert", top !== undefined && child !== top);
}

/** ダイアログの主ボタン (無ければ中止などの危険な操作を除く先頭のボタン) にフォーカスする */
function focusAction(dialog: Element) {
  // カンマ区切りのセレクタは文書順で一致するため、主ボタンを先に分けて探す
  // 無効なボタンはフォーカスできないため除く
  const find = (selector: string) => dialog.querySelector<HTMLButtonElement>(`.dialog-actions ${selector}:not(:disabled)`);
  (find(".btn-primary") ?? find(".btn:not(.btn-danger)"))?.focus();
}

export function Dialog({ title, icon, tone = "default", children, actions, onClose, wide, focusKey }: DialogProps) {
  const ref = useRef<HTMLDivElement>(null);
  // inert の中の要素はフォーカスできないため、フォーカスする処理より先に置く
  useEffect(() => {
    const container = ref.current?.parentElement?.parentElement;
    if (!container) return;
    syncInert(container);
    return () => {
      syncInert(container);
      // 閉じたら、下に残るダイアログへフォーカスを戻す
      const top = topDialog();
      if (top && !top.contains(document.activeElement)) focusAction(top);
    };
  }, []);
  useEffect(() => {
    // 下に重なっている間はフォーカスを奪わない (上のダイアログを Enter で操作できるようにする)
    if (ref.current && ref.current === topDialog()) focusAction(ref.current);
  }, [focusKey]);
  useEffect(() => {
    if (!onClose) return;
    return listenEscape(() => ref.current === topDialog(), onClose);
  }, [onClose]);

  return (
    <div className="dialog-backdrop" onPointerDown={(e) => e.target === e.currentTarget && onClose?.()}>
      <div className={`dialog${wide ? " dialog-wide" : ""}`} role="dialog" aria-modal="true" aria-label={title} ref={ref}>
        <header className="dialog-head">
          {icon && (
            <span className={`dialog-icon tone-${tone}`}>
              <Icon name={icon} size={18} />
            </span>
          )}
          <h2>{title}</h2>
          {onClose && (
            <button type="button" className="btn btn-ghost btn-icon btn-sm dialog-close" onClick={onClose} aria-label="閉じる">
              <Icon name="close" size={14} />
            </button>
          )}
        </header>
        <div className="dialog-body">{children}</div>
        <footer className="dialog-actions">{actions}</footer>
      </div>
    </div>
  );
}
