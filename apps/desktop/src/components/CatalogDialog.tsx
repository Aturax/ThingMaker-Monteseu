/**
 * The modal the catalog screens open: labelled by its heading, focus moved
 * into it on open and kept inside while it is open, Escape and a click on
 * the backdrop close it, and focus goes back to what opened it.
 */
import { useEffect, useId, useRef, type ReactNode } from "react";
import { t } from "../i18n";
import { IconX } from "./icons";

const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

export function CatalogDialog({ title, onClose, children, footer, busy = false, wide = false }: { title: string; onClose: () => void; children: ReactNode; footer?: ReactNode; busy?: boolean; wide?: boolean }) {
  const titleId = useId();
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const blocked = useRef(busy);
  blocked.current = busy;

  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const first = panel.current?.querySelector<HTMLElement>("[data-autofocus]") ?? panel.current?.querySelector<HTMLElement>(FOCUSABLE);
    first?.focus();
    return () => opener?.focus();
  }, []);

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "Escape" && !blocked.current) {
      event.stopPropagation();
      close.current();
      return;
    }
    if (event.key !== "Tab" || !panel.current) return;
    const items = [...panel.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
    if (items.length === 0) return;
    const first = items[0]!;
    const last = items[items.length - 1]!;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <div className="modal-backdrop" onMouseDown={(event) => event.target === event.currentTarget && !blocked.current && close.current()} role="presentation">
      <div aria-labelledby={titleId} aria-modal="true" className={`modal catalog-dialog ${wide ? "modal-wide" : ""}`} onKeyDown={onKeyDown} ref={panel} role="dialog">
        <div className="catalog-dialog-head">
          <h2 id={titleId}>{title}</h2>
          <button aria-label={t("Close")} className="icon-button" disabled={busy} onClick={onClose} type="button">
            <IconX />
          </button>
        </div>
        <div className="catalog-dialog-body">{children}</div>
        {footer && <div className="row wrap catalog-dialog-foot">{footer}</div>}
      </div>
    </div>
  );
}
