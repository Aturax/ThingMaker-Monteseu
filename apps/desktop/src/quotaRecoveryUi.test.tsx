import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { NotificationSettings } from "@thingmaker/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(), Channel: class { onmessage: unknown = null; } }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
const platform = vi.hoisted(() => ({ remote: false }));
vi.mock("./remote/mode", () => ({ get IS_REMOTE() { return platform.remote; } }));

import { useStore } from "./store";
import { applyEvent, emptyProjection } from "./projection";
import { QuotaHopBadge } from "./components/SessionPanel";
import { QuotaRecovery } from "./components/QuotaRecovery";
import { api } from "./ipc";
import { resumeStep } from "./usageReset";

const prepare = vi.fn(async () => "next");
const loadAccounts = vi.fn(async () => undefined);

beforeEach(() => {
  vi.restoreAllMocks();
  platform.remote = false;
  prepare.mockReset().mockResolvedValue("next");
  loadAccounts.mockClear();
  const projection = emptyProjection();
  projection.foreground = "failed";
  projection.quotaFailure = true;
  useStore.setState({
    sessions: { s1: { handle: { id: "s1", attachmentGeneration: "1" }, snapshot: { provider: "codex" }, projection, inFlightRequestId: null } },
    providers: ["claude", "codex", "gemini"].map((provider) => ({ provider, resolved: { program: provider }, auth: { loggedIn: provider !== "claude" } })),
    accounts: {}, usage: {}, drafts: { s1: "My unsent draft" }, error: null,
    settings: null, usageResume: {}, jobs: {}, odyssey: {},
    loadAccounts, prepareQuotaContinuation: prepare,
  } as never);
});
afterEach(cleanup);

function chooseGemini() {
  fireEvent.click(screen.getByRole("button", { name: "Continue with another account or provider" }));
  fireEvent.change(screen.getByRole("combobox", { name: "Continue with" }), { target: { value: "gemini" } });
}

describe("quota continuation choices", () => {
  it.each(["off", "auto"] as const)("keeps the existing collapsed selector in %s", (quotaFallbackMode) => {
    useStore.setState({ settings: { quotaFallbackMode } as NotificationSettings });
    const load = vi.spyOn(api, "sessionQuotaTargets");
    render(<QuotaRecovery sessionId="s1" />);
    expect(screen.getByRole("button", { name: "Continue with another account or provider" })).toBeTruthy();
    expect(load).not.toHaveBeenCalled();
  });

  it("prepares only after an explicit choice and leaves the draft editable", async () => {
    render(<QuotaRecovery sessionId="s1" />);
    expect(prepare).not.toHaveBeenCalled();
    chooseGemini();
    expect(prepare).not.toHaveBeenCalled();
    expect(loadAccounts).toHaveBeenCalledTimes(3);
    expect(screen.getByText(/nothing is sent until you send it/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Prepare continuation" }));
    await waitFor(() => expect(prepare).toHaveBeenCalledWith("s1", { provider: "gemini" }));
    expect(useStore.getState().drafts.s1).toBe("My unsent draft");
  });

  it("does not treat another session's provider-wide usage as this session's exhaustion", () => {
    const session = useStore.getState().sessions.s1!;
    useStore.setState({ sessions: { s1: { ...session, projection: { ...session.projection, quotaFailure: false } } }, usage: { codex: { limitReached: true } } } as never);
    render(<QuotaRecovery sessionId="s1" />);
    expect(screen.queryByRole("region", { name: "Continue after a usage limit" })).toBeNull();
    expect(prepare).not.toHaveBeenCalled();
  });

  it("offers another signed-in account and keeps unavailable providers disabled", async () => {
    useStore.setState({ accounts: { codex: [
      { id: "default", provider: "codex", isDefault: true, active: true, label: "Main", auth: { loggedIn: true } },
      { id: "work", provider: "codex", isDefault: false, active: false, label: "Work", auth: { loggedIn: true } },
    ] } } as never);
    render(<QuotaRecovery sessionId="s1" />);
    fireEvent.click(screen.getByRole("button", { name: "Continue with another account or provider" }));
    expect((screen.getByRole("option", { name: /Claude Code/ }) as HTMLOptionElement).disabled).toBe(true);
    expect(screen.queryByRole("option", { name: /Main account/ })).toBeNull();
    fireEvent.change(screen.getByRole("combobox"), { target: { value: JSON.stringify(["codex", "work"]) } });
    fireEvent.click(screen.getByRole("button", { name: "Prepare continuation" }));
    await waitFor(() => expect(prepare).toHaveBeenCalledWith("s1", { provider: "codex", accountId: "work" }));
  });

  it("prevents duplicate preparations while the first is pending", async () => {
    let finish!: (key: string) => void;
    prepare.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    render(<QuotaRecovery sessionId="s1" />);
    chooseGemini();
    const button = screen.getByRole("button", { name: "Prepare continuation" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(prepare).toHaveBeenCalledTimes(1);
    finish("next");
    await waitFor(() => expect(screen.getByRole("button", { name: "Prepare continuation" })).toHaveProperty("disabled", false));
  });

  it("keeps recovery errors beside the choices and retains the original draft", async () => {
    prepare.mockImplementationOnce(async () => { throw new Error("failed"); });
    render(<QuotaRecovery sessionId="s1" />);
    chooseGemini();
    fireEvent.click(screen.getByRole("button", { name: "Prepare continuation" }));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "The continuation could not be prepared. Your original conversation is still available.");
    expect(useStore.getState().drafts.s1).toBe("My unsent draft");
  });
});

function enableAsk() {
  const session = useStore.getState().sessions.s1!;
  session.projection.quotaRefusalId = "15";
  session.projection.quotaResetAt = Date.now() + 300_000;
  useStore.setState({ settings: { quotaFallbackMode: "ask" } as NotificationSettings });
  return session;
}

it.each([false, true])("shows the expanded account and model picker with retry proof %s", async (safe) => {
  const session = enableAsk();
  if (safe) {
    session.projection.quotaRetrySafeRequestId = "refused";
    session.lastSubmittedPrompt = { requestId: "refused", text: "Original", mentions: [], attachments: [], accepted: true, queued: false };
  }
  const load = vi.spyOn(api, "sessionQuotaTargets").mockResolvedValue([{
    provider: "gemini", accountId: "work", label: "Work", usedPercent: 35, resetsAtUnixMs: 1800000000000,
    disabledReason: null, suggestedModel: "pro", models: [
      { id: "flash", name: "Flash", usedPercent: null, resetsAtUnixMs: null, disabledReason: null, needsCredits: false, efforts: [], inputImage: false, isDefault: true },
      { id: "pro", name: "Pro", usedPercent: 35, resetsAtUnixMs: 1800000000000, disabledReason: null, needsCredits: false, efforts: ["low", "high"], inputImage: false, isDefault: false },
    ],
  }]);
  render(<QuotaRecovery sessionId="s1" />);
  const account = await screen.findByRole("combobox", { name: "Account" });
  expect(load).toHaveBeenCalledWith(session.handle);
  expect(screen.getByRole("option", { name: /Work.*35% used.*Resets/ })).toBeTruthy();
  fireEvent.change(account, { target: { value: "0" } });
  expect((screen.getByRole("combobox", { name: "Model" }) as HTMLSelectElement).value).toBe("pro");
  fireEvent.change(screen.getByRole("combobox", { name: "Effort" }), { target: { value: "high" } });
  expect(prepare).not.toHaveBeenCalled();
  expect(screen.getByText(safe ? /before it did any work/ : /draft in a new session/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: safe ? "Switch and resend" : "Prepare continuation" }));
  await waitFor(() => expect(prepare).toHaveBeenCalledWith("s1", {
    provider: "gemini", accountId: "work", model: "pro", effort: "high", refusalId: "15",
    ...(safe ? { retryRequestId: "refused" } : {}),
  }));
});

it("arms the existing reset waiter from a typed reset and shows a read-only card on the phone", () => {
  const session = enableAsk();
  const load = vi.spyOn(api, "sessionQuotaTargets").mockResolvedValue([]);
  const { unmount } = render(<QuotaRecovery sessionId="s1" />);
  fireEvent.click(screen.getByRole("checkbox", { name: "Wait for the reset" }));
  const state = useStore.getState();
  const resetAt = session.projection.quotaResetAt!;
  expect(resumeStep(state.usageResume.s1!, state.resumeView("s1"), resetAt + 60_000)).toEqual({ kind: "fire", resetAt });
  expect(prepare).not.toHaveBeenCalled();
  unmount();
  platform.remote = true;
  load.mockClear();
  render(<QuotaRecovery sessionId="s1" />);
  expect(screen.getByText("Choose what to do on the computer.")).toBeTruthy();
  expect(screen.queryByRole("checkbox")).toBeNull();
  expect(screen.queryByRole("button")).toBeNull();
  expect(load).not.toHaveBeenCalled();
});

it("projects a typed quota failure and renders the recorded account hop", () => {
  const projection = emptyProjection();
  const session = { id: "s1", attachmentGeneration: "1" };
  applyEvent(projection, { apiVersion: 1, session, sequence: "1", payload: {
    type: "turn", effect: "settled", phase: "failed", kind: "foreground", error: "Request refused",
    rateLimit: { resetAtUnixMs: 30000 },
  } });
  expect(projection.quotaFailure).toBe(true);
  expect(projection.quotaResetAt).toBe(30000);
  applyEvent(projection, { apiVersion: 1, session, sequence: "2", payload: {
    type: "quota_hop", requestId: "r1", fromProvider: "claude", fromAccount: "work", fromAgentSessionId: "old",
    toProvider: "claude", toAccount: "personal", toAgentSessionId: "new", reason: "5h limit", degraded: false,
  } });
  const hop = projection.quotaHops.get("prompt-r1");
  expect(hop).toBeDefined();
  render(<QuotaHopBadge hop={hop!} />);
  expect(screen.getByText("Claude Code · work → Claude Code · personal (usage limit)").title).toBe("5h limit");
});

it("preselects the resolved handoff account and still waits for confirmation", async () => {
  const session = useStore.getState().sessions.s1!;
  session.projection.quotaHandoff = { provider: "codex", accountId: "work" };
  useStore.setState({ accounts: { codex: [
    { id: "work", provider: "codex", isDefault: false, active: false, label: "Work", auth: { loggedIn: true } },
  ] } } as never);
  render(<QuotaRecovery sessionId="s1" />);
  fireEvent.click(screen.getByRole("button", { name: "Continue with another account or provider" }));
  expect(prepare).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Prepare continuation" }));
  await waitFor(() => expect(prepare).toHaveBeenCalledWith("s1", { provider: "codex", accountId: "work" }));
});
