/**
 * Crew: Home's cards, the digest the widgets show, the chime's moments, and
 * the house button that opens Home.
 */
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { JobView, Snapshot } from "@thingmaker/contracts";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => {
    throw new Error("invoke is not available in tests");
  }),
  Channel: class {
    onmessage: ((event: unknown) => void) | null = null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { EMPTY_SESSION_USAGE, isWorkerIn, useStore, type LiveSession } from "./store";
import { emptyProjection } from "./projection";
import { crewCards, crewDigest, crewState, digestKey, needsChime, sinceLabel, type CrewInput } from "./crewOverview";
import { chimeAllowed } from "./chime";
import { crewHeadline } from "./components/CrewWidget";
import { HomeView } from "./components/HomeView";

function session(id: string, patch: Partial<LiveSession> = {}, provider = "claude"): LiveSession {
  const handle = { id, attachmentGeneration: "1" };
  const projection = emptyProjection();
  projection.attachment = "attached";
  projection.process = "ready";
  return {
    handle,
    workspaceId: "w1",
    snapshot: { handle, agentSessionId: `a-${id}`, provider } as unknown as Snapshot,
    projection,
    inFlightRequestId: null,
    steerInFlight: false,
    attention: "none",
    openedAt: 0,
    turnStartedAt: null,
    lastEventAt: 1_000,
    usage: EMPTY_SESSION_USAGE,
    ...patch,
  };
}

const job = (worker: string, status: JobView["status"], workerSession?: string) =>
  ({ id: `j-${worker}`, orchestrator: "lead", worker, provider: "codex", task: `${worker} task`, status, toolCalls: 0, attempts: 0, startedAtUnixMs: 0, ...(workerSession ? { workerSession } : {}) }) as JobView;

function input(sessions: Record<string, LiveSession>, extra: Partial<CrewInput> = {}): CrewInput {
  const jobs = extra.jobs ?? {};
  return {
    sessions,
    records: {},
    workspaces: [{ id: "w1", displayPath: "/Users/someone/garden", canonicalRoot: "/Users/someone/garden" }] as CrewInput["workspaces"],
    repoInfo: { w1: { head: "feature/invites", detached: false, ahead: 0, behind: 0 } } as CrewInput["repoInfo"],
    jobs,
    teams: {},
    quickWorkspaceIds: new Set(),
    notes: {},
    isWorker: (id, live) => isWorkerIn({ jobs, records: {} }, id, live),
    title: (live) => `Task ${live.handle.id}`,
    ...extra,
  };
}

afterEach(cleanup);

describe("crew cards", () => {
  it("orders sessions by how urgently they need you", () => {
    const working = session("working");
    working.projection.foreground = "running";
    const turn = session("turn", { attention: "completed" });
    const needs = session("needs", { attention: "needs_input" });
    const failed = session("failed", { attention: "failed" });
    const idle = session("idle");
    const cards = crewCards(input({ idle, turn, working, failed, needs }));
    expect(cards.map((card) => card.state)).toEqual(["needs", "failed", "working", "turn", "idle"]);
    expect(cards[0]!.project).toBe("garden");
    expect(cards[0]!.branch).toBe("feature/invites");
  });

  it("counts plan progress and names the step under way", () => {
    const lead = session("lead");
    lead.projection.foreground = "running";
    lead.projection.plan = {
      key: "p",
      content: { planType: "items", id: "p", entries: [{ content: "Find it", status: "completed" }, { content: "Fix it", status: "in_progress" }, { content: "Test it", status: "pending" }] },
    };
    const [card] = crewCards(input({ lead }));
    expect(card).toMatchObject({ done: 1, total: 3, step: "Fix it", line: "Fix it", state: "working" });
  });

  it("puts helpers on their lead's card instead of cards of their own", () => {
    const lead = session("lead");
    const worker = session("worker", {}, "codex");
    const jobs = { lead: [job("Coder", "running", "worker")] };
    const cards = crewCards(input({ lead, worker }, { jobs }));
    expect(cards.map((card) => card.id)).toEqual(["lead"]);
    expect(cards[0]).toMatchObject({ state: "working", helpers: 1, line: "A helper is working" });
    expect(cards[0]!.team.map((member) => member.provider)).toEqual(["claude", "codex"]);
  });

  it("says a limit stopped a session that is not running", () => {
    const limited = session("limited");
    limited.projection.quotaFailure = true;
    expect(crewState(limited, 0)).toBe("failed");
    expect(crewCards(input({ limited }))[0]!.line).toBe("Usage limit reached");
  });

  it("reports what the workspace's trust decided, newest first", () => {
    const lead = session("lead");
    lead.projection.cards.push(
      { kind: "permission", key: "1", requestId: "1", title: "Edit a.ts", decision: "allowed" },
      { kind: "permission", key: "2", requestId: "2", title: "Run npm test", decision: "allowed" },
    );
    expect(crewCards(input({ lead }))[0]!.decisions.map((decision) => decision.title)).toEqual(["Run npm test", "Edit a.ts"]);
  });

  it("carries a Big Thing's question on the card", () => {
    const lead = session("lead", { attention: "needs_input" });
    const [card] = crewCards(input({ lead }, { notes: { lead: "Group the changelog by area or by date?" } }));
    expect(card).toMatchObject({ state: "needs", line: "Asked a question", note: "Group the changelog by area or by date?" });
  });
});

describe("crew digest", () => {
  it("counts every state, keeps a dozen sessions and leaves out the details", () => {
    const sessions: Record<string, LiveSession> = {};
    for (let i = 0; i < 15; i++) sessions[`s${i}`] = session(`s${i}`);
    sessions.s0!.attention = "needs_input";
    const digest = crewDigest(crewCards(input(sessions)), 42);
    expect(digest.counts).toEqual({ needs: 1, failed: 0, working: 0, turn: 0, idle: 14 });
    expect(digest.sessions).toHaveLength(12);
    expect(Object.keys(digest.sessions[0]!).sort()).toEqual(["done", "helpers", "id", "line", "project", "provider", "state", "title", "total", "workspaceId"]);
  });

  it("only changes key when what it says changes", () => {
    const cards = crewCards(input({ a: session("a") }));
    expect(digestKey(crewDigest(cards, 1))).toBe(digestKey(crewDigest(cards, 2)));
  });
});

describe("chime", () => {
  it("rings when a session comes to need you or finishes, not on the first look or while working", () => {
    expect(needsChime(undefined, "needs")).toBe(false);
    expect(needsChime("working", "working")).toBe(false);
    expect(needsChime("working", "turn")).toBe(true);
    expect(needsChime("working", "needs")).toBe(true);
    expect(needsChime("working", "failed")).toBe(true);
    expect(needsChime("turn", "working")).toBe(false);
  });

  it("keeps to its switch and to quiet hours", () => {
    const at = (hours: number) => new Date(2026, 10, 30, hours, 0);
    expect(chimeAllowed({ crewChime: true, quietHoursStart: "22:00", quietHoursEnd: "08:00" }, at(12))).toBe(true);
    expect(chimeAllowed({ crewChime: true, quietHoursStart: "22:00", quietHoursEnd: "08:00" }, at(23))).toBe(false);
    expect(chimeAllowed({ crewChime: false, quietHoursStart: "00:00", quietHoursEnd: "00:00" }, at(12))).toBe(false);
    expect(chimeAllowed({ quietHoursStart: "00:00", quietHoursEnd: "00:00" }, at(12))).toBe(true);
    expect(chimeAllowed(null)).toBe(false);
  });

  it("says how long in short words", () => {
    expect(sinceLabel(0, 30_000)).toBe("30s");
    expect(sinceLabel(0, 12 * 60_000)).toBe("12 min");
    expect(sinceLabel(0, 3 * 3_600_000)).toBe("3 h");
  });
});

describe("widget headline", () => {
  it("leads with what needs you, then your turn, then work", () => {
    const counts = { needs: 0, failed: 0, working: 0, turn: 0, idle: 0 };
    expect(crewHeadline(null).text).toBe("No sessions open");
    expect(crewHeadline({ at: 0, sessions: [], counts: { ...counts, needs: 1, failed: 1, working: 3 } })).toEqual({ tone: "needs", text: "2 need you" });
    expect(crewHeadline({ at: 0, sessions: [], counts: { ...counts, turn: 1, working: 2 } })).toEqual({ tone: "turn", text: "Your turn" });
    expect(crewHeadline({ at: 0, sessions: [], counts: { ...counts, working: 2 } })).toEqual({ tone: "working", text: "2 working" });
  });
});

describe("Home", () => {
  beforeEach(() => {
    useStore.setState({
      sessions: {},
      jobs: {},
      teams: {},
      records: {},
      crewNotes: {},
      quickChats: [],
      workspaces: [{ id: "w1", displayPath: "/Users/someone/garden", canonicalRoot: "/Users/someone/garden" }] as never,
      repoInfo: {},
      settings: null,
    });
  });

  it("groups the cards, filters them, and shows a session's details", () => {
    const working = session("working");
    working.projection.foreground = "running";
    working.projection.title = "Fix invite emails";
    const waiting = session("waiting", { attention: "completed" });
    waiting.projection.title = "Polish the whiteboard";
    useStore.setState({ sessions: { working, waiting } });
    render(<HomeView />);
    expect(screen.getByRole("heading", { name: "Your crew" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Working" })).toBeTruthy();
    expect(screen.getByRole("region", { name: "Your turn" })).toBeTruthy();

    fireEvent.click(within(screen.getByRole("group", { name: "Show" })).getByRole("button", { name: /^Your turn/ }));
    expect(screen.queryByRole("region", { name: "Working" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /Polish the whiteboard/ }));
    const details = screen.getByRole("complementary", { name: "Session details" });
    expect(details.textContent).toContain("Polish the whiteboard");
  });

  it("opens from the house button", async () => {
    const { Sidebar } = await import("./components/Sidebar");
    useStore.setState({ view: { kind: "welcome" } });
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: "Home: your crew" }));
    expect(useStore.getState().view).toEqual({ kind: "home" });
  });
});
