import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EMPTY_COMBO } from "@thingmaker/contracts";
import type { JobView, NotificationSettings, PendingQuotaChoice, QuotaTargetView } from "@thingmaker/contracts";

const calls = vi.hoisted(() => ({ targets: vi.fn(), resolve: vi.fn(), notify: vi.fn(), jobs: vi.fn(), remote: false }));
vi.mock("./ipc", () => ({
  api: {
    delegationJobQuotaTargets: calls.targets,
    delegationJobQuotaResolve: calls.resolve,
    delegationJobs: calls.jobs,
    delegationComboGet: vi.fn(async () => null),
  },
}));
vi.mock("./remote/mode", () => ({ get IS_REMOTE() { return calls.remote; } }));
vi.mock("./notifications", async (original) => ({ ...await original<object>(), notify: calls.notify }));

import { JobsSection } from "./components/JobsSection";
import { SessionQuotaChoices } from "./components/SessionQuotaChoices";
import { lanesFor } from "./components/WorkLanes";
import { useStore, type LiveSession } from "./store";
import { jobAttention } from "./team";

const handle = { id: "lead", attachmentGeneration: "1" };
const pending: PendingQuotaChoice = { id: "choice1", provider: "claude", accountId: "main", pool: "default", resetsAtUnixMs: 1800000000000, reason: "Usage limit" };
const job: JobView = {
  id: "job1", orchestrator: handle.id, worker: "Reviewer", provider: "claude", task: "Review the patch",
  status: "waiting", attempts: 0, toolCalls: 0, startedAtUnixMs: 1, retryAtUnixMs: 1800000000000, pendingQuotaChoice: pending,
};
const request = { handle, jobId: job.id, choiceId: pending.id };
const targets: QuotaTargetView[] = [
  {
    provider: "codex", accountId: "other", label: "Work", usedPercent: 20, resetsAtUnixMs: pending.resetsAtUnixMs, suggestedModel: "gpt",
    disabledReason: null, models: [
      { id: "mini", name: "Mini", efforts: [], needsCredits: false, inputImage: false, isDefault: true, usedPercent: null, resetsAtUnixMs: null, disabledReason: null },
      { id: "gpt", name: "GPT", efforts: ["low", "high"], needsCredits: false, inputImage: false, isDefault: false, usedPercent: 20, resetsAtUnixMs: pending.resetsAtUnixMs, disabledReason: null },
    ],
  },
  { provider: "gemini", accountId: "signed-out", label: "Personal", usedPercent: null, resetsAtUnixMs: null, suggestedModel: null, disabledReason: "Signed out", models: [] },
];
const settings = {
  enabled: true, notifyNeedsInput: true, notifyCompleted: true, notifyFailed: true,
  quietHoursStart: "00:00", quietHoursEnd: "00:00", mutedWorkspaceIds: [],
} as unknown as NotificationSettings;

beforeEach(() => {
  vi.resetAllMocks();
  calls.remote = false;
  calls.targets.mockResolvedValue(targets);
  calls.resolve.mockResolvedValue(job);
  useStore.setState({
    settings, jobs: { lead: [job] }, teams: { lead: EMPTY_COMBO }, accounts: {},
    sessions: { lead: { handle, workspaceId: "project" } as LiveSession },
  });
});
afterEach(cleanup);

function openPicker() {
  const details = screen.getByText(/^Reviewer · Review the patch/).closest("details")!;
  details.open = true;
  fireEvent(details, new Event("toggle"));
}

function select(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}

describe("quota choice", () => {
  it("loads available accounts, preselects the suggested model and sends only the clicked switch", async () => {
    let finish!: (value: QuotaTargetView[]) => void;
    calls.targets.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<SessionQuotaChoices sessionId="lead" />);
    openPicker();
    expect(screen.getByText("Loading quota accounts…")).toBeTruthy();
    await act(async () => finish(targets));
    expect(calls.targets).toHaveBeenCalledWith(request);
    expect((screen.getByRole("option", { name: /Gemini.*Signed out/ }) as HTMLOptionElement).disabled).toBe(true);
    expect(screen.getByRole("option", { name: /Codex.*20% used.*Resets/ })).toBeTruthy();
    // A closed list hides its options: the reason is on the page as well.
    const reasons = screen.getByRole("list", { name: "Accounts that cannot take this" });
    expect(reasons.textContent).toBe("Gemini · Personal: Signed out");
    expect(screen.getByLabelText("Account").getAttribute("aria-describedby")).toBe(reasons.id);
    select("Account", "0");
    expect((screen.getByLabelText("Model") as HTMLSelectElement).value).toBe("gpt");
    expect((screen.getByLabelText("Apply switch to") as HTMLSelectElement).value).toBe("job");
    select("Effort", "high");
    select("Apply switch to", "account");
    expect(calls.resolve).not.toHaveBeenCalled();
    const button = screen.getByRole("button", { name: "Switch account" });
    await act(async () => { fireEvent.click(button); fireEvent.click(button); });
    expect(calls.resolve.mock.calls).toEqual([[{
      ...request, choice: { kind: "switch", provider: "codex", accountId: "other", model: "gpt", effort: "high", scope: "account" },
    }]]);
    expect((button as HTMLButtonElement).disabled).toBe(true);
  });

  it.each([["Wait for the reset", "wait_for_reset"], ["Cancel task", "cancel"]])("sends the exact payload for %s", async (label, kind) => {
    render(<SessionQuotaChoices sessionId="lead" />);
    await act(async () => openPicker());
    expect(calls.resolve).not.toHaveBeenCalled();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: label })));
    expect(calls.resolve.mock.calls).toEqual([[{ ...request, choice: { kind } }]]);
  });

  it("retries loading and preserves choices on a rejected switch", async () => {
    calls.targets.mockRejectedValueOnce({ message: "Probe failed" });
    calls.resolve.mockRejectedValueOnce({ message: "Account has changed" });
    render(<SessionQuotaChoices sessionId="lead" />);
    await act(async () => openPicker());
    expect(screen.getByRole("alert").textContent).toBe("Probe failed");
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Retry" })));
    expect(calls.targets).toHaveBeenCalledTimes(2);
    select("Account", "0");
    select("Model", "mini");
    expect(screen.queryByLabelText("Effort")).toBeNull();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Switch account" })));
    expect(calls.resolve.mock.calls).toEqual([[{
      ...request, choice: { kind: "switch", provider: "codex", accountId: "other", model: "mini", effort: null, scope: "job" },
    }]]);
    expect(screen.getByRole("alert").textContent).toBe("Account has changed");
    expect((screen.getByLabelText("Model") as HTMLSelectElement).value).toBe("mini");
  });

  it("reads the accounts again on return when Gemini's plan could not be read behind another window", async () => {
    const gemini = { ...targets[0]!, provider: "gemini" as const, accountId: "default", label: "Default" };
    calls.targets.mockResolvedValueOnce([{ ...gemini, disabledReason: "Sign in with a subscription to use this account.", models: [] }]).mockResolvedValue([gemini]);
    render(<SessionQuotaChoices sessionId="lead" />);
    openPicker();
    expect(await screen.findByRole("option", { name: /Gemini/ })).toHaveProperty("disabled", true);
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(screen.getByRole("option", { name: /Gemini/ })).toHaveProperty("disabled", false);
    await act(async () => { window.dispatchEvent(new Event("focus")); });
    expect(calls.targets).toHaveBeenCalledTimes(2);
  });

  it("groups jobs on the same account with their pickers closed and removes answered jobs", async () => {
    const second = { ...job, id: "job2", task: "Check tests", pendingQuotaChoice: { ...pending, id: "choice2" } };
    useStore.setState({ jobs: { lead: [job, second] } });
    render(<SessionQuotaChoices sessionId="lead" />);
    expect(screen.getByText(/2 tasks waiting/).closest("details")?.open).toBe(false);
    expect(screen.queryByRole("button", { name: "Switch account" })).toBeNull();
    expect(calls.targets).not.toHaveBeenCalled();
    const group = screen.getByText(/2 tasks waiting/).closest("details")!;
    group.open = true;
    await act(async () => openPicker());
    await act(async () => useStore.setState({ jobs: { lead: [second] } }));
    expect(screen.queryByText(/Review the patch/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Switch account" })).toBeNull();
    expect(screen.getByText(/Check tests/)).toBeTruthy();
  });

  it("shows a read-only note on the phone and suppresses retry in the job row and lanes", () => {
    calls.remote = true;
    const { unmount } = render(<SessionQuotaChoices sessionId="lead" />);
    expect(screen.getByText("Choose what to do on the computer.")).toBeTruthy();
    expect(screen.queryByRole("button")).toBeNull();
    expect(calls.targets).not.toHaveBeenCalled();
    unmount();
    render(<JobsSection sessionId="lead" />);
    expect(screen.getByText("Waiting for your choice")).toBeTruthy();
    expect(screen.queryByText(/retry now|Retries in/i)).toBeNull();
    expect(lanesFor({ orchestrator: null, jobs: [job], agents: [], milestones: [] })[0]?.note).toBe("Waiting for your choice");
  });

  it("notifies only once per choice across job events and snapshots, and clears attention after an answer", async () => {
    calls.jobs.mockResolvedValue([job]);
    await useStore.getState().loadTeam("lead");
    useStore.getState().noteJob({ ...job });
    expect(calls.notify.mock.calls).toEqual([["needs_input", "a workspace"]]);
    expect(jobAttention("none", useStore.getState().jobs.lead)).toBe("needs_input");
    const { pendingQuotaChoice: _choice, ...running } = job;
    useStore.getState().noteJob({ ...running, status: "running" });
    expect(jobAttention("none", useStore.getState().jobs.lead)).toBe("none");
    useStore.getState().noteJob({ ...job, pendingQuotaChoice: { ...pending, id: "new-choice" } });
    expect(calls.notify).toHaveBeenCalledTimes(2);
  });

  it.each([{ notifyNeedsInput: false }, { mutedWorkspaceIds: ["project"] }, { quietHoursStart: "00:00", quietHoursEnd: "23:59" }])
    ("honours notification settings %j", (overrides) => {
      vi.useFakeTimers();
      try {
        vi.setSystemTime(new Date(2026, 11, 23, 12));
        useStore.setState({ settings: { ...settings, ...overrides } });
        useStore.getState().noteJob({ ...job, pendingQuotaChoice: { ...pending, id: JSON.stringify(overrides) } });
        expect(calls.notify).not.toHaveBeenCalled();
      } finally {
        vi.useRealTimers();
      }
    });
});
