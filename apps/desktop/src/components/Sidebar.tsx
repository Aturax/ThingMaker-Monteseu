import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { IS_REMOTE } from "../remote/mode";
import { useSharedAccountQuotas } from "../remote/accountQuotaShare";
import { PhoneAppSettings } from "../remote/PhoneAppSettings";
import type { Provider, QuickChat, UsageSnapshot } from "@thingmaker/contracts";
import { PROVIDERS, PROVIDER_LABELS } from "@thingmaker/contracts";
import { useStore, sessionTitle, basenameOf as basename, isWorkerIn, sessionContinuation } from "../store";
import { jobAttention } from "../team";
import { api } from "../ipc";
import { ProviderBadge } from "./ProviderMark";
import { NavArrows } from "./TopBar";
import { pairWindows, UsageMeter, type WindowPair } from "./UsageMeter";
import { ProviderLogo } from "./ProviderLogo";
import { accountName } from "./ProviderAccounts";
import { WipeDialog } from "./WipeDialog";
import { RenameFolderDialog } from "./RenameFolderDialog";
import { t } from "../i18n";
import {
  IconChevron,
  IconDots,
  IconFolder,
  IconFolderOpen,
  IconGear,
  IconAgents,
  IconKey,
  IconPin,
  IconPinFilled,
  IconPlus,
  IconRefresh,
  IconQuickChat,
  IconHome,
  IconSidebar,
  IconTemporaryChat,
  IconX,
} from "./icons";

function AttentionDot({ kind, running, exited }: { kind: string; running: boolean; exited: boolean }) {
  const title =
    kind === "needs_input" ? t("needs your input") : kind === "completed" ? t("finished") : kind === "failed" ? t("failed or exited") : running ? t("running") : exited ? t("exited") : t("idle");
  const cls = kind !== "none" ? `dot dot-${kind}` : running ? "dot dot-running" : exited ? "dot dot-exited" : "dot dot-idle";
  return <span aria-label={title} className={cls} title={title} />;
}

/** Untitled sessions read "New Session…" until they get a name, never a raw id. */
function storedLabel(id: string, title: string | undefined): string {
  if (title && title !== id) return title;
  return t("New Session…");
}

export function relative(iso: string | undefined): string {
  if (!iso) return "";
  const then = new Date(iso).getTime();
  if (Number.isNaN(then)) return "";
  const minutes = Math.round((Date.now() - then) / 60000);
  if (minutes < 1) return t("now");
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.round(minutes / 60);
  if (hours < 48) return `${hours}h`;
  return `${Math.round(hours / 24)}d`;
}

/** One session as the sidebar sees it, whether attached or only on disk. */
export type Row = {
  workspaceId: string;
  project: string;
  /** The agent's session id: the identity the pin and archive flags are keyed
   *  by. Null on a live session whose id the agent has not reported yet,
   *  which is the one case where pinning has nothing stable to write against. */
  id: string | null;
  /** Which subscription the session spends. */
  provider: Provider;
  label: string;
  /** Set when the session is attached; drives the live status dot. */
  liveId: string | null;
  attention: string;
  running: boolean;
  exited: boolean;
  updated: string | undefined;
  createdAt?: number;
  trusted: boolean;
  pinned: boolean;
  archived: boolean;
  /** The agent session id it is listed under: the orchestrator, for a worker
   *  a `delegate` opened; the session it was copied from, for a fork. */
  parent: string | null;
  /** A fork: a nested session of its own, not a worker. */
  fork: boolean;
};

type SessionMenuTarget = {
  row: Row;
  at: { x: number; y: number };
  trigger: HTMLButtonElement | null;
};

/** React key of a row. A Claude session's handle id is also its first agent id,
 *  so after a move to a new conversation the live row and the stored old one
 *  share an id: unprefixed, React would leave a stray copy on every refresh. */
function rowKey(row: Row): string {
  return row.liveId ? `live-${row.liveId}` : `stored-${row.id}`;
}

function sessionOrderKey(row: Row): string | null {
  return row.id === null ? null : JSON.stringify([row.workspaceId, row.id]);
}

function orderSessionRows(rows: Row[], stored: unknown, newestFirst = false): Row[] {
  if (!Array.isArray(stored) || stored.length === 0) return rows;
  const positions = new Map(stored.map((key, index) => [key, index]));
  const position = (row: Row) => positions.get(sessionOrderKey(row)) ?? (newestFirst ? -1 : stored.length);
  return [...rows].sort((a, b) => position(a) - position(b));
}

/** Siblings without a wrapper element: rows stay direct children of the list. */
function SessionGroup({ children }: { children: ReactNode }) {
  return <>{children}</>;
}

/** Workers and forks listed right under the session they belong to, at any
 *  depth (a fork of a fork); one whose parent is not in the list stands on
 *  its own. */
export function nestWorkers<T extends { id: string | null; parent: string | null }>(rows: T[]): T[] {
  const ids = new Set(rows.map((row) => row.id));
  const out: T[] = [];
  const placed = new Set<T>();
  const place = (row: T) => {
    if (placed.has(row)) return;
    placed.add(row);
    out.push(row);
    if (row.id) for (const child of rows) if (child.parent === row.id) place(child);
  };
  for (const row of rows) if (!(row.parent && ids.has(row.parent))) place(row);
  return out;
}

function SessionRow({
  row,
  showProject,
  onMenu,
  renaming,
  onRename,
  depth = 0,
}: {
  row: Row;
  showProject?: boolean;
  onMenu: (target: SessionMenuTarget) => void;
  renaming: boolean;
  onRename: (title: string | null) => void;
  /** How deep it is nested: under a session, a fork of a fork, … */
  depth?: number;
}) {
  const temporary = useStore((s) => s.quickChats.some((chat) => chat.workspaceId === row.workspaceId && chat.temporary));
  const view = useStore((s) => s.view);
  const selectSession = useStore((s) => s.selectSession);
  const openSession = useStore((s) => s.openSession);
  const pinSession = useStore((s) => s.pinSession);
  const sessionOrder = useStore((s) => s.sessionOrder);
  const [draft, setDraft] = useState(row.label);
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (renaming) {
      setDraft(row.label);
      input.current?.focus();
      input.current?.select();
    }
  }, [renaming, row.label]);

  const active = view.kind === "session" && row.liveId !== null && view.sessionId === row.liveId;
  const index = row.liveId ? sessionOrder.indexOf(row.liveId) : -1;
  const shortcut = index >= 0 && index < 9 ? ` (⌘${index + 1})` : "";
  const open = () => {
    if (row.liveId) selectSession(row.liveId);
    else if (row.id) void openSession(row.workspaceId, { mode: "resume", session_id: row.id });
  };

  if (renaming) {
    return (
      <li className="session-li">
        <form
          className="session-rename"
          onSubmit={(event) => {
            event.preventDefault();
            onRename(draft);
          }}
        >
          <input
            aria-label={t("Rename {name}", { name: row.label })}
            className="input session-rename-input"
            onBlur={() => onRename(draft)}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                onRename(null);
              }
            }}
            placeholder={t("Session name (blank restores the original)")}
            ref={input}
            value={draft}
          />
        </form>
      </li>
    );
  }

  return (
    <li
      className={`session-li ${row.archived ? "archived" : ""} ${depth > 0 ? (row.fork ? "session-nested" : "session-worker") : ""}`}
      style={depth > 0 ? { marginLeft: 14 * depth } : undefined}
      onContextMenu={(event) => {
        event.preventDefault();
        onMenu({
          row,
          at: { x: event.clientX, y: event.clientY },
          trigger: event.currentTarget.querySelector(".row-action[aria-haspopup]"),
        });
      }}
    >
      <button
        aria-current={active ? "page" : undefined}
        className={`session-row ${row.liveId ? "" : "stored"} ${active ? "selected" : ""}`}
        disabled={!row.liveId && !row.trusted}
        onClick={open}
        onKeyDown={(event) => {
          if (!row.id || (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))) return;
          event.preventDefault();
          const trigger = event.currentTarget;
          const { left, bottom } = trigger.getBoundingClientRect();
          onMenu({ row, at: { x: left, y: bottom }, trigger });
        }}
        // The row's room goes to the title; when it was last active shows on hover.
        title={[
          row.label,
          row.running ? t("Running") : row.exited ? t("Exited") : t("Last activity: {when}", { when: relative(row.updated) }),
          row.liveId ? `${row.id}${shortcut}` : row.trusted ? t("Resume {id}", { id: row.id ?? "" }) : t("Trust the workspace to resume"),
        ].join("\n")}
        type="button"
      >
        {/* The provider leads the row; an open session's state sits on its corner. */}
        <span className={`session-lead ${row.liveId ? "" : "session-lead-stored"}`}>
          <ProviderBadge provider={row.provider} title={t("Runs on {provider}", { provider: row.provider === "gemini" ? "Gemini (Antigravity)" : PROVIDER_LABELS[row.provider] })} />
          {row.liveId && <AttentionDot exited={row.exited} kind={row.attention} running={row.running} />}
        </span>
        <span className="session-label">
          <span className="sidebar-title">{row.label}</span>
          {temporary && (
            <span className="quick-temporary-mark" title={t("Temporary chat: deleted when ThingMaker quits")}>
              <IconTemporaryChat size={13} />
            </span>
          )}
          {showProject && <span className="session-project">{row.project}</span>}
        </span>
      </button>
      <span className="row-actions">
        <button
          aria-label={row.pinned ? t("Unpin {name}", { name: row.label }) : t("Pin {name}", { name: row.label })}
          aria-pressed={row.pinned}
          className={`icon-button icon-button-xs row-action ${row.pinned ? "row-action-on" : ""}`}
          disabled={row.id === null}
          onClick={() => row.id && void pinSession(row.workspaceId, row.id, !row.pinned)}
          title={row.id === null ? t("Waiting for the agent to report this session's id") : row.pinned ? t("Unpin from the top of the list") : t("Pin to the top of the list")}
          type="button"
        >
          {row.pinned ? <IconPinFilled size={14} /> : <IconPin size={14} />}
        </button>
        <button
          aria-haspopup="menu"
          aria-label={t("Actions for {name}", { name: row.label })}
          className="icon-button icon-button-xs row-action"
          disabled={row.id === null}
          onClick={(event) => {
            const trigger = event.currentTarget;
            const { right, bottom } = trigger.getBoundingClientRect();
            onMenu({ row, at: { x: right, y: bottom }, trigger });
          }}
          title={t("Rename, pin, open folder")}
          type="button"
        >
          <IconDots size={14} />
        </button>
      </span>
    </li>
  );
}

/** Right-click (or the ⋯ action) menu for one session row. */
/** A project's right-click menu. */
function ProjectMenu({ workspaceId, at, trigger, onClose, onWipe, onRemove, onRenameFolder, onMoveUp, onMoveDown, newestFirst, togglePlacement, archivedCount }: {
  workspaceId: string;
  at: { x: number; y: number };
  trigger: HTMLButtonElement | null;
  onClose: () => void;
  onWipe: () => void;
  onRemove: () => void;
  onRenameFolder: () => void;
  onMoveUp: (() => void) | undefined;
  onMoveDown: (() => void) | undefined;
  newestFirst: boolean;
  togglePlacement: () => void;
  archivedCount: number;
}) {
  const root = useStore((s) => s.workspaces.find((workspace) => workspace.id === workspaceId)?.canonicalRoot);
  const setError = useStore((s) => s.setError);
  const archivedShown = useStore((s) => s.expandedArchives[workspaceId] ?? false);
  const toggleArchiveList = useStore((s) => s.toggleArchiveList);
  const menu = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = menu.current;
    if (!element) return;
    element.style.left = `${Math.max(0, Math.min(at.x, window.innerWidth - element.offsetWidth))}px`;
    element.style.top = `${Math.max(0, Math.min(at.y, window.innerHeight - element.offsetHeight))}px`;
  }, [at, root, onMoveUp, onMoveDown]);
  useEffect(() => {
    menu.current?.querySelector<HTMLButtonElement>("button:enabled")?.focus();
    const onDown = (event: MouseEvent) => {
      if (!menu.current?.contains(event.target as Node)) onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
        trigger?.focus();
      }
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [onClose, trigger]);
  const act = (run: () => void) => () => {
    run();
    onClose();
  };
  return (
    <div className="context-menu project-menu" ref={menu} role="menu">
      {(onMoveUp || onMoveDown) && (
        <>
          <button className="context-item" disabled={!onMoveUp} onClick={onMoveUp && act(onMoveUp)} role="menuitem" type="button">
            {t("Move up")}
          </button>
          <button className="context-item" disabled={!onMoveDown} onClick={onMoveDown && act(onMoveDown)} role="menuitem" type="button">
            {t("Move down")}
          </button>
        </>
      )}
      <button aria-checked={newestFirst} className="context-item" onClick={act(togglePlacement)} role="menuitemcheckbox" type="button">
        {newestFirst && "✓ "}{t("New sessions at the top")}
      </button>
      <button
        className="context-item"
        disabled={archivedCount === 0 && !archivedShown}
        onClick={act(() => toggleArchiveList(workspaceId))}
        role="menuitem"
        title={archivedCount === 0 ? t("No archived sessions") : undefined}
        type="button"
      >
        {archivedShown ? t("Hide archived") : archivedCount > 0 ? t("Show archived ({count})", { count: archivedCount }) : t("Show archived")}
      </button>
      {root && (
        <button className="context-item" onClick={act(() => void api.revealInFinder(root).catch(setError))} role="menuitem" type="button">
          {t("Open folder")}
        </button>
      )}
      {root && !IS_REMOTE && (
        <button className="context-item" onClick={act(() => void api.openInTerminal(root).catch(setError))} role="menuitem" type="button">
          {t("Open in terminal")}
        </button>
      )}
      <button className="context-item" onClick={act(onRenameFolder)} role="menuitem" title={t("Rename the folder on disk; sessions and settings follow it")} type="button">
        {t("Rename folder…")}
      </button>
      <button className="context-item context-item-danger" onClick={act(onWipe)} role="menuitem" title={t("Permanently delete every Claude Code and Codex session ThingMaker ran in this project, from this computer")} type="button">
        {t("Wipe all sessions…")}
      </button>
      <button className="context-item" onClick={act(onRemove)} role="menuitem" type="button">
        {t("Remove from ThingMaker…")}
      </button>
    </div>
  );
}

export function RowMenu({ row, at, onClose, onRename, onMoveUp, onMoveDown, parentLabel, trigger }: {
  row: Row;
  at: { x: number; y: number };
  onClose: () => void;
  onRename?: () => void;
  onMoveUp?: (() => void) | undefined;
  onMoveDown?: (() => void) | undefined;
  parentLabel: string | null;
  trigger?: HTMLButtonElement | null;
}) {
  const pinSession = useStore((s) => s.pinSession);
  const archiveSession = useStore((s) => s.archiveSession);
  const forkSession = useStore((s) => s.forkSession);
  const nestSession = useStore((s) => s.nestSession);
  const stopAndArchive = useStore((s) => s.stopAndArchive);
  const stop = useStore((s) => s.stop);
  const running = useStore((s) => Boolean(row.liveId && s.sessions[row.liveId] && s.sessions[row.liveId]?.projection.process !== "exited"));
  const menu = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    const element = menu.current;
    if (!element) return;
    element.style.left = `${Math.max(0, Math.min(at.x, window.innerWidth - element.offsetWidth))}px`;
    element.style.top = `${Math.max(0, Math.min(at.y, window.innerHeight - element.offsetHeight))}px`;
  });

  useEffect(() => {
    menu.current?.querySelector<HTMLButtonElement>("button:enabled")?.focus();
    const onDown = (event: MouseEvent) => {
      if (!menu.current?.contains(event.target as Node)) onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        onClose();
        trigger?.focus();
      }
    };
    // Capture, so a click anywhere closes the menu before it activates a row.
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [at, onClose, trigger]);

  const act = (run: () => void) => () => {
    run();
    onClose();
  };
  // The folder the session works in.
  const root = useStore((s) => s.workspaces.find((workspace) => workspace.id === row.workspaceId)?.canonicalRoot);
  const setError = useStore((s) => s.setError);
  const quick = useStore((s) => s.quickChats.find((chat) => chat.workspaceId === row.workspaceId));
  // A running session handed a continuity archive can export it from here,
  // the notice above its composer being closable.
  const hasArchive = useStore((s) => !!row.liveId && !!sessionContinuation(s.sessions[row.liveId], s.continuations)?.archive);
  const exportContinuity = useStore((s) => s.exportContinuity);

  return (
    <div
      className="context-menu session-menu"
      ref={menu}
      role="menu"
    >
      {(onMoveUp || onMoveDown) && (
        <>
          <button className="context-item" disabled={!onMoveUp} onClick={onMoveUp && act(onMoveUp)} role="menuitem" type="button">
            {t("Move up")}
          </button>
          <button className="context-item" disabled={!onMoveDown} onClick={onMoveDown && act(onMoveDown)} role="menuitem" type="button">
            {t("Move down")}
          </button>
        </>
      )}
      {onRename && (
        <button className="context-item" onClick={act(onRename)} role="menuitem" type="button">
          {t("Rename…")}
        </button>
      )}
      {row.id && (
        <button
          className="context-item"
          onClick={act(() => row.id && void forkSession({ workspaceId: row.workspaceId, agentSessionId: row.id, provider: row.provider, ...(row.liveId ? { key: row.liveId } : {}) }))}
          role="menuitem"
          title={t("A copy of this conversation in a new session, nested under this one. This one stays as it is.")}
          type="button"
        >
          {t("Fork")}
        </button>
      )}
      {row.id && !quick && (
        <button
          className="context-item"
          onClick={act(() => row.id && void forkSession({ workspaceId: row.workspaceId, agentSessionId: row.id, provider: row.provider, ...(row.liveId ? { key: row.liveId } : {}) }, undefined, { worktree: true }))}
          role="menuitem"
          title={t("The same copy, working in a Git worktree of its own: a new branch from here, with your uncommitted changes carried over.")}
          type="button"
        >
          {t("Fork into a worktree")}
        </button>
      )}
      {row.id && row.fork && row.parent && (
        <button className="context-item" onClick={act(() => row.id && void nestSession(row.workspaceId, row.id, null))} role="menuitem" type="button">
          {parentLabel ? t("Move out of “{name}”", { name: parentLabel }) : t("Move out to the top level")}
        </button>
      )}
      <button className="context-item" onClick={act(() => row.id && void pinSession(row.workspaceId, row.id, !row.pinned))} role="menuitem" type="button">
        {row.pinned ? t("Unpin") : t("Pin to top")}
      </button>
      {running && row.liveId && (
        <button className="context-item" onClick={act(() => row.liveId && void stop(row.liveId))} role="menuitem" title={t("Stops its agent. The conversation stays in the list.")} type="button">
          {t("Stop session")}
        </button>
      )}
      {row.id && (
        <button
          className="context-item"
          onClick={act(() => row.id && void (row.archived ? archiveSession(row.workspaceId, row.id, false) : stopAndArchive(row.workspaceId, row.id, row.liveId ?? undefined)))}
          role="menuitem"
          title={row.archived ? undefined : row.liveId ? t("Stops this session and moves it to Archived. Its transcript stays on disk.") : t("Moves this session to Archived. Its transcript stays on disk.")}
          type="button"
        >
          {row.archived ? t("Restore") : t("Archive")}
        </button>
      )}
      {root && (
        <button className="context-item" onClick={act(() => void api.revealInFinder(root).catch(setError))} role="menuitem" type="button">
          {t("Open folder")}
        </button>
      )}
      {hasArchive && !IS_REMOTE && (
        <button className="context-item" onClick={act(() => row.liveId && void exportContinuity(row.liveId).catch(() => undefined))} role="menuitem" title={t("Save this conversation, with the earlier ones it continues, as Markdown")} type="button">
          {t("Export continuity…")}
        </button>
      )}
      {row.id && (
        <button className="context-item" onClick={act(() => void navigator.clipboard?.writeText(row.id as string))} role="menuitem" type="button">
          {t("Copy session id")}
        </button>
      )}
      {quick && !IS_REMOTE && <QuickChatItems onDone={onClose} quick={quick} />}
    </div>
  );
}

/** A quick chat's own items: Temporary, and Delete. */
function QuickChatItems({ quick, onDone }: { quick: QuickChat; onDone: () => void }) {
  const setQuickChatTemporary = useStore((s) => s.setQuickChatTemporary);
  const deleteQuickChat = useStore((s) => s.deleteQuickChat);
  return (
    <>
      <div className="context-sep" role="separator" />
      <button
        aria-checked={quick.temporary}
        className="context-item"
        onClick={() => {
          onDone();
          void setQuickChatTemporary(quick.workspaceId, !quick.temporary);
        }}
        role="menuitemcheckbox"
        title={t("A temporary chat is deleted, with its folder, when ThingMaker quits.")}
        type="button"
      >
        {quick.temporary ? t("Keep this chat") : t("Make temporary")}
      </button>
      <button
        className="context-item context-danger"
        onClick={() => {
          onDone();
          void deleteQuickChat(quick.workspaceId);
        }}
        role="menuitem"
        type="button"
      >
        {t("Delete chat…")}
      </button>
    </>
  );
}

/** The right-click menu of a quick chat that has no conversation yet. */
function QuickChatMenu({ workspaceId, at, onClose }: { workspaceId: string; at: { x: number; y: number }; onClose: () => void }) {
  const quick = useStore((s) => s.quickChats.find((chat) => chat.workspaceId === workspaceId));
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    menu.current?.querySelector<HTMLButtonElement>("button")?.focus();
    const onDown = (event: MouseEvent) => {
      if (!menu.current?.contains(event.target as Node)) onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [onClose]);
  if (!quick) return null;
  return (
    <div className="context-menu" ref={menu} role="menu" style={{ left: Math.min(at.x, window.innerWidth - 200), top: Math.min(at.y, window.innerHeight - 100) }}>
      <QuickChatItems onDone={onClose} quick={quick} />
    </div>
  );
}

/** The sidebar's width, its bounds and the default. */
const SIDEBAR_WIDTH = 300;
const SIDEBAR_MIN = 220;
const SIDEBAR_MAX = 520;

function clampWidth(width: unknown): number {
  const value = typeof width === "number" && Number.isFinite(width) ? width : SIDEBAR_WIDTH;
  return Math.round(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, value)));
}

/** The sidebar's right edge: drag to widen or narrow it, double-click for the default. */
function SidebarResizer({ width, onResize }: { width: number; onResize: (width: number, done: boolean) => void }) {
  const [dragging, setDragging] = useState(false);
  return (
    <div
      aria-label={t("Resize the sidebar")}
      aria-orientation="vertical"
      aria-valuemax={SIDEBAR_MAX}
      aria-valuemin={SIDEBAR_MIN}
      aria-valuenow={width}
      className={`sidebar-resizer ${dragging ? "dragging" : ""}`}
      onDoubleClick={() => onResize(SIDEBAR_WIDTH, true)}
      onKeyDown={(event) => {
        if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
          event.preventDefault();
          onResize(width + (event.key === "ArrowRight" ? 16 : -16), true);
        }
      }}
      onPointerDown={(event) => {
        event.preventDefault();
        const start = event.clientX;
        const from = width;
        let last = from;
        setDragging(true);
        document.body.classList.add("resizing-sidebar");
        const move = (next: PointerEvent) => {
          last = from + next.clientX - start;
          onResize(last, false);
        };
        const up = () => {
          setDragging(false);
          document.body.classList.remove("resizing-sidebar");
          onResize(last, true);
          window.removeEventListener("pointermove", move);
          window.removeEventListener("pointerup", up);
        };
        window.addEventListener("pointermove", move);
        window.addEventListener("pointerup", up);
      }}
      role="separator"
      tabIndex={0}
      title={t("Drag to resize, double-click to reset")}
    />
  );
}

/** A sidebar layout choice remembered on this machine; a convenience, so failures are ignored. */
function remembered<T>(key: string, fallback: T): T {
  try {
    const stored = localStorage.getItem(key);
    return stored === null ? fallback : (JSON.parse(stored) as T);
  } catch {
    return fallback;
  }
}

function remember(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Remembering is a convenience.
  }
  // The arrangement is the same on the computer and on the phone.
  if (SHARED_LAYOUT_KEYS.includes(key)) void api.prefSet(`sidebar:${key}`, value).catch(() => undefined);
}

/** The layout choices that follow the user between the computer and the phone, kept in the computer's preferences. */
const SHARED_LAYOUT_KEYS = [
  "thingmaker.sidebar.projectOrder",
  "thingmaker.sidebar.sessionOrders",
  "thingmaker.sidebar.collapsed",
  "thingmaker.sidebar.pinnedCollapsed",
  "thingmaker.sidebar.newestFirst",
  "thingmaker.sidebar.openTeams",
  "thingmaker.sidebar.closedForks",
];

const PROJECT_ORDER_KEY = "thingmaker.sidebar.projectOrder";
const SESSION_ORDERS_KEY = "thingmaker.sidebar.sessionOrders";

/**
 * The house: Home, every open session at a glance. Its dot says something is
 * waiting on you (a Big Thing's question, or a session that stopped).
 */
function HomeButton() {
  const active = useStore((s) => s.view.kind === "home");
  const waiting = useStore((s) => Object.entries(s.sessions).filter(([id, session]) => {
    const attention = jobAttention(session.attention, s.jobs[id]);
    return (attention === "needs_input" || attention === "failed") && !isWorkerIn(s, id, session);
  }).length);
  const setView = useStore((s) => s.setView);
  const label = waiting > 0 ? t("Home: {n} need you", { n: waiting }) : t("Home: your crew");
  return (
    <button aria-current={active ? "page" : undefined} aria-label={label} className={`icon-button home-button ${active ? "home-button-active" : ""}`} onClick={() => setView({ kind: "home" })} title={label} type="button">
      <IconHome />
      {waiting > 0 && <span aria-hidden="true" className="home-button-dot" />}
    </button>
  );
}

function SidebarQuotaWindows({ snapshot, provider }: { snapshot: UsageSnapshot; provider?: Provider }) {
  const pairs: WindowPair[] = snapshot.windows
    ? pairWindows(snapshot.windows)
    : [{ ...(snapshot.primary ? { short: snapshot.primary } : {}), ...(snapshot.secondary ? { long: snapshot.secondary } : {}) }];
  return pairs.map((pair, row) => (
    <div className="sidebar-meter-row" key={row}>
      {provider && <span className={`sidebar-meter-name ${snapshot.limitReached ? "sidebar-meter-limit" : ""}`}>{row === 0 && <ProviderLogo provider={provider} size={16} />}</span>}
      {pair.short
        ? <UsageMeter usage={pair.short} fetchedAtUnixMs={snapshot.fetchedAtUnixMs} {...(pair.group ? { shortName: `${pair.group} · 5h` } : {})} />
        : <span className="sidebar-meter-group">{pair.group}</span>}
      {pair.long ? <UsageMeter usage={pair.long} fetchedAtUnixMs={snapshot.fetchedAtUnixMs} {...(pair.group ? { shortName: "7d" } : {})} /> : <span />}
    </div>
  ));
}

function SidebarQuotaMeters() {
  // The phone shows the readings the computer published, account by account.
  const shared = useSharedAccountQuotas();
  const ownAccounts = useStore((s) => s.accounts);
  const ownAccountUsage = useStore((s) => s.accountUsage);
  const accounts = IS_REMOTE ? shared?.accounts ?? {} : ownAccounts;
  const accountUsage = IS_REMOTE ? shared?.accountUsage ?? {} : ownAccountUsage;
  const usage = useStore((s) => s.usage);
  const groups = PROVIDERS.flatMap((provider) => {
    const profiles = accounts[provider];
    if (profiles === undefined) {
      const snapshot = usage[provider];
      if (!snapshot?.primary) return [];
      const title = t("{provider}, account-wide. Details in a session's Context tab.", { provider: `${PROVIDER_LABELS[provider]}${snapshot.planType ? ` (${snapshot.planType})` : ""}` });
      return [(
        <div className="sidebar-meters" key={provider} title={title}>
          <SidebarQuotaWindows provider={provider} snapshot={snapshot} />
        </div>
      )];
    }
    return profiles.flatMap((account) => {
      const snapshot = accountUsage[provider]?.[account.id] ?? (account.active ? usage[provider] : undefined);
      if (account.isDefault && !account.auth && !snapshot) return [];
      const label = accountName(account);
      const signedOut = account.auth?.loggedIn === false || account.auth?.setupRequired === true;
      const measured = Boolean(snapshot?.primary || snapshot?.secondary || snapshot?.windows?.length);
      const state = signedOut ? t("Not signed in") : snapshot?.limitReached ? t("limit reached") : null;
      const status = state ? `${state}${signedOut && measured ? ` · ${t("Last reading")}` : ""}` : measured ? null : t("Quota unavailable");
      const title = `${PROVIDER_LABELS[provider]} · ${label}${snapshot?.planType ? ` (${snapshot.planType})` : ""}${status ? ` · ${status}` : ""}`;
      return [(
        <section aria-label={title} className="sidebar-account-usage" key={`${provider}/${account.id}`}>
          <div className={`sidebar-account-name ${snapshot?.limitReached ? "sidebar-meter-limit" : ""}`} title={title}>
            <ProviderLogo provider={provider} size={16} />
            <strong>{label}</strong>
            {status && <span className="sidebar-account-status">{status}</span>}
            {account.active && <span className="sidebar-account-active">{t("Active")}</span>}
          </div>
          {measured && snapshot && (
            <div className="sidebar-meters sidebar-account-meters"><SidebarQuotaWindows snapshot={snapshot} /></div>
          )}
        </section>
      )];
    });
  });
  return groups.length > 0 ? <div aria-label={t("Account quotas")} className="sidebar-quotas small muted" role="region">{groups}</div> : null;
}

export function Sidebar() {
  const workspaces = useStore((s) => s.workspaces);
  const inspections = useStore((s) => s.inspections);
  const sessions = useStore((s) => s.sessions);
  const jobs = useStore((s) => s.jobs);
  const sessionOrder = useStore((s) => s.sessionOrder);
  const view = useStore((s) => s.view);
  const selectWorkspace = useStore((s) => s.selectWorkspace);
  const openSession = useStore((s) => s.openSession);
  const loadRecords = useStore((s) => s.loadRecords);
  const addWorkspaceByPicker = useStore((s) => s.addWorkspaceByPicker);
  const records = useStore((s) => s.records);
  const expandedArchives = useStore((s) => s.expandedArchives);
  const toggleSidebar = useStore((s) => s.toggleSidebar);
  const setView = useStore((s) => s.setView);
  const loadProviders = useStore((s) => s.loadProviders);
  const updatesOut = useStore((s) => Object.values(s.providerVersions ?? {}).filter((version) => version?.updateAvailable).length);
  // The dot is news: once the Providers page has been opened it goes, until
  // a release that has not been seen there comes out.
  const updateKeys = useStore((s) =>
    Object.values(s.providerVersions ?? {})
      .filter((version) => version?.updateAvailable)
      .map((version) => `${version!.provider}@${version!.latest ?? "?"}`)
      .sort()
      .join(" "),
  );
  const [seenUpdates, setSeenUpdates] = useState<string[]>(() => remembered("thingmaker.providers.updatesSeen", []));
  const unseenUpdate = updateKeys.split(" ").some((key) => key && !seenUpdates.includes(key));
  const loadSettings = useStore((s) => s.loadSettings);
  const providers = useStore((s) => s.providers);
  useEffect(() => {
    if (view.kind !== "signin" || !unseenUpdate) return;
    const seen = updateKeys.split(" ").filter(Boolean);
    setSeenUpdates(seen);
    remember("thingmaker.providers.updatesSeen", seen);
  }, [view.kind, unseenUpdate, updateKeys]);
  // Folded workspaces, and the Pinned group, stay folded across restarts.
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>(() => remembered("thingmaker.sidebar.collapsed", {}));
  const [pinnedCollapsed, setPinnedCollapsed] = useState(() => remembered("thingmaker.sidebar.pinnedCollapsed", false));
  const [menu, setMenu] = useState<SessionMenuTarget | null>(null);
  const closeSessionMenu = useCallback(() => setMenu(null), []);
  // A project's own choice of where new sessions go; one with none follows the
  // general setting.
  const newestFirstByDefault = useStore((s) => s.uiPrefs.newSessionsAtTop !== false);
  const [newestFirstByProject, setNewestFirstByProject] = useState(() =>
    remembered<Record<string, boolean>>("thingmaker.sidebar.newestFirst", {}),
  );
  const [sessionOrders, setSessionOrders] = useState(() =>
    remembered<Record<string, unknown> | null>(SESSION_ORDERS_KEY, {}) ?? {},
  );
  const restoreSessionFocus = useRef<HTMLButtonElement | null>(null);
  useLayoutEffect(() => {
    restoreSessionFocus.current?.focus();
    restoreSessionFocus.current = null;
  }, [sessionOrders]);
  /** Agent session id of the row being renamed inline. */
  const [renaming, setRenaming] = useState<string | null>(null);
  // Orchestrators whose workers are shown. Folded by default: a long run
  // opens dozens, and they would bury every other session. Remembered on
  // this machine.
  // Finished workers inside an open team, folded unless asked for.
  const [openFinished, setOpenFinished] = useState<Record<string, boolean>>({});
  const [openTeams, setOpenTeams] = useState<Record<string, boolean>>(() => remembered("thingmaker.sidebar.openTeams", {}));
  const toggleTeam = (id: string) => {
    const next = { ...openTeams, [id]: !openTeams[id] };
    setOpenTeams(next);
    remember("thingmaker.sidebar.openTeams", next);
  };
  // Sessions whose nested forks are folded away. Open by default: a fork is
  // something you made and came back for. Remembered on this machine.
  const [closedForks, setClosedForks] = useState<Record<string, boolean>>(() => remembered("thingmaker.sidebar.closedForks", {}));
  const toggleForks = (id: string) => {
    const next = { ...closedForks, [id]: !closedForks[id] };
    setClosedForks(next);
    remember("thingmaker.sidebar.closedForks", next);
  };
  // The sidebar's width, dragged from its right edge and remembered here.
  const [width, setWidth] = useState(() => clampWidth(remembered("thingmaker.sidebar.width", SIDEBAR_WIDTH)));
  const resize = (next: number, done: boolean) => {
    const clamped = clampWidth(next);
    setWidth(clamped);
    if (done) remember("thingmaker.sidebar.width", clamped);
  };
  // The scrollbar shows while the list scrolls, then fades away.
  const [scrolling, setScrolling] = useState(false);
  const scrollTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const body = useRef<HTMLDivElement>(null);
  const onScroll = () => {
    setScrolling(true);
    if (scrollTimer.current) clearTimeout(scrollTimer.current);
    scrollTimer.current = setTimeout(() => {
      setScrolling(false);
      // WebKit keeps painting a scrollbar thumb whose style changed while
      // nothing scrolls; a reflow of the scroller repaints it hidden.
      requestAnimationFrame(() => {
        const element = body.current;
        if (!element) return;
        const top = element.scrollTop;
        element.style.overflowY = "hidden";
        void element.offsetHeight;
        element.style.overflowY = "";
        element.scrollTop = top;
      });
    }, 900);
  };
  useEffect(() => () => {
    if (scrollTimer.current) clearTimeout(scrollTimer.current);
  }, []);
  const renameSession = useStore((s) => s.renameSession);
  const removeWorkspace = useStore((s) => s.removeWorkspace);
  const [removing, setRemoving] = useState<{ id: string; name: string; live: number } | null>(null);
  const [renamingFolder, setRenamingFolder] = useState<string | null>(null);
  const [wiping, setWiping] = useState<{ id: string; name: string } | null>(null);
  const [projectMenu, setProjectMenu] = useState<{ id: string; name: string; live: number; at: { x: number; y: number }; trigger: HTMLButtonElement | null } | null>(null);
  const [projectOrder, setProjectOrder] = useState(() => {
    const stored = remembered<unknown>(PROJECT_ORDER_KEY, []);
    return Array.isArray(stored) ? stored.filter((id): id is string => typeof id === "string") : [];
  });
  // Follows the other device's changes. The computer's own arrangement, from
  // before this was shared, is handed over the first time.
  const sharedLayout = useRef<Record<string, { value: unknown; apply: (value: any) => void }>>({});
  sharedLayout.current = {
    "thingmaker.sidebar.projectOrder": { value: projectOrder, apply: (v) => setProjectOrder(Array.isArray(v) ? v.filter((id): id is string => typeof id === "string") : []) },
    "thingmaker.sidebar.sessionOrders": { value: sessionOrders, apply: (v) => setSessionOrders(v && typeof v === "object" ? v : {}) },
    "thingmaker.sidebar.collapsed": { value: collapsed, apply: setCollapsed },
    "thingmaker.sidebar.pinnedCollapsed": { value: pinnedCollapsed, apply: setPinnedCollapsed },
    "thingmaker.sidebar.newestFirst": { value: newestFirstByProject, apply: setNewestFirstByProject },
    "thingmaker.sidebar.openTeams": { value: openTeams, apply: setOpenTeams },
    "thingmaker.sidebar.closedForks": { value: closedForks, apply: setClosedForks },
  };
  useEffect(() => {
    let stopped = false;
    const sync = async () => {
      for (const key of SHARED_LAYOUT_KEYS) {
        const entry = sharedLayout.current[key];
        if (!entry) continue;
        const stored = await api.prefGet<unknown>(`sidebar:${key}`).catch(() => undefined);
        if (stopped || stored === undefined) continue;
        if (stored === null) {
          // Nothing shared yet: the computer's layout is the one to share.
          if (!IS_REMOTE) void api.prefSet(`sidebar:${key}`, entry.value).catch(() => undefined);
          continue;
        }
        if (JSON.stringify(stored) === JSON.stringify(entry.value)) continue;
        try {
          localStorage.setItem(key, JSON.stringify(stored));
        } catch {
          // A convenience.
        }
        entry.apply(stored);
      }
    };
    void sync();
    const timer = setInterval(() => void sync(), 4000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, []);
  const restoreProjectFocus = useRef<HTMLButtonElement | null>(null);
  useLayoutEffect(() => {
    restoreProjectFocus.current?.focus();
    restoreProjectFocus.current = null;
  }, [projectOrder]);

  /** Rows per workspace, so the pinned group can be assembled across them. */
  const quickChats = useStore((s) => s.quickChats);
  const newQuickChat = useStore((s) => s.newQuickChat);
  const [quickMenu, setQuickMenu] = useState<{ workspaceId: string; at: { x: number; y: number } } | null>(null);
  const quickById = new Map(quickChats.map((chat) => [chat.workspaceId, chat]));
  const groups = workspaces.filter((workspace) => !quickById.get(workspace.id)?.deleting).map((workspace) => {
    const inspection = inspections[workspace.id];
    const trusted = inspection?.record.trustState === "trusted_local" && !inspection.trustStale;
    const project = basename(workspace.displayPath);
    const live = sessionOrder.map((id) => sessions[id]).filter((s): s is NonNullable<typeof s> => !!s && s.workspaceId === workspace.id);
    const liveIds = new Set(live.map((s) => s.handle.id));
    const workspaceRecords = records[workspace.id] ?? [];
    const creationTimes = new Map(workspaceRecords.map((record) => [record.agentSessionId, record.createdAt]));
    const archived = new Set(workspaceRecords.filter((r) => r.archiveState === "archived").map((r) => r.agentSessionId));
    const pinned = new Set(workspaceRecords.filter((r) => r.pinned).map((r) => r.agentSessionId));
    // A rename is a desktop overlay, so it wins over the derived title.
    const overlay = new Map(workspaceRecords.filter((r) => r.titleOverlay).map((r) => [r.agentSessionId, r.titleOverlay as string]));
    const agentIdOf = new Map(workspaceRecords.map((r) => [r.id, r.agentSessionId]));
    const parentOf = new Map(
      workspaceRecords.filter((r) => r.parentSessionId).map((r) => [r.agentSessionId, agentIdOf.get(r.parentSessionId as string) ?? null] as const),
    );
    const forks = new Set(workspaceRecords.filter((r) => r.origin === "fork").map((r) => r.agentSessionId));

    const liveRows: Row[] = live.map((session) => ({
      workspaceId: workspace.id,
      project,
      id: session.snapshot.agentSessionId,
      provider: session.snapshot.provider,
      label: (session.snapshot.agentSessionId && overlay.get(session.snapshot.agentSessionId)) || sessionTitle(session, workspaceRecords),
      liveId: session.handle.id,
      attention: jobAttention(session.attention, jobs[session.handle.id]),
      running: session.projection.foreground === "running" || session.projection.foreground === "cancelling" || session.projection.foreground === "awaiting_user",
      exited: session.projection.process === "exited",
      updated: undefined,
      createdAt: creationTimes.get(session.snapshot.agentSessionId ?? "") ?? session.openedAt,
      trusted,
      pinned: session.snapshot.agentSessionId !== null && pinned.has(session.snapshot.agentSessionId),
      archived: false,
      parent: (session.snapshot.agentSessionId && parentOf.get(session.snapshot.agentSessionId)) || null,
      fork: session.snapshot.agentSessionId !== null && forks.has(session.snapshot.agentSessionId),
    }));

    // Every session the desktop has opened is in its own records, whichever
    // provider ran it, so the records are the list. A live attachment is
    // listed once, as live; a session whose transcript the agent no longer
    // has is a tombstone and is left out.
    // One that has not reported its id yet is recorded under its handle's.
    const liveAgentIds = new Set(live.map((session) => session.snapshot.agentSessionId ?? session.handle.id));
    const storedRows: Row[] = workspaceRecords
      // A side session is shown inside its main session, not in the list.
      .filter((record) => !liveAgentIds.has(record.agentSessionId) && record.archiveState !== "unavailable" && record.origin !== "side")
      .map((record) => ({
        workspaceId: workspace.id,
        project,
        id: record.agentSessionId,
        provider: record.provider,
        // The rename, else the title the session kept after it closed.
        label: overlay.get(record.agentSessionId) ?? storedLabel(record.agentSessionId, record.autoTitle || undefined),
        liveId: null,
        attention: "none",
        running: false,
        exited: false,
        updated: record.lastSeen ? new Date(record.lastSeen).toISOString() : undefined,
        createdAt: record.createdAt,
        trusted,
        pinned: pinned.has(record.agentSessionId),
        archived: archived.has(record.agentSessionId),
        parent: parentOf.get(record.agentSessionId) ?? null,
        fork: forks.has(record.agentSessionId),
      }));

    const rows = [...liveRows, ...storedRows];
    const active = rows.filter((row) => !row.pinned && !row.archived);
    const activeIds = new Set(active.map((row) => row.id));
    const hasParent = (row: Row) => row.parent !== null && activeIds.has(row.parent);
    const children = active.filter(hasParent);
    const newestFirst = newestFirstByProject[workspace.id] ?? newestFirstByDefault;
    const chronological = active.filter((row) => !hasParent(row)).sort((a, b) =>
      ((a.createdAt ?? 0) - (b.createdAt ?? 0)) * (newestFirst ? -1 : 1),
    );
    const rootRows = orderSessionRows(
      chronological,
      sessionOrders[`project:${workspace.id}`],
      newestFirst,
    );
    return {
      workspace,
      inspection,
      trusted,
      project,
      liveCount: live.length,
      // Pinned sessions are listed once, in the Pinned group at the top.
      unpinned: nestWorkers([...rootRows, ...children]),
      rootRows,
      pinnedRows: rows.filter((row) => row.pinned && !row.archived),
      archivedRows: rows.filter((row) => row.archived),
    };
  });

  const allPinned = orderSessionRows(groups.flatMap((group) => group.pinnedRows), sessionOrders.pinned);
  // Quick chats are listed on their own, newest first, below the projects.
  const projectGroups = groups.filter((group) => !quickById.has(group.workspace.id));
  if (projectOrder.length > 0) {
    const positions = new Map(projectOrder.map((id, index) => [id, index]));
    // The registry returns newest first. Append projects added since the last move in creation order.
    projectGroups.sort((a, b) =>
      (positions.get(a.workspace.id) ?? projectOrder.length) - (positions.get(b.workspace.id) ?? projectOrder.length)
      || a.workspace.createdAt - b.workspace.createdAt,
    );
  }
  const projectMenuIndex = projectGroups.findIndex(({ workspace }) => workspace.id === projectMenu?.id);
  const moveProject = (destination: number) => {
    if (!projectMenu || projectMenuIndex < 0 || destination < 0 || destination >= projectGroups.length) return;
    const next = projectGroups.map(({ workspace }) => workspace.id);
    next.splice(projectMenuIndex, 1);
    next.splice(destination, 0, projectMenu.id);
    restoreProjectFocus.current = projectMenu.trigger;
    setProjectOrder(next);
    remember(PROJECT_ORDER_KEY, next);
  };
  const quickGroups = groups
    .filter((group) => quickById.has(group.workspace.id))
    .sort((a, b) => (quickById.get(b.workspace.id)?.createdAt ?? 0) - (quickById.get(a.workspace.id)?.createdAt ?? 0));
  const manyProjects = projectGroups.length > 1;
  const menuProject = projectGroups.find(({ workspace }) => workspace.id === menu?.row.workspaceId);
  const orderScope = menu?.row.pinned ? "pinned" : `project:${menu?.row.workspaceId}`;
  const moveKeys = (menu?.row.pinned ? allPinned : menuProject?.rootRows ?? [])
    .map(sessionOrderKey)
    .filter((key): key is string => key !== null);
  const menuKey = menu ? sessionOrderKey(menu.row) : null;
  const moveIndex = menuKey === null ? -1 : moveKeys.indexOf(menuKey);
  const moveSession = (step: number) => {
    const destination = moveIndex + step;
    if (!menu || menuKey === null || moveIndex < 0 || destination < 0 || destination >= moveKeys.length) return;
    const next = [...moveKeys];
    next.splice(moveIndex, 1);
    next.splice(destination, 0, menuKey);
    const saved = sessionOrders[orderScope];
    const missing = Array.isArray(saved) ? saved.filter((key) => typeof key === "string" && !next.includes(key)) : [];
    const orders = { ...sessionOrders, [orderScope]: [...next, ...missing] };
    restoreSessionFocus.current = menu.trigger;
    setSessionOrders(orders);
    remember(SESSION_ORDERS_KEY, orders);
  };

  return (
    <nav aria-label={t("Workspaces and sessions")} className="sidebar" style={IS_REMOTE ? undefined : { width }}>
      {!IS_REMOTE && <SidebarResizer onResize={resize} width={width} />}
      <div className="sidebar-top" data-tauri-drag-region>
        <HomeButton />
        <button aria-label={t("Hide sidebar (⌘B)")} className="icon-button remote-hidden" onClick={toggleSidebar} title={t("Hide sidebar (⌘B)")} type="button">
          <IconSidebar />
        </button>
        {!IS_REMOTE && (
          <button aria-label={t("New quick chat")} className="icon-button" onClick={() => void newQuickChat()} title={t("New quick chat: a conversation outside any project")} type="button">
            <IconQuickChat />
          </button>
        )}
        <span className="sidebar-top-spacer" data-tauri-drag-region />
        {!IS_REMOTE && <NavArrows />}
      </div>

      <div className={`sidebar-body ${scrolling ? "scrolling" : ""}`} onScroll={onScroll} ref={body}>
        {projectGroups.length === 0 && (
          <button className="sidebar-empty" onClick={() => void addWorkspaceByPicker()} type="button">
            <IconFolder size={18} />
            <span>
              <strong>{t("Add a project folder")}</strong>
              <br />
              <span className="muted small">{t("Inspect it, trust it, then start a session.")}</span>
            </span>
          </button>
        )}

        {allPinned.length > 0 && (
          <section className="ws-group pinned-group">
            <div className="group-header">
              <button aria-label={pinnedCollapsed ? t("Expand") : t("Collapse")} className="icon-button icon-button-xs" onClick={() => {
                  setPinnedCollapsed(!pinnedCollapsed);
                  remember("thingmaker.sidebar.pinnedCollapsed", !pinnedCollapsed);
                }} type="button">
                <IconChevron open={!pinnedCollapsed} size={14} />
              </button>
              <span className="group-label">
                <IconPinFilled size={12} /> {t("Pinned")}
              </span>
              <span className="group-count">{allPinned.length}</span>
            </div>
            {!pinnedCollapsed && (
              <ul className="sidebar-sessions">
                {allPinned.map((row) => (
                  <SessionRow
                    key={`pinned-${row.workspaceId}-${rowKey(row)}`}
                    onMenu={setMenu}
                    onRename={(title) => {
                      setRenaming(null);
                      if (title !== null && row.id) void renameSession(row.workspaceId, row.id, title);
                    }}
                    renaming={renaming !== null && renaming === row.id}
                    row={row}
                    showProject={manyProjects}
                  />
                ))}
              </ul>
            )}
          </section>
        )}

        {projectGroups.length > 0 && (
          <div className="sidebar-section-head">
            <span>{t("Projects")}</span>
            <button aria-label={t("Add a project (⌘O)")} className="icon-button icon-button-xs remote-hidden" onClick={() => void addWorkspaceByPicker()} title={t("Add a project (⌘O)")} type="button">
              <IconPlus size={14} />
            </button>
          </div>
        )}

        {projectGroups.map(({ workspace, inspection, trusted, project, liveCount, unpinned, pinnedRows, archivedRows }) => {
          const selected = view.kind === "workspace" && view.workspaceId === workspace.id;
          const archiveExpanded = expandedArchives[workspace.id] ?? false;
          const isCollapsed = collapsed[workspace.id] ?? false;
          const toggleCollapsed = () => {
            const next = { ...collapsed, [workspace.id]: !isCollapsed };
            setCollapsed(next);
            remember("thingmaker.sidebar.collapsed", next);
          };
          return (
            <section className="ws-group" key={workspace.id}>
              <div
                className={`ws-header ${selected ? "selected" : ""}`}
                onContextMenu={(event) => {
                  if (IS_REMOTE) return;
                  event.preventDefault();
                  const trigger = event.currentTarget.querySelector<HTMLButtonElement>(".ws-name");
                  setProjectMenu({ id: workspace.id, name: project, live: liveCount, at: { x: event.clientX, y: event.clientY }, trigger });
                }}
              >
                <button aria-label={isCollapsed ? t("Expand") : t("Collapse")} className="icon-button icon-button-xs" onClick={toggleCollapsed} type="button">
                  <span className="ws-glyph">{isCollapsed ? <IconFolder size={14} /> : <IconFolderOpen size={14} />}</span>
                </button>
                <button
                  aria-current={selected ? "page" : undefined}
                  aria-expanded={!isCollapsed}
                  className="ws-name"
                  onClick={() => {
                    // The title opens the project and folds or unfolds its sessions, like the folder.
                    toggleCollapsed();
                    void selectWorkspace(workspace.id);
                  }}
                  onKeyDown={(event) => {
                    if (IS_REMOTE || (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10"))) return;
                    event.preventDefault();
                    const trigger = event.currentTarget;
                    const { left, bottom } = trigger.getBoundingClientRect();
                    setProjectMenu({ id: workspace.id, name: project, live: liveCount, at: { x: left, y: bottom }, trigger });
                  }}
                  title={workspace.displayPath}
                  type="button"
                >
                  <span className="sidebar-title">{project}</span>
                  {/* Only a project that needs a look gets a mark; a trusted one needs none. */}
                  {inspection && !trusted && <span className="trust-dot trust-warn" title={inspection?.trustStale ? t("configuration changed: re-review") : t("not trusted yet")} />}
                </button>
                <span className="ws-actions">
                  <button
                    aria-label={t("Refresh sessions")}
                    className="icon-button icon-button-xs"
                    onClick={() => void loadRecords(workspace.id)}
                    title={t("Refresh the session list")}
                    type="button"
                  >
                    <IconRefresh size={14} />
                  </button>
                  <button
                    aria-label={t("New session")}
                    className="icon-button icon-button-xs"
                    disabled={!trusted}
                    onClick={() => void openSession(workspace.id, { mode: "new" })}
                    title={trusted ? t("New session (⌘N)") : t("Trust the workspace to start a session")}
                    type="button"
                  >
                    <IconPlus size={14} />
                  </button>
                  <button
                    aria-label={t("Remove workspace from the list")}
                    className="icon-button icon-button-xs remote-hidden"
                    onClick={() => setRemoving({ id: workspace.id, name: project, live: liveCount })}
                    title={t("Remove from ThingMaker (files and agent transcripts stay on disk)")}
                    type="button"
                  >
                    <IconX size={14} />
                  </button>
                </span>
              </div>
              {!isCollapsed && (
                <ul className="sidebar-sessions">
                  {(() => {
                    // Who is shown: a row under a listed parent shows while
                    // that parent shows and has it open — a fork while its
                    // nested sessions are open (the default), a worker while
                    // the team is open and, once finished, when asked for.
                    const byId = new Map(unpinned.filter((row) => row.id).map((row) => [row.id as string, row]));
                    const depthOf = new Map<Row, number>();
                    const shown = new Set<Row>();
                    for (const row of unpinned) {
                      const parent = row.parent ? byId.get(row.parent) : undefined;
                      if (!parent) {
                        depthOf.set(row, 0);
                        shown.add(row);
                        continue;
                      }
                      depthOf.set(row, (depthOf.get(parent) ?? 0) + 1);
                      const open = row.fork ? !closedForks[row.parent as string] : !!openTeams[row.parent as string] && (row.running || !!openFinished[row.parent as string]);
                      if (shown.has(parent) && open) shown.add(row);
                    }
                    return unpinned.map((row) => {
                      if (!shown.has(row)) return null;
                      const children = row.id ? unpinned.filter((child) => child.parent === row.id) : [];
                      const workers = children.filter((child) => !child.fork);
                      const nested = children.filter((child) => child.fork);
                      const running = workers.filter((child) => child.running).length;
                      const finished = workers.length - running;
                      const depth = depthOf.get(row) ?? 0;
                      return (
                        <SessionGroup key={rowKey(row)}>
                          <SessionRow
                            depth={depth}
                            onMenu={setMenu}
                            onRename={(title) => {
                              setRenaming(null);
                              if (title !== null && row.id) void renameSession(row.workspaceId, row.id, title);
                            }}
                            renaming={renaming !== null && renaming === row.id}
                            row={row}
                          />
                          {nested.length > 0 && row.id && (
                            <li className="session-li session-nested" style={{ marginLeft: 14 * (depth + 1) }}>
                              <button aria-expanded={!closedForks[row.id]} className="disclosure small" onClick={() => toggleForks(row.id as string)} type="button">
                                <IconChevron open={!closedForks[row.id]} size={12} />{" "}
                                {nested.length === 1 ? t("1 nested session") : t("{count} nested sessions", { count: nested.length })}
                              </button>
                            </li>
                          )}
                          {workers.length > 0 && row.id && (
                            <li className="session-li session-worker" style={{ marginLeft: 14 * (depth + 1) }}>
                              <button className="disclosure small" onClick={() => toggleTeam(row.id as string)} type="button">
                                <IconChevron open={!!openTeams[row.id]} size={12} /> {workers.length === 1 ? t("1 worker") : t("{count} workers", { count: workers.length })}
                                {running > 0 ? ` · ${t("{count} running", { count: running })}` : ""}
                              </button>
                              {openTeams[row.id] && finished > 0 && (
                                <button className="link small sidebar-finished" onClick={() => setOpenFinished({ ...openFinished, [row.id as string]: !openFinished[row.id as string] })} type="button">
                                  {openFinished[row.id] ? t("hide finished") : t("show {count} finished", { count: finished })}
                                </button>
                              )}
                            </li>
                          )}
                        </SessionGroup>
                      );
                    });
                  })()}
                  {unpinned.length === 0 && pinnedRows.length === 0 && archivedRows.length === 0 && (
                    <li className="small muted sidebar-note">{trusted ? t("No sessions yet.") : t("Select the workspace to open it.")}</li>
                  )}
                  {unpinned.length === 0 && pinnedRows.length === 0 && archivedRows.length > 0 && !archiveExpanded && (
                    <li className="small muted sidebar-note">
                      {archivedRows.length === 1 ? t("Its only session is archived.") : t("All {count} sessions are archived.", { count: archivedRows.length })}
                    </li>
                  )}
                  {unpinned.length === 0 && pinnedRows.length > 0 && (
                    <li className="small muted sidebar-note">
                      {pinnedRows.length === 1 ? t("Its only session is pinned above.") : t("All {count} sessions are pinned above.", { count: pinnedRows.length })}
                    </li>
                  )}
                  {archiveExpanded &&
                    archivedRows.map((row) => (
                      <SessionRow
                        key={`archived-${row.id}`}
                        onMenu={setMenu}
                        onRename={(title) => {
                          setRenaming(null);
                          if (title !== null && row.id) void renameSession(row.workspaceId, row.id, title);
                        }}
                        renaming={renaming !== null && renaming === row.id}
                        row={row}
                      />
                    ))}
                </ul>
              )}
            </section>
          );
        })}

        {quickGroups.length > 0 && (
          <section className="ws-group quick-chats">
            <div className="sidebar-section-head">
              <span>{t("Quick Chats")}</span>
              <button aria-label={t("New quick chat")} className="icon-button icon-button-xs remote-hidden" onClick={() => void newQuickChat()} title={t("New quick chat")} type="button">
                <IconPlus size={14} />
              </button>
            </div>
            <ul className="sidebar-sessions">
              {quickGroups.map(({ workspace, unpinned, archivedRows }) => {
                const top = [...unpinned, ...archivedRows].filter((row) => !row.parent);
                if (top.length === 0) {
                  // Not started yet: its start page.
                  const selected = view.kind === "workspace" && view.workspaceId === workspace.id;
                  const temporary = quickById.get(workspace.id)?.temporary;
                  return (
                    <li
                      className="session-li"
                      key={workspace.id}
                      onContextMenu={(event) => {
                        if (IS_REMOTE) return;
                        event.preventDefault();
                        setQuickMenu({ workspaceId: workspace.id, at: { x: event.clientX, y: event.clientY } });
                      }}
                    >
                      <button aria-current={selected ? "page" : undefined} className={`session-row stored ${selected ? "selected" : ""}`} onClick={() => void selectWorkspace(workspace.id)} type="button">
                        <span className="session-lead session-lead-stored">
                          <IconQuickChat size={14} />
                        </span>
                        <span className="session-label">
                          <span className="sidebar-title">{t("New chat")}</span>
                          {temporary && (
                            <span className="quick-temporary-mark" title={t("Temporary chat: deleted when ThingMaker quits")}>
                              <IconTemporaryChat size={13} />
                            </span>
                          )}
                        </span>
                      </button>
                    </li>
                  );
                }
                return top.map((row) => (
                  <SessionRow
                    key={`quick-${rowKey(row)}`}
                    onMenu={setMenu}
                    onRename={(title) => {
                      setRenaming(null);
                      if (title !== null && row.id) void renameSession(row.workspaceId, row.id, title);
                    }}
                    renaming={renaming !== null && renaming === row.id}
                    row={row}
                  />
                ));
              })}
            </ul>
          </section>
        )}
      </div>

      {quickMenu && <QuickChatMenu at={quickMenu.at} onClose={() => setQuickMenu(null)} workspaceId={quickMenu.workspaceId} />}

      {menu && (
        <RowMenu
          at={menu.at}
          onClose={closeSessionMenu}
          onMoveDown={moveIndex >= 0 && moveIndex < moveKeys.length - 1 ? () => moveSession(1) : undefined}
          onMoveUp={moveIndex > 0 ? () => moveSession(-1) : undefined}
          onRename={() => setRenaming(menu.row.id)}
          parentLabel={(menu.row.parent && groups.flatMap((group) => [...group.unpinned, ...group.pinnedRows, ...group.archivedRows]).find((row) => row.id === menu.row.parent)?.label) || null}
          row={menu.row}
          trigger={menu.trigger}
        />
      )}

      {projectMenu && projectMenuIndex >= 0 && (
        <ProjectMenu
          archivedCount={projectGroups[projectMenuIndex]?.archivedRows.length ?? 0}
          at={projectMenu.at}
          newestFirst={newestFirstByProject[projectMenu.id] ?? newestFirstByDefault}
          togglePlacement={() => {
            const chosen = !(newestFirstByProject[projectMenu.id] ?? newestFirstByDefault);
            const next = { ...newestFirstByProject };
            // Choosing what the general setting already says goes back to following it.
            if (chosen === newestFirstByDefault) delete next[projectMenu.id];
            else next[projectMenu.id] = chosen;
            setNewestFirstByProject(next);
            remember("thingmaker.sidebar.newestFirst", next);
          }}
          onClose={() => setProjectMenu(null)}
          onMoveDown={projectMenuIndex < projectGroups.length - 1 ? () => moveProject(projectMenuIndex + 1) : undefined}
          onMoveUp={projectMenuIndex > 0 ? () => moveProject(projectMenuIndex - 1) : undefined}
          onRemove={() => setRemoving({ id: projectMenu.id, name: projectMenu.name, live: projectMenu.live })}
          onRenameFolder={() => setRenamingFolder(projectMenu.id)}
          onWipe={() => setWiping({ id: projectMenu.id, name: projectMenu.name })}
          trigger={projectMenu.trigger}
          workspaceId={projectMenu.id}
        />
      )}
      {wiping && <WipeDialog name={wiping.name} onClose={() => setWiping(null)} workspaceId={wiping.id} />}
      {renamingFolder && <RenameFolderDialog onClose={() => setRenamingFolder(null)} workspaceId={renamingFolder} />}
      {removing && (
        <div aria-modal="true" className="modal-backdrop" role="dialog">
          <div className="modal">
            <h2>{t("Remove {name} from ThingMaker?", { name: removing.name })}</h2>
            <p className="small">
              {t(
                "This forgets the workspace here: its trust decision, archive flags, review baselines and desktop records. The folder, its files and the agents' own transcripts (~/.claude, ~/.codex) are not touched.",
              )}
            </p>
            {removing.live > 0 && (
              <p className="small chip-warn">
                {removing.live === 1
                  ? t("1 session is still attached. Stop it first.")
                  : t("{count} sessions are still attached. Stop them first.", { count: removing.live })}
              </p>
            )}
            <div className="row wrap">
              <button
                className="button button-warn"
                disabled={removing.live > 0}
                onClick={() => {
                  void removeWorkspace(removing.id);
                  setRemoving(null);
                }}
                type="button"
              >
                {t("Remove workspace")}
              </button>
              <button className="button" onClick={() => setRemoving(null)} type="button">
                {t("Cancel")}
              </button>
            </div>
          </div>
        </div>
      )}

      <div className="sidebar-footer">
        <SidebarQuotaMeters />
        {IS_REMOTE && <PhoneAppSettings />}
        <div className="row remote-hidden">
          <button
            className={`icon-button ${view.kind === "signin" ? "on" : ""}`}
            onClick={() => {
              setView({ kind: "signin" });
              void loadProviders();
            }}
            title={
              updatesOut === 1
                ? t("Providers (⌘,): 1 update available")
                : updatesOut > 1
                  ? t("Providers (⌘,): {count} updates available", { count: updatesOut })
                  : t("Providers (⌘,)")
            }
            type="button"
          >
            <IconKey />
            {unseenUpdate && <span aria-label={t("update available")} className="badge-dot" />}
          </button>
          <button
            className={`icon-button ${view.kind === "teams" ? "on" : ""}`}
            onClick={() => setView({ kind: "teams" })}
            title={t("Teams: an orchestrator and its workers")}
            type="button"
          >
            <IconAgents />
          </button>
          <button
            className={`icon-button ${view.kind === "settings" ? "on" : ""}`}
            onClick={() => {
              setView({ kind: "settings" });
              void loadSettings();
            }}
            title={t("Settings (⌘;)")}
            type="button"
          >
            <IconGear />
          </button>
        </div>
      </div>
    </nav>
  );
}
