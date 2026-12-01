/**
 * Shows the zoom level for a few seconds after it changes, with a button back
 * to 100%. Pointing at it keeps it up; it fades once the pointer leaves.
 */
import { useEffect, useRef, useState } from "react";
import { t } from "../i18n";
import { MOD_KEY } from "../setupProgress";
import { resetZoom, useZoom } from "../zoom";
import { IconSearch } from "./icons";

/** How long it stays after a change, and after the pointer leaves it. */
export const ZOOM_INDICATOR_MS = { shown: 3000, afterHover: 1500 };

export function ZoomIndicator() {
  const { level, changes } = useZoom();
  const [shown, setShown] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const hideIn = (ms: number) => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => setShown(false), ms);
  };

  useEffect(() => {
    if (changes === 0) return;
    setShown(true);
    hideIn(ZOOM_INDICATOR_MS.shown);
  }, [changes]);

  useEffect(() => () => {
    if (timer.current) clearTimeout(timer.current);
  }, []);

  if (changes === 0) return null;
  const percent = `${Math.round(level * 100)}%`;
  return (
    <div
      aria-hidden={!shown}
      className={`zoom-indicator${shown ? " zoom-indicator-on" : ""}`}
      onMouseEnter={() => {
        if (timer.current) clearTimeout(timer.current);
      }}
      onMouseLeave={() => hideIn(ZOOM_INDICATOR_MS.afterHover)}
    >
      <IconSearch size={15} />
      <span aria-live="polite" className="zoom-indicator-level" role="status" title={t("Zoom")}>
        {percent}
      </span>
      {level !== 1 && (
        <button className="zoom-indicator-reset" onClick={resetZoom} tabIndex={shown ? 0 : -1} title={t("Back to 100% ({key})", { key: `${MOD_KEY}0` })} type="button">
          {t("Reset")}
        </button>
      )}
    </div>
  );
}
