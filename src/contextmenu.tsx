import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import type { JSX, KeyboardEvent, ReactNode } from "react";
import "./contextmenu.css";

export type ContextMenuItem =
  | { kind: "separator"; id?: string }
  | {
      kind?: "item";
      id: string;
      label: string;
      icon?: ReactNode;
      shortcut?: string;
      disabled?: boolean;
      danger?: boolean;
      onSelect: () => void;
    };

export interface ContextMenuProps {
  x: number;
  y: number;
  items: ContextMenuItem[];
  onClose: () => void;
  label?: string;
}

export function ContextMenu({ x, y, items, onClose, label }: ContextMenuProps): JSX.Element {
  const menuRef = useRef<HTMLDivElement>(null);
  const closedRef = useRef(false);

  const close = useCallback(() => {
    if (closedRef.current) return;
    closedRef.current = true;
    onClose();
  }, [onClose]);

  // clamp into the viewport before paint
  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    el.style.left = `${x}px`;
    el.style.top = `${y}px`;
    const rect = el.getBoundingClientRect();
    if (x + rect.width > window.innerWidth - 8) {
      el.style.left = `${Math.max(8, window.innerWidth - rect.width - 8)}px`;
    }
    if (y + rect.height > window.innerHeight - 8) {
      el.style.top = `${Math.max(8, window.innerHeight - rect.height - 8)}px`;
    }
    el.focus();
  }, [x, y]);

  useEffect(() => {
    const onPointerDown = (e: MouseEvent) => {
      if (!menuRef.current?.contains(e.target as Node)) close();
    };
    const onScroll = () => close();
    const onResize = () => close();

    document.addEventListener("mousedown", onPointerDown, true);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onResize);
    return () => {
      document.removeEventListener("mousedown", onPointerDown, true);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onResize);
    };
  }, [close]);

  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
      return;
    }

    const buttons = Array.from(
      menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [],
    );
    if (buttons.length === 0) return;

    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    let target: HTMLButtonElement | undefined;

    switch (e.key) {
      case "ArrowDown":
        target = buttons[(current + 1) % buttons.length];
        break;
      case "ArrowUp":
        target = buttons[current <= 0 ? buttons.length - 1 : current - 1];
        break;
      case "Home":
        target = buttons[0];
        break;
      case "End":
        target = buttons[buttons.length - 1];
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        if (current >= 0) buttons[current].click();
        return;
      default:
        return;
    }

    e.preventDefault();
    target.focus();
  };

  return (
    <div
      ref={menuRef}
      role="menu"
      className="ctx-menu"
      aria-label={label ?? "Menu de contexto"}
      tabIndex={-1}
      style={{ left: x, top: y }}
      onKeyDown={handleKeyDown}
    >
      {items.map((item, i) =>
        item.kind === "separator" ? (
          <div key={item.id ?? `sep-${i}`} role="separator" className="ctx-sep" />
        ) : (
          <button
            key={item.id}
            type="button"
            role="menuitem"
            className={item.danger ? "ctx-item danger" : "ctx-item"}
            disabled={item.disabled}
            onClick={() => {
              item.onSelect();
              close();
            }}
            onMouseEnter={(e) => e.currentTarget.focus()}
          >
            {item.icon !== undefined && (
              <span className="ctx-icon" aria-hidden="true">
                {item.icon}
              </span>
            )}
            <span className="ctx-label">{item.label}</span>
            {item.shortcut !== undefined && <span className="ctx-shortcut">{item.shortcut}</span>}
          </button>
        ),
      )}
    </div>
  );
}
