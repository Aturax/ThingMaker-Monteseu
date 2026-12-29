import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { InterruptedJob, JobView } from "@thingmaker/contracts";

const calls = vi.hoisted(() => ({ list: vi.fn(), relaunch: vi.fn(), discard: vi.fn(), submit: vi.fn(), enqueue: vi.fn(), dismissed: vi.fn() }));
vi.mock("./ipc", () => ({
  api: {
    interruptedJobs: calls.list,
    interruptedJobsRelaunch: calls.relaunch,
    interruptedJobsDiscard: calls.discard,
    sessionSubmit: calls.submit,
    sessionEnqueue: calls.enqueue,
    appQuitDismissed: calls.dismissed,
  },
}));

import { CloseRequestDialog } from "./components/Attention";
import { InterruptedJobsBanner, SessionInterruptedJobs } from "./components/InterruptedJobs";
import { useStore, type LiveSession } from "./store";

const handle = { id: "lead", attachmentGeneration: "1" };
const cut = (id: string, agentSessionId = "talk"): InterruptedJob => ({
  id, jobId: `job-${id}`, worker: "Coder", provider: "codex", task: `Task ${id}\nwith detail`, startedAtUnixMs: 1,
  workspaceId: "project", agentSessionId, title: agentSessionId === "talk" ? "Dialogues" : null,
});
const started = (id: string): JobView => ({
  id, orchestrator: "lead", worker: "Coder", provider: "codex", task: "Task", status: "starting", attempts: 0, toolCalls: 0, startedAtUnixMs: 2,
});
const live = (foreground: string) => ({
  handle, workspaceId: "project", inFlightRequestId: null, snapshot: { agentSessionId: "talk" }, projection: { foreground },
}) as unknown as LiveSession;

beforeEach(() => {
  vi.resetAllMocks();
  calls.list.mockResolvedValue([]);
  calls.submit.mockResolvedValue({ requestId: "r", outcome: { outcome: "accepted" } });
  useStore.setState({ jobs: {}, sessions: { lead: live("idle") }, interruptedJobs: [cut("1"), cut("2")], view: { kind: "home" }, workspaces: [], closeRequest: null });
});
afterEach(cleanup);

describe("interrupted team jobs", () => {
  it("relaunches one and tells the coordinator its new name", async () => {
    calls.relaunch.mockResolvedValue([{ id: "1", earlierJobId: "job-1", job: started("job-7") }]);
    calls.list.mockResolvedValue([cut("2")]);
    render(<SessionInterruptedJobs sessionId="lead" />);
    await act(async () => { fireEvent.click(screen.getAllByText("Relaunch")[0]!); });
    expect(calls.relaunch).toHaveBeenCalledWith(handle, ["1"]);
    expect(calls.submit.mock.calls[0]![2]).toContain("job-1 is now job-7 (Coder)");
    expect(screen.queryByText(/Task 1/)).toBeNull();
    expect(useStore.getState().jobs.lead?.[0]?.id).toBe("job-7");
  });

  it("queues the message when the coordinator is at work", async () => {
    useStore.setState({ sessions: { lead: live("running") } });
    calls.relaunch.mockResolvedValue([{ id: "1", earlierJobId: "job-1", job: started("job-7") }]);
    render(<SessionInterruptedJobs sessionId="lead" />);
    await act(async () => { fireEvent.click(screen.getByText("Relaunch all")); });
    expect(calls.relaunch).toHaveBeenCalledWith(handle, ["1", "2"]);
    expect(calls.enqueue).toHaveBeenCalledTimes(1);
    expect(calls.submit).not.toHaveBeenCalled();
  });

  it("says why a job could not start, and bothers nobody", async () => {
    calls.relaunch.mockResolvedValue([{ id: "1", earlierJobId: "job-1", error: "No worker is available." }]);
    calls.list.mockResolvedValue([cut("1")]);
    render(<SessionInterruptedJobs sessionId="lead" />);
    await act(async () => { fireEvent.click(screen.getAllByText("Relaunch")[0]!); });
    expect(screen.getByRole("alert").textContent).toContain("No worker is available.");
    expect(calls.submit).not.toHaveBeenCalled();
  });

  it("discards without starting anything", async () => {
    render(<SessionInterruptedJobs sessionId="lead" />);
    await act(async () => { fireEvent.click(screen.getByText("Discard all")); });
    expect(calls.discard).toHaveBeenCalledWith(["1", "2"]);
    expect(calls.relaunch).not.toHaveBeenCalled();
  });

  it("points at conversations not in view, and opens a closed one", () => {
    const openSession = vi.fn(async () => {});
    useStore.setState({ interruptedJobs: [cut("1"), cut("3", "other")], view: { kind: "session", sessionId: "lead" }, openSession });
    render(<InterruptedJobsBanner />);
    expect(screen.queryByText(/Dialogues/)).toBeNull();
    fireEvent.click(screen.getByText(/Untitled session/));
    expect(openSession).toHaveBeenCalledWith("project", { mode: "resume", session_id: "other" });
  });

  it("warns before closing over unfinished tasks only", () => {
    useStore.setState({ closeRequest: { activity: [{ id: "lead", active: false, detachedCalls: 0, openJobs: 2 }] } });
    const { rerender } = render(<CloseRequestDialog />);
    expect(screen.getByRole("alert").textContent).toContain("2 team tasks have not finished.");
    act(() => useStore.setState({ closeRequest: { activity: [{ id: "lead", active: false, detachedCalls: 0 }] } }));
    rerender(<CloseRequestDialog />);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("tells the host when the close question is dismissed, so it asks again", () => {
    calls.dismissed.mockResolvedValue(undefined);
    useStore.setState({ closeRequest: { activity: [] } });
    render(<CloseRequestDialog />);
    fireEvent.click(screen.getByText("Cancel"));
    expect(calls.dismissed).toHaveBeenCalledTimes(1);
    expect(useStore.getState().closeRequest).toBeNull();
  });
});
