/**
 * The crew at a glance: one card per open session, worked out from what the
 * store already holds (the projection each session's events build, its jobs,
 * its team), so Home, the desktop widget and the phone's widgets all say the
 * same thing. Nothing here asks the host for anything.
 *
 * Workers a lead started for its team are not cards of their own: they show
 * on their lead's card. Permission requests are answered by the workspace's
 * trust. Big Thing questions and quota choices can both need an answer.
 */
import { PROVIDER_LABELS, type Combo, type CrewDigest, type CrewDigestSession, type CrewState, type JobView, type PlanEntry, type Provider, type RepositoryInfo, type SessionRecord, type ToolPatch, type WorkspaceRecord } from "@thingmaker/contracts";
import { t } from "./i18n";
import { stepDoing, stepOf } from "./toolSteps";
import { jobAttention } from "./team";
import type { AttentionKind, LiveSession } from "./store";
import type { BotState } from "./components/TinyBot";

/** Most urgent first: the order of Home's groups and of the digest. */
export const CREW_ORDER: CrewState[] = ["needs", "failed", "working", "turn", "idle"];

/** How many sessions a digest carries to the widgets. */
export const DIGEST_LIMIT = 12;

export type CrewMemberDot = { provider: Provider; working: boolean };

export type CrewCard = CrewDigestSession & {
  providerLabel: string;
  branch: string | null;
  /** The plan step under way, or the next one. */
  step: string | null;
  plan: PlanEntry[];
  /** The lead and each helper with a job open or just finished. */
  team: CrewMemberDot[];
  /** When the current turn started, or when the session last heard anything. */
  since: number;
  /** The newest command it ran, with the tail of its output. */
  command: string | null;
  /** What the workspace's trust decided for the agent, newest first. */
  decisions: { title: string; decision: string }[];
  /** Big Thing's own words, when it asked for something. */
  note: string | null;
};

export type CrewInput = {
  sessions: Record<string, LiveSession>;
  records: Record<string, SessionRecord[]>;
  workspaces: WorkspaceRecord[];
  repoInfo: Record<string, RepositoryInfo | null>;
  jobs: Record<string, JobView[]>;
  teams: Record<string, Combo>;
  quickWorkspaceIds: Set<string>;
  /** Big Thing notices by session key (see the store's `crewNotes`). */
  notes: Record<string, string>;
  isWorker: (id: string, session: LiveSession) => boolean;
  title: (session: LiveSession) => string;
};

const OPEN_JOB = new Set(["starting", "running", "waiting"]);
const RUNNING = new Set(["running", "cancelling", "awaiting_user"]);

function basename(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || path;
}

function capitalize(text: string): string {
  return text ? text.charAt(0).toUpperCase() + text.slice(1) : text;
}

/** How a session stands, from its attention, its turn and its helpers. */
export function crewState(session: Pick<LiveSession, "attention" | "projection">, openJobs: number, jobs?: JobView[]): CrewState {
  const attention: AttentionKind = jobAttention(session.attention, jobs);
  if (attention === "needs_input") return "needs";
  if (session.projection.quotaFailure && !RUNNING.has(session.projection.foreground)) return "failed";
  if (RUNNING.has(session.projection.foreground) || openJobs > 0) return "working";
  if (attention === "failed") return "failed";
  if (attention === "completed") return "turn";
  return "idle";
}

function planOf(session: LiveSession): PlanEntry[] {
  const content = session.projection.plan?.content;
  return content && content.planType === "items" ? content.entries : [];
}

function lastShell(session: LiveSession): ToolPatch | undefined {
  let found: ToolPatch | undefined;
  for (const tool of session.projection.toolCalls.values()) if (tool.toolKind === "execute") found = tool;
  return found;
}

function commandOf(tool: ToolPatch | undefined): string | null {
  if (!tool) return null;
  const input = tool.rawInput && typeof tool.rawInput === "object" ? (tool.rawInput as Record<string, unknown>) : null;
  const raw = input?.command;
  const command = typeof raw === "string" ? raw : Array.isArray(raw) ? raw.join(" ") : (tool.title ?? "");
  if (!command.trim()) return null;
  const output = tool.rawOutput && typeof tool.rawOutput === "object" ? (tool.rawOutput as Record<string, unknown>) : null;
  const text = [output?.stdout, output?.output, output?.stderr, typeof tool.rawOutput === "string" ? tool.rawOutput : null]
    .filter((part): part is string => typeof part === "string" && part.trim() !== "")
    .join("\n");
  const tail = text.trimEnd().split("\n").slice(-4).join("\n");
  return `$ ${command.length > 200 ? `${command.slice(0, 199)}…` : command}${tail ? `\n${tail}` : ""}`;
}

/** The one line under a card's title. */
function lineFor(state: CrewState, session: LiveSession, roots: string[], step: string | null, openJobs: number, note: string | null): string {
  switch (state) {
    case "needs":
      return note ? t("Asked a question") : t("Waiting for your answer");
    case "failed":
      if (session.projection.quotaFailure) return t("Usage limit reached");
      return session.projection.process === "exited" ? t("Stopped") : t("The last turn failed");
    case "turn":
      return t("Finished · your turn");
    case "idle":
      return t("Idle");
    case "working": {
      if (!RUNNING.has(session.projection.foreground)) return openJobs === 1 ? t("A helper is working") : t("{count} helpers working", { count: openJobs });
      if (session.projection.foreground === "cancelling") return t("Cancelling");
      let running: ToolPatch | undefined;
      for (const tool of session.projection.toolCalls.values()) if (tool.status === "in_progress" || tool.status === "pending") running = tool;
      if (running) return capitalize(stepDoing(stepOf(running, roots)));
      return step ?? t("Thinking");
    }
  }
}

export function crewCards(input: CrewInput): CrewCard[] {
  const cards: CrewCard[] = [];
  for (const [id, session] of Object.entries(input.sessions)) {
    if (input.isWorker(id, session)) continue;
    const workspace = input.workspaces.find((entry) => entry.id === session.workspaceId);
    const roots = workspace ? [workspace.canonicalRoot, workspace.displayPath] : [];
    const jobs = input.jobs[id] ?? [];
    const open = jobs.filter((job) => OPEN_JOB.has(job.status));
    const state = crewState(session, open.length, open);
    const plan = planOf(session);
    const done = plan.filter((entry) => entry.status === "completed").length;
    const current = plan.find((entry) => entry.status === "in_progress") ?? plan.find((entry) => entry.status !== "completed");
    const step = current?.content ?? null;
    const note = input.notes[id] ?? null;
    const provider = session.snapshot.provider;
    const helpers = new Map<string, CrewMemberDot>();
    for (const job of jobs) {
      const key = job.workerSession ?? job.worker;
      const previous = helpers.get(key);
      helpers.set(key, { provider: job.provider, working: (previous?.working ?? false) || OPEN_JOB.has(job.status) });
    }
    const team: CrewMemberDot[] = [{ provider, working: RUNNING.has(session.projection.foreground) }, ...helpers.values()];
    const decisions = session.projection.cards
      .flatMap((card) => (card.kind === "permission" ? [{ title: card.title ?? t("A tool"), decision: card.decision }] : []))
      .slice(-5)
      .reverse();
    cards.push({
      id,
      workspaceId: session.workspaceId,
      title: input.title(session),
      project: input.quickWorkspaceIds.has(session.workspaceId) ? t("Quick chat") : workspace ? basename(workspace.displayPath) : "",
      provider,
      providerLabel: provider === "gemini" ? "Antigravity" : PROVIDER_LABELS[provider],
      state,
      line: lineFor(state, session, roots, step, open.length, note),
      done,
      total: plan.length,
      helpers: open.length,
      branch: input.repoInfo[session.workspaceId]?.head ?? null,
      step,
      plan,
      team,
      since: (state === "working" ? session.turnStartedAt : null) ?? session.lastEventAt ?? session.openedAt,
      command: commandOf(lastShell(session)),
      decisions,
      note,
    });
  }
  return cards.sort((a, b) => CREW_ORDER.indexOf(a.state) - CREW_ORDER.indexOf(b.state) || b.since - a.since);
}

/** The small summary the desktop widget and the phone show. */
export function crewDigest(cards: CrewCard[], at: number): CrewDigest {
  const counts = { needs: 0, failed: 0, working: 0, turn: 0, idle: 0 };
  for (const card of cards) counts[card.state] += 1;
  const sessions = cards.slice(0, DIGEST_LIMIT).map(({ id, workspaceId, title, project, provider, state, line, done, total, helpers }) => ({
    id,
    workspaceId,
    title: title.length > 80 ? `${title.slice(0, 79)}…` : title,
    project,
    provider,
    state,
    line: line.length > 100 ? `${line.slice(0, 99)}…` : line,
    done,
    total,
    helpers,
  }));
  return { at, counts, sessions };
}

/** What a digest says, without when: equal keys need no new publish. */
export function digestKey(digest: CrewDigest): string {
  return JSON.stringify([digest.counts, digest.sessions]);
}

/** Whether a session just came to need you: the moment the chime is for. */
export function needsChime(previous: CrewState | undefined, next: CrewState): boolean {
  if (previous === undefined || previous === next) return false;
  return next === "needs" || next === "turn" || next === "failed";
}

/** A compact "how long" for a card's corner: 45s, 12 min, 3 h, 2 d. */
export function sinceLabel(since: number, now: number): string {
  const seconds = Math.max(0, Math.floor((now - since) / 1000));
  if (seconds < 60) return t("{count}s", { count: seconds });
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return t("{count} min", { count: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return t("{count} h", { count: hours });
  return t("{count} d", { count: Math.floor(hours / 24) });
}

export function stateLabel(state: CrewState): string {
  switch (state) {
    case "needs":
      return t("Needs you");
    case "failed":
      return t("Stopped");
    case "working":
      return t("Working");
    case "turn":
      return t("Your turn");
    default:
      return t("Idle");
  }
}

export function botState(state: CrewState): BotState {
  return state === "working" ? "working" : state === "failed" ? "done" : "idle";
}
