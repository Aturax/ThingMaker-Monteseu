/**
 * Home: every open session at a glance, the most urgent first. Each card says
 * who runs it, what it is doing in one line, how far its plan has got and who
 * is helping; selecting one shows its plan, its last command, its crew and
 * what the workspace's trust decided for it. Opened from the house button at
 * the top of the sidebar.
 *
 * Nothing here can approve or deny anything: permission requests are
 * answered by the workspace's trust, so the cards only report them.
 */
import { useEffect, useMemo, useState } from "react";
import { botState, crewCards, sinceLabel, stateLabel, type CrewCard } from "../crewOverview";
import { t } from "../i18n";
import { isWorkerIn, sessionTitle, useStore } from "../store";
import { IS_REMOTE } from "../remote/mode";
import { IconBranch } from "./icons";
import { TinyBot } from "./TinyBot";

type Filter = "all" | "needs" | "working" | "turn";

/** The cards for every open session, recomputed as the store moves. */
export function useCrewCards(): CrewCard[] {
  const sessions = useStore((s) => s.sessions);
  const records = useStore((s) => s.records);
  const workspaces = useStore((s) => s.workspaces);
  const repoInfo = useStore((s) => s.repoInfo);
  const jobs = useStore((s) => s.jobs);
  const teams = useStore((s) => s.teams);
  const quickChats = useStore((s) => s.quickChats);
  const notes = useStore((s) => s.crewNotes);
  return useMemo(
    () =>
      crewCards({
        sessions,
        records,
        workspaces,
        repoInfo,
        jobs,
        teams,
        notes,
        quickWorkspaceIds: new Set(quickChats.map((chat) => chat.workspaceId)),
        isWorker: (id, session) => isWorkerIn({ jobs, records }, id, session),
        title: (session) => sessionTitle(session, records[session.workspaceId]),
      }),
    [sessions, records, workspaces, repoInfo, jobs, teams, quickChats, notes],
  );
}

const GROUPS: { id: Filter | "idle"; states: CrewCard["state"][]; label: () => string }[] = [
  { id: "needs", states: ["needs", "failed"], label: () => t("Needs you") },
  { id: "working", states: ["working"], label: () => t("Working") },
  { id: "turn", states: ["turn"], label: () => t("Your turn") },
  { id: "idle", states: ["idle"], label: () => t("Idle") },
];

export function HomeView() {
  const cards = useCrewCards();
  const settings = useStore((s) => s.settings);
  const saveSettings = useStore((s) => s.saveSettings);
  const setView = useStore((s) => s.setView);
  const selectSession = useStore((s) => s.selectSession);
  const setSessionTab = useStore((s) => s.setSessionTab);
  const [filter, setFilter] = useState<Filter>("all");
  const [selected, setSelected] = useState<string | null>(null);
  const [showIdle, setShowIdle] = useState(false);
  const [now, setNow] = useState(Date.now());

  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, []);

  const count = (states: CrewCard["state"][]) => cards.filter((card) => states.includes(card.state)).length;
  const counts = { needs: count(["needs", "failed"]), working: count(["working"]), turn: count(["turn"]), idle: count(["idle"]) };
  const projects = new Set(cards.map((card) => card.workspaceId)).size;
  const detail = cards.find((card) => card.id === selected) ?? null;
  const chimeOn = settings?.crewChime !== false;

  const open = (card: CrewCard) => {
    selectSession(card.id);
    if (card.state === "needs") setSessionTab("odyssey");
  };

  const chips: { id: Filter; label: string; n: number }[] = [
    { id: "all", label: t("All"), n: cards.length },
    { id: "needs", label: t("Needs you"), n: counts.needs },
    { id: "working", label: t("Working"), n: counts.working },
    { id: "turn", label: t("Your turn"), n: counts.turn },
  ];

  return (
    <div className="crew-home">
      <div className="crew-home-main">
        <header className="crew-home-head">
          <div className="crew-home-heading">
            <h1>{t("Your crew")}</h1>
            <p className="muted">
              {cards.length === 0
                ? t("No sessions are open.")
                : t("{sessions} sessions in {projects} projects · {working} working · {needs} need you · {turn} waiting on your reply", {
                    sessions: cards.length,
                    projects,
                    working: counts.working,
                    needs: counts.needs,
                    turn: counts.turn,
                  })}
            </p>
          </div>
          {!IS_REMOTE && settings && (
            <div className="crew-home-actions">
              <button
                aria-pressed={chimeOn}
                className="set-button crew-chime"
                onClick={() => void saveSettings({ ...settings, crewChime: !chimeOn })}
                title={t("A short chime when a session needs you or finishes its turn, except during quiet hours")}
                type="button"
              >
                <IconBell off={!chimeOn} />
                {chimeOn ? t("Chime on") : t("Chime off")}
              </button>
              <button className="set-button" onClick={() => setView({ kind: "settings", tab: "notifications" })} title={t("Show your crew in a small window on top of other apps")} type="button">
                <IconWidget />
                {t("Desktop widget")}
              </button>
            </div>
          )}
        </header>

        {cards.length > 0 && (
          <div aria-label={t("Show")} className="crew-chips" role="group">
            {chips.map((chip) => (
              <button aria-pressed={filter === chip.id} className={`crew-chip ${chip.id === "needs" && chip.n > 0 ? "crew-chip-alert" : ""}`} key={chip.id} onClick={() => setFilter(chip.id)} type="button">
                {chip.label}
                <span className="crew-chip-count">{chip.n}</span>
              </button>
            ))}
          </div>
        )}

        {cards.length === 0 && (
          <div className="crew-empty">
            <TinyBot provider="claude" size={44} state="idle" />
            <p className="muted">{t("Start a session from a project and it shows up here, with what it is doing and how far it has got.")}</p>
          </div>
        )}

        {GROUPS.filter((group) => filter === "all" || group.id === filter).map((group) => {
          const members = cards.filter((card) => group.states.includes(card.state));
          if (members.length === 0) return null;
          const folded = group.id === "idle" && !showIdle;
          return (
            <section aria-label={group.label()} className="crew-group" key={group.id}>
              <h2 className="crew-group-title">
                {group.label()} · {members.length}
                {group.id === "idle" && (
                  <button className="set-link" onClick={() => setShowIdle(!showIdle)} type="button">
                    {showIdle ? t("Hide") : t("Show")}
                  </button>
                )}
              </h2>
              {!folded && (
                <div className="crew-grid">
                  {members.map((card) => (
                    <CrewCardView card={card} key={card.id} now={now} onOpen={() => open(card)} onSelect={() => setSelected(selected === card.id ? null : card.id)} selected={selected === card.id} />
                  ))}
                </div>
              )}
            </section>
          );
        })}
      </div>

      {detail && <CrewDetail card={detail} onClose={() => setSelected(null)} onOpen={() => open(detail)} />}
    </div>
  );
}

function CrewCardView({ card, selected, now, onSelect, onOpen }: { card: CrewCard; selected: boolean; now: number; onSelect: () => void; onOpen: () => void }) {
  const percent = card.total ? Math.round((card.done / card.total) * 100) : 0;
  return (
    <button
      aria-pressed={selected}
      className={`crew-card crew-card-${card.state} ${selected ? "selected" : ""}`}
      onClick={onSelect}
      onDoubleClick={onOpen}
      title={t("Click for details, double-click to open")}
      type="button"
    >
      <span className="crew-card-bot">
        <TinyBot provider={card.provider} size={42} state={botState(card.state)} title={card.providerLabel} />
      </span>
      <span className="crew-card-body">
        <span className="crew-card-top">
          <span className="crew-card-provider">{card.providerLabel}</span>
          <span className="crew-card-since">{sinceLabel(card.since, now)}</span>
        </span>
        <span className="crew-card-title">{card.title}</span>
        <span className="crew-card-where mono">
          <span>{card.project}</span>
          {card.branch && (
            <>
              <IconBranch size={12} />
              <span className="crew-card-branch">{card.branch}</span>
            </>
          )}
        </span>
        <span className="crew-card-status">
          <span className={`crew-dot crew-dot-${card.state}`} />
          <span className="crew-card-state">{stateLabel(card.state)}</span>
          <span className="crew-card-line">{card.line}</span>
        </span>
        {card.total > 0 && (
          <span className="crew-card-plan">
            <span className="crew-card-count">
              {card.done}/{card.total}
            </span>
            <span className="crew-bar" aria-hidden="true">
              <span className={`crew-bar-fill ${percent === 100 ? "crew-bar-done" : ""}`} style={{ width: `${percent}%` }} />
            </span>
            {card.step && card.step !== card.line && card.done < card.total && <span className="crew-card-step">{card.step}</span>}
          </span>
        )}
        {card.team.length > 1 && (
          <span className="crew-card-team">
            {card.team.slice(0, 6).map((member, index) => (
              <span className="crew-card-face" key={index}>
                <TinyBot provider={member.provider} size={18} state={member.working ? "working" : "idle"} />
              </span>
            ))}
            <span className="crew-card-team-label">
              {card.helpers === 0 ? t("Lead and team, resting") : card.helpers === 1 ? t("Lead + 1 helper working") : t("Lead + {n} helpers working", { n: card.helpers })}
            </span>
          </span>
        )}
        {card.note && <span className="crew-card-note">{card.note}</span>}
      </span>
    </button>
  );
}

function CrewDetail({ card, onOpen, onClose }: { card: CrewCard; onOpen: () => void; onClose: () => void }) {
  return (
    <aside aria-label={t("Session details")} className="crew-detail">
      <div className="crew-detail-head">
        <TinyBot provider={card.provider} size={56} state={botState(card.state)} />
        <div className="crew-detail-titles">
          <span className="muted small">{card.providerLabel}</span>
          <strong>{card.title}</strong>
          <span className="mono muted small crew-detail-where">
            {card.project}
            {card.branch ? ` · ${card.branch}` : ""}
          </span>
        </div>
        <button aria-label={t("Close")} className="icon-button icon-button-xs" onClick={onClose} type="button">
          ×
        </button>
      </div>

      <p className="crew-detail-line">
        <span className={`crew-dot crew-dot-${card.state}`} /> <strong>{stateLabel(card.state)}</strong> · {card.line}
      </p>
      {card.note && <p className="crew-card-note">{card.note}</p>}

      {card.plan.length > 0 && (
        <section>
          <h3>
            {t("Plan")} · {card.done}/{card.total}
          </h3>
          <ul className="crew-plan">
            {card.plan.map((entry, index) => (
              <li className={`crew-plan-${entry.status === "completed" ? "done" : entry.status === "in_progress" ? "now" : "todo"}`} key={index}>
                {entry.content}
              </li>
            ))}
          </ul>
        </section>
      )}

      {card.command && (
        <section>
          <h3>{t("Last command")}</h3>
          <pre className="crew-command">{card.command}</pre>
        </section>
      )}

      {card.decisions.length > 0 && (
        <section>
          <h3>{t("Decided automatically")}</h3>
          <ul className="crew-decisions">
            {card.decisions.map((decision, index) => (
              <li className={decision.decision === "allowed" ? "" : "crew-decision-no"} key={index}>
                <span>{decision.decision === "allowed" ? t("Allowed") : t("Not allowed")}</span>
                <span className="crew-decision-title">{decision.title}</span>
              </li>
            ))}
          </ul>
          <p className="muted small">{t("ThingMaker answers permission requests from the project's trust. Nothing here waits for you.")}</p>
        </section>
      )}

      <div className="crew-detail-actions">
        <button className="send-button" onClick={onOpen} type="button">
          {card.state === "needs" ? t("Answer in Big Thing") : t("Open session")}
        </button>
      </div>
    </aside>
  );
}

function IconBell({ off }: { off: boolean }) {
  return (
    <svg aria-hidden="true" fill="none" height="15" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.75" viewBox="0 0 24 24" width="15">
      {off ? <path d="M6 8a6 6 0 0 1 9.3-5M18 8c0 7 3 8 3 8H8M10.3 21a1.94 1.94 0 0 0 3.4 0M3 3l18 18" /> : <path d="M6 8a6 6 0 1 1 12 0c0 7 3 8 3 8H3s3-1 3-8M10.3 21a1.94 1.94 0 0 0 3.4 0" />}
    </svg>
  );
}

function IconWidget() {
  return (
    <svg aria-hidden="true" fill="none" height="15" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.75" viewBox="0 0 24 24" width="15">
      <rect height="18" rx="2.5" width="18" x="3" y="3" />
      <rect height="7" rx="1.2" width="6.5" x="12" y="5.5" />
    </svg>
  );
}
