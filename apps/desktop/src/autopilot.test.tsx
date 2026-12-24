import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QuotaSnapshot } from "@thingmaker/contracts";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class { onmessage: unknown = null; } }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { useStore } from "./store";
import { emptyProjection, type Projection } from "./projection";
import { useLanguageForTests } from "./i18n";
import { RESET_MARGIN_MS, startUsageResume } from "./usageReset";
import { AUTOPILOT_KEY, autopilotArms, startAutopilot } from "./autopilot";
import { api } from "./ipc";
import { AutopilotButton } from "./components/AutopilotButton";
import { QuotaRecovery } from "./components/QuotaRecovery";

const MINUTE = 60_000;
const NOW = new Date(2026, 11, 21, 12, 0).getTime();
const RESET = NOW + 90 * MINUTE;

function spent(observedAt: number, resetMs = RESET): QuotaSnapshot {
  return { provider: "claude", status: "rejected", observedAtUnixMs: observedAt, windows: [{ kind: "five_hour", usedPercent: 100, resetsAt: resetMs / 1000 }] };
}

function session(id: string, agent: string, projection: Projection, liveTurnAt?: number) {
  return { handle: { id, attachmentGeneration: "1" }, workspaceId: "w", snapshot: { provider: "claude", agentSessionId: agent }, projection, inFlightRequestId: null, steerInFlight: false, ...(liveTurnAt !== undefined ? { liveTurnAt } : {}) };
}

/** A turn this app run saw start runs into the limit. */
function hitLimit(id: string, observedAt = Date.now(), resetMs = RESET) {
  const current = useStore.getState().sessions[id]!;
  const projection = { ...current.projection, foreground: "failed" as const, quotaFailure: true, foregroundStarts: current.projection.foregroundStarts + 1, quota: spent(observedAt, resetMs) };
  useStore.setState({ sessions: { ...useStore.getState().sessions, [id]: { ...current, projection, liveTurnAt: observedAt - 1_000 } } });
}

const submits = () => invoke.mock.calls.filter(([command]) => command === "session_submit");
const helperCalls = () => invoke.mock.calls.filter(([command]) => command === "delegation_wait_out_limits").map(([, args]) => (args as { request: { handle: { id: string }; on: boolean } }).request);

let stops: Array<() => void> = [];
const start = () => { stops = [startUsageResume(useStore), startAutopilot(useStore, api.delegationWaitOutLimits)]; };

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  useLanguageForTests("en");
  invoke.mockReset().mockImplementation(async (command: string, args: { requestId?: string; key?: string }) => {
    if (command === "session_submit") return { requestId: args.requestId, outcome: { outcome: "accepted" } };
    return null;
  });
  useStore.setState({
    sessions: { s1: session("s1", "a1", emptyProjection()) },
    records: { w: [{ agentSessionId: "a1", archiveState: "active" }] },
    providers: [], accounts: {}, usage: {}, drafts: {}, error: null, usageResume: {}, autopilot: {}, autopilotHandled: {}, quotaAskHandled: {}, settings: null, odyssey: {},
  } as never);
});

afterEach(() => {
  for (const stop of stops) stop();
  stops = [];
  cleanup();
  vi.useRealTimers();
});

describe("the autopilot button", () => {
  it("turns autopilot on and off, and keeps it", () => {
    start();
    render(<AutopilotButton sessionId="s1" />);
    const button = screen.getByRole("button", { name: "Autopilot: continue after usage limits reset" });
    expect(button.getAttribute("aria-pressed")).toBe("false");
    expect(button.getAttribute("title")).toBe("Autopilot: continue after usage limits reset");
    expect(button.querySelector('path[d="M8.5 21h7"]')).toBeTruthy();
    fireEvent.click(button);
    expect(useStore.getState().autopilot).toEqual({ a1: true });
    expect(button.getAttribute("aria-pressed")).toBe("true");
    expect(button.className).toContain("autopilot-on");
    expect(button.querySelector('path[d="M10.3 17.5 12 21.8l1.7-4.3"]')).toBeTruthy();
    expect(invoke).toHaveBeenCalledWith("pref_set", { key: AUTOPILOT_KEY, value: ["a1"] });
    fireEvent.click(button);
    expect(useStore.getState().autopilot).toEqual({});
    expect(invoke).toHaveBeenLastCalledWith("pref_set", { key: AUTOPILOT_KEY, value: [] });
  });

  // A helper's own wait is the supervisor's (tests/delegation.rs): its job
  // waits for its provider's reset and carries on.
  it("arms the session's helpers in the supervisor, and disarms them when it is off", () => {
    start();
    act(() => useStore.getState().setAutopilot("s1", true));
    expect(helperCalls()).toEqual([{ handle: { id: "s1", attachmentGeneration: "1" }, on: true }]);
    act(() => useStore.getState().setAutopilot("s1", false));
    expect(helperCalls().at(-1)).toEqual({ handle: { id: "s1", attachmentGeneration: "1" }, on: false });
  });
});

describe("autopilot on a usage limit", () => {
  it("ticks a new limit card, which continues after the reset", async () => {
    start();
    act(() => useStore.getState().setAutopilot("s1", true));
    act(() => hitLimit("s1"));
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: true, by: "autopilot" });
    render(<QuotaRecovery sessionId="s1" />);
    expect((screen.getByRole("checkbox", { name: "Continue after usage reset" }) as HTMLInputElement).checked).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });
    expect(submits()).toHaveLength(1);
  });

  it("ticks the card already showing when it is turned on", () => {
    start();
    act(() => hitLimit("s1"));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    act(() => useStore.getState().setAutopilot("s1", true));
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: true, by: "autopilot" });
  });

  it("leaves a card the person unticked unticked, and ticks the next one", async () => {
    start();
    act(() => useStore.getState().setAutopilot("s1", true));
    act(() => hitLimit("s1"));
    render(<QuotaRecovery sessionId="s1" />);
    fireEvent.click(screen.getByRole("checkbox", { name: "Continue after usage reset" }));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });
    expect(submits()).toHaveLength(0);
    // They send something themselves, and that turn hits the next limit.
    act(() => hitLimit("s1", Date.now(), Date.now() + 60 * MINUTE));
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: true, by: "autopilot" });
  });

  it("turning it off cancels the waits it armed and keeps one ticked by hand", async () => {
    useStore.setState({ sessions: { ...useStore.getState().sessions, s2: session("s2", "a2", emptyProjection()) } } as never);
    start();
    act(() => useStore.getState().setAutopilot("s1", true));
    act(() => hitLimit("s1"));
    act(() => hitLimit("s2"));
    act(() => useStore.getState().setUsageResume("s2", true));
    act(() => useStore.getState().setAutopilot("s1", false));
    expect(useStore.getState().usageResume.s1).toBeUndefined();
    expect(useStore.getState().usageResume.s2?.armed).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });
    expect(submits().map(([, args]) => (args as { request: { handle: { id: string } } }).request.handle.id)).toEqual(["s2"]);
  });

  it("never continues just because the app opened", async () => {
    // Autopilot was left on; the limit was hit before the restart and comes
    // back with the history. Another account reads as spent as it opens.
    invoke.mockImplementation(async (command: string, args: { key?: string }) => (command === "pref_get" && args.key === AUTOPILOT_KEY ? ["a1", "a2"] : null));
    const replayed = emptyProjection();
    Object.assign(replayed, { foreground: "failed", quotaFailure: true, foregroundStarts: 3, quota: spent(NOW - 30 * MINUTE) });
    const fresh = emptyProjection();
    Object.assign(fresh, { quotaFailure: true, quota: spent(NOW) });
    useStore.setState({ sessions: { s1: session("s1", "a1", replayed), s2: session("s2", "a2", fresh) } } as never);
    await act(async () => { await useStore.getState().loadAutopilot(); });
    expect(useStore.getState().autopilot).toEqual({ a1: true, a2: true });
    start();
    expect(useStore.getState().usageResume).toEqual({});
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW + 10 * MINUTE); });
    expect(submits()).toHaveLength(0);
    // The helpers still wait limits out after the restart.
    expect(helperCalls().map((call) => [call.handle.id, call.on])).toEqual([["s1", true], ["s2", true]]);
  });

  it("arms only for a limit a turn of this run ran into, with a reset to come", () => {
    const projection = { quotaFailure: true, quota: spent(NOW) };
    expect(autopilotArms(projection, NOW - 2_000, undefined, undefined, NOW)).toBe(NOW);
    expect(autopilotArms(projection, undefined, undefined, undefined, NOW)).toBeNull();
    expect(autopilotArms(projection, NOW + 60_000, undefined, undefined, NOW)).toBeNull();
    expect(autopilotArms(projection, NOW - 2_000, undefined, NOW, NOW)).toBeNull();
    expect(autopilotArms(projection, NOW - 2_000, { armed: true, starts: 0 }, undefined, NOW)).toBeNull();
    expect(autopilotArms({ quotaFailure: true, quota: spent(NOW, NOW - 1) }, NOW - 2_000, undefined, undefined, NOW)).toBeNull();
    expect(autopilotArms({ quotaFailure: false, quota: spent(NOW) }, NOW - 2_000, undefined, undefined, NOW)).toBeNull();
  });
});

describe("a usage limit in Ask me mode", () => {
  const ask = () => useStore.setState({ settings: { quotaFallbackMode: "ask" } } as never);
  const armed = () => useStore.getState().usageResume.s1?.armed;
  const passReset = () => act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW); });

  it("waits for the reset by default and then continues, once", async () => {
    ask();
    start();
    act(() => hitLimit("s1"));
    expect(armed()).toBe(true);
    render(<QuotaRecovery sessionId="s1" />);
    expect((screen.getByRole("checkbox", { name: "Wait for the reset" }) as HTMLInputElement).checked).toBe(true);
    await passReset();
    expect(submits()).toHaveLength(1);
  });

  it("gives way to an answer: unticked, a message sent, or continued elsewhere", async () => {
    ask();
    start();
    act(() => hitLimit("s1"));
    act(() => useStore.getState().setUsageResume("s1", false));
    expect(armed()).toBeUndefined();
    act(() => hitLimit("s1", NOW + 1));
    expect(armed()).toBe(true);
    const sent = useStore.getState().sessions.s1!;
    act(() => useStore.setState({ sessions: { s1: { ...sent, projection: { ...sent.projection, foreground: "running", quotaFailure: false, foregroundStarts: sent.projection.foregroundStarts + 1 } } } }));
    expect(armed()).toBeUndefined();
    act(() => useStore.setState({ sessions: { s1: { ...sent, continuedQuotaRefusalId: "9", projection: { ...sent.projection, quotaRefusalId: "9", foregroundStarts: 7 } } } }));
    expect(armed()).toBeUndefined();
    await passReset();
    expect(submits()).toHaveLength(0);
  });

  it("leaves other modes, finished turns, Big Thing runs and earlier app runs alone", () => {
    start();
    act(() => hitLimit("s1"));
    expect(armed()).toBeUndefined();
    const hit = useStore.getState().sessions.s1!;
    const put = (changes: object, projection: object = {}) => act(() => useStore.setState({ sessions: { s1: { ...hit, ...changes, projection: { ...hit.projection, ...projection } } } } as never));
    put({}, { foreground: "succeeded" });
    act(ask);
    expect(armed()).toBeUndefined();
    put({ liveTurnAt: undefined });
    expect(armed()).toBeUndefined();
    act(() => useStore.setState({ odyssey: { s1: { goal: { state: "running" } } } } as never));
    put({});
    expect(armed()).toBeUndefined();
    act(() => useStore.setState({ odyssey: {} }));
    expect(armed()).toBe(true);
  });
});

describe("what left the conversation", () => {
  const here = dirname(fileURLToPath(import.meta.url));
  const panel = readFileSync(resolve(here, "components/SessionPanel.tsx"), "utf8");
  const cards = readFileSync(resolve(here, "components/ChangeCards.tsx"), "utf8");

  it("has no submission or steer line under the prompt", () => {
    expect(panel).not.toContain("SubmissionStatus");
    expect(panel).not.toContain("composer-meta");
    expect(panel).not.toContain("last submission");
  });

  it("has no Code changes card, and the diff is still a view of its own", () => {
    expect(panel).not.toContain("CodeChangesCard");
    expect(cards).not.toContain("CodeChangesCard");
    expect(cards).not.toContain("Code changes");
    expect(panel).toContain('tab === "changes" && <ChangesPane');
  });

  it("puts the rocket between the context ring and the model picker", () => {
    const ring = panel.indexOf("<ContextRing");
    const rocket = panel.indexOf("<AutopilotButton");
    expect(ring).toBeGreaterThan(0);
    expect(rocket).toBeGreaterThan(ring);
    expect(panel.indexOf("<ConfigPickers")).toBeGreaterThan(rocket);
  });
});

describe("a limit reported while its turn is still finishing", () => {
  it("stays ticked, and continues after the reset once the turn has stopped", async () => {
    useStore.setState({ autopilot: { a1: true } } as never);
    start();
    // The turn this run saw start reports the limit before it settles.
    const current = useStore.getState().sessions.s1!;
    const running = { ...current.projection, foreground: "running" as const, quotaFailure: true, foregroundStarts: 1, quota: spent(NOW) };
    act(() => useStore.setState({ sessions: { s1: { ...current, projection: running, liveTurnAt: NOW - 60_000 } } }));
    expect(useStore.getState().usageResume.s1).toMatchObject({ armed: true, by: "autopilot" });
    // Then it settles as failed.
    const settled = { ...useStore.getState().sessions.s1!.projection, foreground: "failed" as const };
    act(() => useStore.setState({ sessions: { s1: { ...useStore.getState().sessions.s1!, projection: settled } } }));
    expect(useStore.getState().usageResume.s1?.armed).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(RESET + RESET_MARGIN_MS - NOW + 1_000); });
    expect(submits()).toHaveLength(1);
  });
});
