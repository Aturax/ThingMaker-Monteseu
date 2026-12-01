/**
 * The crew widget: ThingMaker's sessions in a small always-on-top window in
 * a corner of the screen (Settings › Notifications › Desktop widget).
 *
 * It is a second window of the same bundle, so it holds no sessions of its
 * own: it shows the digest the main window publishes (crew.rs) and asks the
 * main window to open a session when a row is clicked. It folds into a pill
 * that keeps the most urgent state in sight.
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CREW_EVENT, type CrewDigest, type CrewDigestSession } from "@thingmaker/contracts";
import { api } from "../ipc";
import { t } from "../i18n";
import { botState, stateLabel } from "../crewOverview";
import { TinyBot } from "./TinyBot";

const FOLDED_KEY = "thingmaker.crew.folded";
/** What the main window reads as "show Home" rather than a session. */
const HOME = "home";

function remembered(): boolean {
  try {
    return localStorage.getItem(FOLDED_KEY) === "true";
  } catch {
    return false;
  }
}

/** The headline of a digest, most urgent first. */
export function crewHeadline(digest: CrewDigest | null): { tone: "needs" | "failed" | "working" | "turn" | "idle"; text: string } {
  const counts = digest?.counts;
  if (!counts) return { tone: "idle", text: t("No sessions open") };
  const needs = counts.needs + counts.failed;
  if (needs > 0) return { tone: counts.needs > 0 ? "needs" : "failed", text: needs === 1 ? t("1 needs you") : t("{n} need you", { n: needs }) };
  if (counts.turn > 0) return { tone: "turn", text: counts.turn === 1 ? t("Your turn") : t("{n} waiting on your reply", { n: counts.turn }) };
  if (counts.working > 0) return { tone: "working", text: t("{n} working", { n: counts.working }) };
  return { tone: "idle", text: counts.idle > 0 ? t("{n} idle", { n: counts.idle }) : t("No sessions open") };
}

export function CrewWidget() {
  const [digest, setDigest] = useState<CrewDigest | null>(null);
  const [folded, setFolded] = useState(remembered);
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    document.documentElement.classList.add("crew-widget-window");
    void api.crewSummary().then((latest) => latest && setDigest(latest)).catch(() => undefined);
    const stop = listen<CrewDigest>(CREW_EVENT, (event) => setDigest(event.payload));
    return () => void stop.then((unlisten) => unlisten());
  }, []);

  useEffect(() => {
    try {
      localStorage.setItem(FOLDED_KEY, String(folded));
    } catch {
      // Remembering is a convenience.
    }
  }, [folded]);

  // The window is as tall as what it shows, and stays in its corner.
  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    const fit = () => void api.crewWidgetFit(Math.ceil(element.getBoundingClientRect().height)).catch(() => undefined);
    fit();
    const observer = new ResizeObserver(fit);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const headline = crewHeadline(digest);
  const sessions = digest?.sessions ?? [];
  const total = digest ? Object.values(digest.counts).reduce((sum, n) => sum + n, 0) : 0;

  if (folded) {
    return (
      <div className="crew-widget" ref={root}>
        {/* Dragged anywhere on its face; the arrow, or a double-click, opens it. */}
        <div className={`crew-pill crew-pill-${headline.tone}`} data-tauri-drag-region onDoubleClick={() => setFolded(false)} title={t("Drag to move it")}>
          <span className="crew-pill-bots" data-tauri-drag-region>
            {sessions.slice(0, 4).map((session) => (
              <TinyBot key={session.id} provider={session.provider} size={16} state={botState(session.state)} />
            ))}
          </span>
          <span className="crew-pill-text" data-tauri-drag-region>
            {headline.text}
          </span>
          <button aria-label={t("Show the crew: {summary}", { summary: headline.text })} className="icon-button icon-button-xs crew-pill-open" onClick={() => setFolded(false)} title={t("Show the crew")} type="button">
            <svg aria-hidden="true" fill="none" height="14" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.9" viewBox="0 0 24 24" width="14">
              <path d="M6 9l6 6 6-6" />
            </svg>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="crew-widget" ref={root}>
      {/* The header is the handle: drag it to put the widget anywhere. */}
      <header className="crew-widget-head" data-tauri-drag-region title={t("Drag to move it")}>
        <button className="crew-widget-title" onClick={() => void api.crewOpen(HOME).catch(() => undefined)} title={t("Open Home in ThingMaker")} type="button">
          <img alt="" className="crew-widget-logo" draggable={false} src={`${import.meta.env.BASE_URL}thingmaker-icon.png`} />
          <span>{t("Crew")}</span>
          <span className="crew-widget-count">{total}</span>
        </button>
        <span className="crew-widget-grip" data-tauri-drag-region />
        <button aria-label={t("Fold the widget")} className="icon-button icon-button-xs" onClick={() => setFolded(true)} title={t("Fold the widget")} type="button">
          <svg aria-hidden="true" fill="none" height="14" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.9" viewBox="0 0 24 24" width="14">
            <path d="M6 15l6-6 6 6" />
          </svg>
        </button>
      </header>
      {sessions.length === 0 ? (
        <p className="crew-widget-empty">{t("No sessions open")}</p>
      ) : (
        <ul className="crew-widget-list">
          {sessions.map((session) => (
            <CrewWidgetRow key={session.id} session={session} />
          ))}
        </ul>
      )}
      {total > sessions.length && <p className="crew-widget-more">{t("+ {n} more in ThingMaker", { n: total - sessions.length })}</p>}
    </div>
  );
}

function CrewWidgetRow({ session }: { session: CrewDigestSession }) {
  const percent = session.total ? Math.round((session.done / session.total) * 100) : 0;
  return (
    <li>
      <button className={`crew-widget-row crew-widget-row-${session.state}`} onClick={() => void api.crewOpen(session.id).catch(() => undefined)} title={`${session.project} · ${stateLabel(session.state)}`} type="button">
        <span className="crew-widget-bot">
          <TinyBot provider={session.provider} size={26} state={botState(session.state)} />
          <span className={`crew-dot crew-dot-${session.state}`} />
        </span>
        <span className="crew-widget-text">
          <span className="crew-widget-name">{session.title}</span>
          <span className={`crew-widget-line crew-line-${session.state}`}>{session.line}</span>
          {session.total > 0 && (
            <span className="crew-widget-plan">
              <span className="crew-bar" aria-hidden="true">
                <span className={`crew-bar-fill ${percent === 100 ? "crew-bar-done" : ""}`} style={{ width: `${percent}%` }} />
              </span>
              <span className="crew-widget-count">
                {session.done}/{session.total}
              </span>
            </span>
          )}
        </span>
      </button>
    </li>
  );
}
