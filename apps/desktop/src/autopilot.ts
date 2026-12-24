/**
 * Autopilot for usage limits, one setting per session (the rocket beside the
 * context ring).
 *
 * While it is on:
 * - every usage-limit card of the session starts with "Continue after usage
 *   reset" ticked (usageReset.ts does the waiting and the sending, and
 *   cancels when the person sends something first). The card can still be
 *   unticked; that card then stays unticked.
 * - the session's helpers (its delegated jobs) wait out their own provider's
 *   limit until it resets, however long, and carry on: the supervisor does
 *   that (`Delegation::set_wait_out_limits`).
 *
 * It is kept across restarts. After one, it acts only on limits a turn runs
 * into from then on: a limit read back from the conversation's history, or
 * an account found spent as the app opens, never sends anything.
 */
import type { Projection } from "./projection";
import { quotaResetAt, type UsageResume } from "./usageReset";
import type { SessionHandle } from "@thingmaker/contracts";

/** Where the sessions on autopilot are kept: their agent session ids. */
export const AUTOPILOT_KEY = "limit_autopilot";

/** How much earlier than its turn's start a reading may be stamped and still
 *  belong to that turn (clocks of two processes). */
const SKEW_MS = 5_000;

/**
 * Whether autopilot ticks this session's card now: the `observedAtUnixMs` of
 * the reading it arms for, or `null`.
 *
 * Only a limit a turn ran into during this app run (`liveTurnAt`), with a
 * reset still to come, that autopilot has not armed for already (`handled`),
 * on a card not already ticked.
 */
export function autopilotArms(
  projection: Pick<Projection, "quotaFailure" | "quota">,
  liveTurnAt: number | undefined,
  entry: UsageResume | undefined,
  handled: number | undefined,
  now: number,
): number | null {
  if (entry?.armed || liveTurnAt === undefined) return null;
  const quota = projection.quota;
  if (!projection.quotaFailure || !quota) return null;
  if (quota.observedAtUnixMs < liveTurnAt - SKEW_MS) return null;
  if (handled !== undefined && quota.observedAtUnixMs <= handled) return null;
  const reset = quotaResetAt(quota);
  if (reset === null || reset <= now) return null;
  return quota.observedAtUnixMs;
}

/**
 * With account switching on "Ask me", waiting for the reset is what happens
 * unless the person chooses something else, so the card starts ticked. Names
 * the refusal a turn of this app run stopped at and nobody has dealt with, or
 * `null`: a card is ticked once, and stays unticked if the person unticks it.
 */
export function unansweredRefusal(session: {
  projection: Pick<Projection, "foreground" | "foregroundStarts" | "quotaFailure" | "quotaRefusalId">;
  liveTurnAt?: number;
  continuedQuotaRefusalId?: string;
}): string | null {
  const { foreground, foregroundStarts, quotaFailure, quotaRefusalId } = session.projection;
  // A turn that ended well has nothing to go on with.
  if (!quotaFailure || session.liveTurnAt === undefined || (foreground !== "failed" && foreground !== "unknown")) return null;
  if (quotaRefusalId !== undefined && session.continuedQuotaRefusalId === quotaRefusalId) return null;
  return `${foregroundStarts}:${quotaRefusalId ?? ""}`;
}

/** The slice of the store autopilot reads and drives. */
export type AutopilotStore = {
  getState: () => {
    autopilot: Record<string, true>;
    sessions: Record<string, { handle: SessionHandle; snapshot: { agentSessionId?: string | null } }>;
    autoArmLimits: () => void;
  };
  subscribe: (listener: () => void) => () => void;
};

/**
 * Watches the sessions on autopilot: ticks their new limit cards, and tells
 * the supervisor which ones' helpers wait limits out (again after a restart,
 * as each session is reopened). Desktop only. Returns the stop.
 */
export function startAutopilot(store: AutopilotStore, waitOutLimits: (handle: SessionHandle, on: boolean) => Promise<unknown>): () => void {
  const told = new Map<string, boolean>();
  let running = false;
  const check = () => {
    if (running) return;
    running = true;
    try {
      const state = store.getState();
      state.autoArmLimits();
      for (const session of Object.values(store.getState().sessions)) {
        const agent = session.snapshot.agentSessionId;
        const on = Boolean(agent && state.autopilot[agent]);
        if ((told.get(session.handle.id) ?? false) === on) continue;
        told.set(session.handle.id, on);
        // Told once per change: a host that cannot take it is not asked again on
        // every update.
        void waitOutLimits(session.handle, on).catch(() => undefined);
      }
    } finally {
      running = false;
    }
  };
  const unsubscribe = store.subscribe(check);
  check();
  return unsubscribe;
}
