import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args), Channel: class { onmessage: unknown = null; } }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { useStore } from "./store";
import { emptyProjection } from "./projection";
import { useLanguageForTests } from "./i18n";
import { describeError, resetInMessage } from "./errorText";
import { isQuotaExhaustion } from "./quotaRecovery";
import { ErrorText } from "./components/ErrorText";
import { ErrorBanner } from "./components/ErrorBanner";
import { SubmissionStatus } from "./components/SubmissionStatus";
import { QueueStrip } from "./components/QueueStrip";

// As the 17 December 2026 report showed it under the prompt (v2.7.0).
const CLAUDE = "The agent rejected the request: Internal error: You've hit your 5-hour limit · resets 3:10pm (Europe/Madrid): "
  + "{\"poolId\":\"plan\",\"meterId\":\"five_hour\",\"resetsAt\":\"2026-12-17T14:10:00.000Z\",\"errorKind\":\"rate_limit\",\"rateLimit\":{\"status\":\"rejected\",\"resetsAt\":1797516600,"
  + "\"rateLimitType\":\"five_hour\",\"overageStatus\":\"rejected\",\"overageDisabledReason\":\"org_level_disabled\",\"isUsingOverage\":false,\"unifiedWindows\":{\"five_hour\":{\"utilization\":1.02,"
  + "\"resetsAt\":1797516600,\"status\":\"rejected\",\"surpassedThreshold\":1},\"seven_day\":{\"utilization\":0.46,\"resetsAt\":1797732000,\"status\":\"allowed\"}},\"usageScopes\":[]}}";
const CODEX = "The agent rejected the request: Internal error: You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro) or try again at 5:10 PM.: {\"errorKind\":\"rate_limit\"}";
const RESET = Date.parse("2026-12-17T14:10:00.000Z");
const NOW = RESET - 30 * 60_000;
const clock = () => new Date(RESET).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

function limitError(message = CLAUDE) {
  return { code: "PROTOCOL", message, retry: "user_action" };
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
  useLanguageForTests("en");
  invoke.mockReset();
  const projection = emptyProjection();
  projection.attachment = "attached";
  projection.process = "ready";
  useStore.setState({
    sessions: { s1: { handle: { id: "s1", attachmentGeneration: "1" }, workspaceId: "w", snapshot: { provider: "claude" }, projection, inFlightRequestId: null, steerInFlight: false } },
    drafts: { s1: "next step" }, attachments: {}, mentions: {}, pendingProvider: {}, sideBrief: {}, error: null, usageResume: {},
  } as never);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("an error as a line", () => {
  it("reads a usage limit as the limit and its reset, keeping the whole text", () => {
    expect(isQuotaExhaustion(CLAUDE)).toBe(true);
    expect(isQuotaExhaustion("You've hit your rate limit, slow down")).toBe(false);
    expect(resetInMessage(CLAUDE)).toBe(RESET);
    expect(resetInMessage("{\"rateLimit\":{\"resetsAt\":1797516600}}")).toBe(1_797_516_600_000);
    expect(describeError(CLAUDE, NOW)).toEqual({ short: `Usage limit reached · resets ${clock()}`, full: CLAUDE });
    expect(describeError(CODEX, NOW).short).toBe("Usage limit reached: You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro) or try again at 5:10 PM");
    useLanguageForTests("es");
    expect(describeError(CLAUDE, NOW).short).toMatch(/^Límite de uso alcanzado · se reinicia \d/);
  });

  it("drops another error's payload from the line and leaves plain ones alone", () => {
    expect(describeError("The agent rejected the request: Internal error: boom: {\"errorKind\":\"other\"}")).toEqual({
      short: "The agent rejected the request: Internal error: boom …",
      full: "The agent rejected the request: Internal error: boom: {\"errorKind\":\"other\"}",
    });
    expect(describeError("the agent exited")).toEqual({ short: "the agent exited", full: null });
  });

  it("shows the short line, with the whole text behind Details", () => {
    const { container } = render(<ErrorText message={CLAUDE} />);
    const summary = container.querySelector("summary")!;
    expect(summary.textContent).toBe(`Usage limit reached · resets ${clock()}Details`);
    expect(summary.textContent).not.toContain("{");
    expect((container.querySelector("details") as HTMLDetailsElement).open).toBe(false);
    expect(container.querySelector(".error-text-full")!.textContent).toBe(CLAUDE);
    cleanup();
    // A long error with no payload is clamped the same way.
    const long = "word ".repeat(80).trim();
    const plain = render(<ErrorText message={long} />);
    expect(plain.container.querySelector(".error-text-line")!.textContent).toBe(long);
    expect(plain.container.querySelector(".error-text-full")!.textContent).toBe(long);
    cleanup();
    expect(render(<ErrorText message="the agent exited" />).container.querySelector("details")).toBeNull();
  });
});

describe("where a refused prompt shows", () => {
  it("under the prompt, as the last submission", () => {
    const projection = emptyProjection();
    projection.submissions.set("0d1c2b3a-0000", { state: "rejected", message: CLAUDE });
    const { container, rerender } = render(<SubmissionStatus projection={projection} />);
    expect(container.querySelector("summary")!.textContent).toBe(`last submission 0d1c2b3a: rejected · Usage limit reached · resets ${clock()}Details`);
    // One accepted after it: the problem has passed.
    const later = { ...projection, submissions: new Map([...projection.submissions, ["e5f6", { state: "accepted" as const }]]) };
    rerender(<SubmissionStatus projection={later} />);
    expect(container.textContent).toBe("");
  });

  it("in the banner, when a send is refused", async () => {
    invoke.mockImplementation(async (command: string) => (command === "session_submit" ? { requestId: "r", outcome: { outcome: "rejected", error: limitError() } } : null));
    render(<ErrorBanner />);
    await act(async () => { await useStore.getState().send("s1"); });
    const alert = screen.getByRole("alert");
    expect(alert.querySelector("summary")!.textContent).toBe(`Usage limit reached · resets ${clock()}Details`);
    expect(alert.querySelector(".error-text-line")!.textContent).not.toContain("poolId");
    expect(useStore.getState().drafts.s1).toBe("next step");
    fireEvent.click(screen.getByRole("button", { name: "dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("in the banner, when a steer is refused", async () => {
    invoke.mockImplementation(async (command: string) => (command === "session_steer" ? { outcome: "rejected", error: limitError(CODEX) } : null));
    render(<ErrorBanner />);
    await act(async () => { await useStore.getState().steer("s1"); });
    expect(screen.getByRole("alert").querySelector(".error-text-line")!.textContent).toBe("Usage limit reached: You've hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro) or try again at 5:10 PM");
  });

  it("on a queue the refusal paused", () => {
    const queue = { items: [{ id: "q1", text: "then this", extras: 0 }], paused: `could not send: ${CLAUDE}`, sending: null };
    const { container } = render(<QueueStrip active={false} canSteer={false} queue={queue as never} sessionId="s1" />);
    expect(container.querySelector(".queue-paused summary")!.textContent).toBe(`Queue paused: Usage limit reached · resets ${clock()}.Details`);
    expect(screen.getByRole("button", { name: "Resume" })).toBeTruthy();
  });
});
