import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EventEnvelope, QuotaSnapshot, SessionEvent } from "@thingmaker/contracts";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class { onmessage: unknown = null; } }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { useStore } from "./store";
import { applyEvent, emptyProjection, limitWords, type Projection } from "./projection";
import { useLanguageForTests } from "./i18n";
import { formatWait, quotaResetAt, resetCountdown, RESET_MARGIN_MS, startUsageResume } from "./usageReset";
import { QuotaRecovery } from "./components/QuotaRecovery";

const MINUTE = 60_000;
// 15 December 2026, 15:47 on this machine's clock.
const NOW = new Date(2026, 11, 15, 15, 47).getTime();
const RESET = new Date(2026, 11, 15, 17, 10).getTime();

function spent(resetMs: number): QuotaSnapshot {
  return { provider: "claude", status: "rejected", observedAtUnixMs: NOW, windows: [{ kind: "five_hour", usedPercent: 100, resetsAt: resetMs / 1000 }] };
}

function exhausted(resetMs: number | null, starts = 1): Projection {
  const projection = emptyProjection();
  projection.foreground = "failed";
  projection.quotaFailure = true;
  projection.foregroundStarts = starts;
  projection.quota = resetMs === null ? null : spent(resetMs);
  return projection;
}

function setProjection(change: (projection: Projection) => void) {
  const session = useStore.getState().sessions.s1!;
  const projection = { ...session.projection };
  change(projection);
  useStore.setState({ sessions: { ...useStore.getState().sessions, s1: { ...session, projection } } });
}

function submits() {
  return invoke.mock.calls.filter(([command]) => command === "session_submit");
}

let stop: () => void = () => undefined;

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  useLanguageForTests("en");
  invoke.mockReset().mockImplementation(async (command: string, args: { requestId?: string }) => (
    command === "session_submit" ? { requestId: args.requestId, outcome: { outcome: "accepted" } } : null
  ));
  useStore.setState({
    sessions: { s1: { handle: { id: "s1", attachmentGeneration: "1" }, workspaceId: "w", snapshot: { provider: "claude", agentSessionId: "a1" }, projection: exhausted(RESET), inFlightRequestId: null, steerInFlight: false } },
    records: { w: [{ agentSessionId: "a1", archiveState: "active" }] },
    providers: [], accounts: {}, usage: {}, drafts: {}, error: null, usageResume: {},
  } as never);
  stop = startUsageResume(useStore);
});

afterEach(() => {
  stop();
  cleanup();
  vi.useRealTimers();
});

describe("reset countdown", () => {
  it("reads the reset of the window that is full", () => {
    expect(quotaResetAt(spent(RESET))).toBe(RESET);
    expect(quotaResetAt({ ...spent(RESET), windows: [
      { kind: "five_hour", usedPercent: 100, resetsAt: 2_000 },
      { kind: "seven_day", usedPercent: 12, resetsAt: 9_000 },
    ] })).toBe(2_000_000);
    expect(quotaResetAt({ ...spent(RESET), windows: [{ kind: "unknown", resetsAt: 5 }, { kind: "other", resetsAt: 3 }] })).toBe(3_000);
    expect(quotaResetAt({ ...spent(RESET), status: "allowed" })).toBeNull();
    expect(quotaResetAt(null)).toBeNull();
  });

  it("formats the wait rounded up, so it never reads early", () => {
    expect(formatWait(59_000)).toBe("less than a minute");
    expect(formatWait(61_000)).toBe("2 min");
    expect(formatWait(83 * MINUTE)).toBe("1 h 23 min");
    expect(formatWait(120 * MINUTE)).toBe("2 h");
    expect(formatWait((2 * 24 + 3) * 60 * MINUTE)).toBe("2 d 3 h");
    expect(formatWait(48 * 60 * MINUTE)).toBe("2 d");
  });

  it("says when, with the clock, in either language", () => {
    expect(resetCountdown(RESET, NOW, "en-US")).toMatch(/^Resets in 1 h 23 min · 5:10\sPM$/);
    expect(resetCountdown(RESET, RESET + 1, "en-US")).toMatch(/^Reset due · 5:10\sPM$/);
    expect(resetCountdown(RESET + 24 * 60 * MINUTE, NOW, "en-US")).toMatch(/^Resets in 1 d 1 h · Wed, Dec 16 5:10\sPM$/);
    useLanguageForTests("es");
    expect(resetCountdown(RESET, NOW, "es-ES")).toBe("Se reinicia en 1 h 23 min · 17:10");
  });
});

describe("continue after usage reset", () => {
  it("sends one continue a minute after the reset, and not before", async () => {
    act(() => useStore.getState().setUsageResume("s1", true));
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW - 1_000); });
    expect(submits()).toHaveLength(0);
    await act(async () => { await vi.advanceTimersByTimeAsync(2_000); });
    expect(submits()).toHaveLength(1);
    expect((submits()[0]![1] as { request: unknown }).request).toMatchObject({ text: "The usage limit has reset. Continue where you left off." });
    // The turn it started runs and succeeds: done, and nothing more is sent.
    act(() => setProjection((p) => { p.foregroundStarts = 2; p.foreground = "running"; p.quotaFailure = false; }));
    act(() => setProjection((p) => { p.foreground = "succeeded"; }));
    await act(async () => { await vi.advanceTimersByTimeAsync(10 * 60 * MINUTE); });
    expect(submits()).toHaveLength(1);
    expect(useStore.getState().usageResume.s1).toBeUndefined();
  });

  it("waits for the turn that hit the limit to finish, rather than cancelling", async () => {
    // The limit is reported while its turn is still finishing.
    act(() => setProjection((p) => { p.foreground = "running"; }));
    act(() => useStore.getState().setUsageResume("s1", true));
    expect(useStore.getState().usageResume.s1?.armed).toBe(true);
    act(() => setProjection((p) => { p.foreground = "failed"; }));
    expect(useStore.getState().usageResume.s1?.armed).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW + 1_000); });
    expect(submits()).toHaveLength(1);
  });

  it("still cancels when another turn starts while it waits", async () => {
    act(() => setProjection((p) => { p.foreground = "running"; }));
    act(() => useStore.getState().setUsageResume("s1", true));
    act(() => setProjection((p) => { p.foregroundStarts = 2; }));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    await act(async () => { await vi.advanceTimersByTimeAsync(3 * 60 * MINUTE); });
    expect(submits()).toHaveLength(0);
  });

  it("turning it off cancels it", async () => {
    act(() => useStore.getState().setUsageResume("s1", true));
    await act(async () => { await vi.advanceTimersByTimeAsync(30 * MINUTE); });
    act(() => useStore.getState().setUsageResume("s1", false));
    await act(async () => { await vi.advanceTimersByTimeAsync(3 * 60 * MINUTE); });
    expect(submits()).toHaveLength(0);
  });

  it("does not fire once the person has sent something else", async () => {
    act(() => useStore.getState().setUsageResume("s1", true));
    // A message of theirs is on its way, then its turn runs and settles.
    act(() => useStore.setState({ sessions: { s1: { ...useStore.getState().sessions.s1!, inFlightRequestId: "theirs" } } }));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    act(() => useStore.getState().setUsageResume("s1", true));
    act(() => setProjection((p) => { p.foregroundStarts = 2; p.foreground = "failed"; p.quotaFailure = true; }));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    await act(async () => { await vi.advanceTimersByTimeAsync(3 * 60 * MINUTE); });
    expect(submits()).toHaveLength(0);
  });

  it("does not fire for an archived or continued session", async () => {
    act(() => useStore.getState().setUsageResume("s1", true));
    act(() => useStore.setState({ records: { w: [{ agentSessionId: "a1", archiveState: "archived" }] } as never }));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    act(() => useStore.setState({ records: { w: [{ agentSessionId: "a1", archiveState: "active" }] } as never }));
    act(() => useStore.getState().setUsageResume("s1", true));
    // Preparing a continuation elsewhere ends it (prepareQuotaContinuation).
    act(() => useStore.getState().endUsageResume("s1"));
    await act(async () => { await vi.advanceTimersByTimeAsync(3 * 60 * MINUTE); });
    expect(submits()).toHaveLength(0);
  });

  it("waits for the next reset when the continue hits the limit again, and never loops", async () => {
    act(() => useStore.getState().setUsageResume("s1", true));
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });
    expect(submits()).toHaveLength(1);
    const next = RESET + 5 * 60 * MINUTE;
    act(() => setProjection((p) => { p.foregroundStarts = 2; p.foreground = "running"; p.quotaFailure = false; }));
    act(() => setProjection((p) => { p.foreground = "failed"; p.quotaFailure = true; p.quota = spent(next); }));
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: true, starts: 2 });
    await act(async () => { await vi.advanceTimersByTimeAsync(4 * 60 * MINUTE); });
    expect(submits()).toHaveLength(1);
    await act(async () => { await vi.advanceTimersByTimeAsync(next + RESET_MARGIN_MS - Date.now()); });
    expect(submits()).toHaveLength(2);
    // Refused again, naming the same reset: it stops and says so.
    act(() => setProjection((p) => { p.foregroundStarts = 3; p.foreground = "running"; p.quotaFailure = false; }));
    act(() => setProjection((p) => { p.foreground = "failed"; p.quotaFailure = true; p.quota = spent(next); }));
    await act(async () => { await vi.advanceTimersByTimeAsync(60 * MINUTE); });
    expect(submits()).toHaveLength(2);
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: false, problem: expect.stringContaining("still reached") });
  });

  it("stops with the reason when the continue cannot be sent", async () => {
    invoke.mockImplementation(async (command: string) => (command === "session_submit" ? { outcome: { outcome: "rejected", error: { code: "NOT_READY", message: "the agent exited", retry: "user_action" } } } : null));
    act(() => useStore.getState().setUsageResume("s1", true));
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: false, problem: "Could not continue after the reset: the agent exited" });
    expect(useStore.getState().sessions.s1!.inFlightRequestId).toBeNull();
  });
});

describe("the usage limit card", () => {
  it("shows the countdown and a toggle that outlives the panel", () => {
    const first = render(<QuotaRecovery sessionId="s1" />);
    expect(screen.getByText(/^Resets in 1 h 23 min · /)).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "Continue after usage reset" }));
    expect(useStore.getState().usageResume.s1?.armed).toBe(true);
    first.unmount();
    render(<QuotaRecovery sessionId="s1" />);
    expect((screen.getByRole("checkbox", { name: "Continue after usage reset" }) as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText(/Stays on while ThingMaker is open/)).toBeTruthy();
  });

  it("offers neither without a reset time", () => {
    setProjection((p) => { p.quota = null; });
    render(<QuotaRecovery sessionId="s1" />);
    expect(screen.getByRole("region", { name: "Continue after a usage limit" })).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.queryByText(/Resets in/)).toBeNull();
  });
});

describe("the limit's transcript line", () => {
  const claude = "The agent rejected the request: Internal error: You've hit your 5-hour limit · resets 5:10pm (Europe/Madrid): {\"poolId\":\"plan\",\"meterId\":\"five_hour\",\"resetsAt\":\"2026-12-15T16:10:00.000Z\",\"errorKind\":\"rate_limit\"}";
  let sequence = 0;
  const envelope = (payload: SessionEvent): EventEnvelope => ({ apiVersion: 1, session: { id: "s", attachmentGeneration: "1" }, sequence: String(++sequence), payload });

  it("keeps the provider's sentence and puts the payload behind details", () => {
    expect(limitWords(claude)).toBe("You've hit your 5-hour limit · resets 5:10pm (Europe/Madrid)");
    expect(limitWords("The agent rejected the request: Internal error: You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro) or try again at 5:10 PM.")).toBe("You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro) or try again at 5:10 PM");
    const projection = emptyProjection();
    applyEvent(projection, envelope({ type: "turn", effect: "started", kind: "foreground" }));
    applyEvent(projection, envelope({ type: "quota", ...spent(RESET) }));
    applyEvent(projection, envelope({ type: "turn", effect: "settled", kind: "foreground", phase: "failed", error: claude }));
    expect(projection.foregroundStarts).toBe(1);
    expect(projection.cards.at(-1)).toMatchObject({
      kind: "turn",
      text: "The turn stopped at the usage limit: You've hit your 5-hour limit · resets 5:10pm (Europe/Madrid)",
      detail: `foreground turn failed (${claude})`,
    });
    // Any other failure keeps its line as it was.
    applyEvent(projection, envelope({ type: "turn", effect: "started", kind: "foreground" }));
    applyEvent(projection, envelope({ type: "turn", effect: "settled", kind: "foreground", phase: "failed", error: "provider error" }));
    expect(projection.cards.at(-1)).toMatchObject({ kind: "turn", text: "foreground turn failed (provider error)" });
    expect(projection.foregroundStarts).toBe(2);
  });
});
