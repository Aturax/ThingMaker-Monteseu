/**
 * Waiting out a usage limit: when the provider says the limit resets, and an
 * optional "continue after the reset" that sends one prompt once it has.
 *
 * The reset time is the provider's own: Claude's refusal names it (the
 * supervisor publishes it as a quota reading, `limit_error.rs`), and Codex
 * reports its windows with their resets. Without one there is no countdown
 * and nothing to wait for.
 *
 * Continuing is armed per session in the store, not in the card, so closing
 * and reopening the panel leaves it as it was. It lasts while ThingMaker
 * runs and is not kept across a restart: a prompt sent by itself after the
 * app was reopened, hours later, would surprise more than it helps, and the
 * card is there again to turn it back on.
 *
 * It is cancelled, never fired, when anything else moved the session on:
 * the person sent a message or the queue did, a continuation was prepared on
 * another account or provider, the session was archived or closed. A retry
 * the limit refuses again waits for the reset that refusal names; one that
 * names no later reset stops instead of looping.
 */
import type { QuotaSnapshot } from "@thingmaker/contracts";
import { language, t } from "./i18n";
import type { Projection } from "./projection";

/** Sent this long after the reset, so the provider's clock has turned too. */
export const RESET_MARGIN_MS = 60_000;
/** Longest single wait, so a sleeping Mac or a changed clock is caught up. */
const MAX_TIMER_MS = 60_000;

/** When a spent quota is usable again, in Unix ms: the latest reset among the
 *  windows that are full, else the earliest named (`available_again_at`). */
export function quotaResetAt(quota: QuotaSnapshot | null | undefined): number | null {
  if (!quota || quota.status !== "rejected") return null;
  const resets = (windows: QuotaSnapshot["windows"]) => windows.map((window) => window.resetsAt).filter((at): at is number => typeof at === "number" && at > 0);
  const full = resets(quota.windows.filter((window) => (window.usedPercent ?? 0) >= 100));
  const at = full.length ? Math.max(...full) : resets(quota.windows).length ? Math.min(...resets(quota.windows)) : null;
  return at === null ? null : at * 1000;
}

/** `2 d 3 h`, `1 h 23 min`, `4 min`: rounded up, so it never reads early. */
export function formatWait(ms: number): string {
  if (ms < 60_000) return t("less than a minute");
  const minutes = Math.ceil(ms / 60_000);
  const days = Math.floor(minutes / 1440);
  const hours = Math.floor((minutes % 1440) / 60);
  const rest = minutes % 60;
  if (days > 0) return hours > 0 ? t("{days} d {hours} h", { days, hours }) : t("{days} d", { days });
  if (hours > 0) return rest > 0 ? t("{hours} h {minutes} min", { hours, minutes: rest }) : t("{hours} h", { hours });
  return t("{minutes} min", { minutes: rest });
}

function locale(): string | undefined {
  return language() === "es" ? "es-ES" : undefined;
}

/** `5:10 PM` today; with the day when it is not today. */
export function formatResetClock(atMs: number, nowMs: number, lang: string | undefined = locale()): string {
  const at = new Date(atMs);
  const time = at.toLocaleTimeString(lang, { hour: "numeric", minute: "2-digit" });
  if (at.toDateString() === new Date(nowMs).toDateString()) return time;
  return `${at.toLocaleDateString(lang, { weekday: "short", day: "numeric", month: "short" })} ${time}`;
}

/** The card's line: `Resets in 1 h 23 min · 5:10 PM`. */
export function resetCountdown(atMs: number, nowMs: number, lang?: string): string {
  const clock = formatResetClock(atMs, nowMs, lang);
  if (atMs <= nowMs) return t("Reset due · {clock}", { clock });
  return t("Resets in {wait} · {clock}", { wait: formatWait(atMs - nowMs), clock });
}

/** One session's "continue after the reset", while it is armed. */
export type UsageResume = {
  armed: boolean;
  /** `projection.foregroundStarts` when armed (or re-armed after a retry):
   *  any other turn starting means someone else moved the session on. */
  starts: number;
  /** Set once the continue was sent: the turn count it should start. */
  awaiting?: number;
  /** The reset the last continue was sent for. */
  firedForReset?: number;
  /** Why it stopped by itself, shown until it is turned on again. */
  problem?: string;
  /** Ticked by the session's autopilot rather than by hand: turning
   *  autopilot off takes it away. */
  by?: "autopilot";
  /** Ask mode can arm explicitly from the reset in the typed refusal. */
  useTypedReset?: boolean;
};

/** What the scheduler needs to know about a session. */
export type ResumeView = {
  projection: Pick<Projection, "foreground" | "foregroundStarts" | "quotaFailure" | "quota" | "queue"> & Partial<Pick<Projection, "quotaResetAt">>;
  /** A prompt or steer of the person's on its way. */
  sending: boolean;
  archived: boolean;
};

export type ResumeStep =
  | { kind: "wait"; fireAt: number | null }
  | { kind: "fire"; resetAt: number }
  | { kind: "rearm"; entry: UsageResume }
  | { kind: "stop"; problem?: string };

const ACTIVE = new Set(["running", "awaiting_user", "cancelling"]);

/** The next step for one armed session. Pure, for the tests. */
export function resumeStep(entry: UsageResume, view: ResumeView | null, now: number): ResumeStep {
  if (!entry.armed) return { kind: "wait", fireAt: null };
  if (!view || view.archived) return { kind: "stop" };
  const p = view.projection;
  if (entry.awaiting !== undefined) {
    if (p.foregroundStarts < entry.awaiting) return { kind: "wait", fireAt: null };
    if (p.foregroundStarts > entry.awaiting) return { kind: "stop" };
    if (ACTIVE.has(p.foreground)) return { kind: "wait", fireAt: null };
    // The continue ran. Hit the limit again: wait for the next reset.
    if (p.quotaFailure) {
      const { awaiting: _started, ...armed } = entry;
      return { kind: "rearm", entry: { ...armed, starts: p.foregroundStarts } };
    }
    return { kind: "stop" };
  }
  if (p.foregroundStarts !== entry.starts || view.sending || p.queue.sending) return { kind: "stop" };
  // The turn that ran into the limit can still be finishing when the limit
  // is reported (and when autopilot ticks the card): wait for it to settle.
  // Another turn starting changes the count above, and cancels instead.
  if (ACTIVE.has(p.foreground)) return { kind: "wait", fireAt: null };
  if (!p.quotaFailure) return { kind: "stop" };
  const reset = (entry.useTypedReset ? p.quotaResetAt : undefined) ?? quotaResetAt(p.quota);
  if (reset === null) {
    return entry.firedForReset !== undefined ? { kind: "stop", problem: t("The limit was reached again and no reset time was given. Continue by hand when it lifts.") } : { kind: "stop" };
  }
  if (entry.firedForReset !== undefined && reset <= entry.firedForReset) {
    return { kind: "stop", problem: t("The limit was still reached after its reset. Continue by hand when it lifts.") };
  }
  const fireAt = reset + RESET_MARGIN_MS;
  return fireAt <= now ? { kind: "fire", resetAt: reset } : { kind: "wait", fireAt };
}

/** The slice of the store the scheduler reads and drives. */
export type ResumeStore = {
  getState: () => {
    usageResume: Record<string, UsageResume>;
    resumeView: (sessionId: string) => ResumeView | null;
    endUsageResume: (sessionId: string, problem?: string) => void;
    rearmUsageResume: (sessionId: string, entry: UsageResume) => void;
    continueAfterReset: (sessionId: string, resetAt: number) => Promise<void>;
  };
  subscribe: (listener: () => void) => () => void;
};

/**
 * Watches every armed session and sends its continue when its time comes.
 * Runs once per app window (not on the phone, which would send it twice).
 * Returns the stop.
 */
export function startUsageResume(store: ResumeStore, now: () => number = Date.now): () => void {
  const timers = new Map<string, { fireAt: number; timer: ReturnType<typeof setTimeout> }>();
  let evaluating = false;
  let again = false;
  let stopped = false;

  const clear = (id: string) => {
    const held = timers.get(id);
    if (held) clearTimeout(held.timer);
    timers.delete(id);
  };
  const schedule = (id: string, fireAt: number) => {
    if (timers.get(id)?.fireAt === fireAt) return;
    clear(id);
    const timer = setTimeout(() => {
      timers.delete(id);
      evaluate();
    }, Math.max(0, Math.min(fireAt - now(), MAX_TIMER_MS)));
    timers.set(id, { fireAt, timer });
  };

  function evaluate() {
    if (stopped) return;
    if (evaluating) {
      again = true;
      return;
    }
    evaluating = true;
    try {
      do {
        again = false;
        const state = store.getState();
        const armed = Object.entries(state.usageResume).filter(([, entry]) => entry.armed);
        for (const id of [...timers.keys()]) if (!armed.some(([key]) => key === id)) clear(id);
        for (const [id, entry] of armed) {
          const step = resumeStep(entry, state.resumeView(id), now());
          if (step.kind === "wait") {
            if (step.fireAt === null) clear(id);
            else schedule(id, step.fireAt);
          } else if (step.kind === "stop") {
            clear(id);
            state.endUsageResume(id, step.problem);
          } else if (step.kind === "rearm") {
            state.rearmUsageResume(id, step.entry);
          } else {
            clear(id);
            void state.continueAfterReset(id, step.resetAt);
          }
        }
      } while (again);
    } finally {
      evaluating = false;
    }
  }

  const unsubscribe = store.subscribe(evaluate);
  evaluate();
  return () => {
    stopped = true;
    unsubscribe();
    for (const id of [...timers.keys()]) clear(id);
  };
}
