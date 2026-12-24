/**
 * One session filled the sidebar with copies of itself: its live row and a
 * stored row shared a React key, and every refresh left a stray copy behind.
 */
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => {
    throw new Error("invoke is not available in tests");
  }),
  Channel: class {
    onmessage: ((event: unknown) => void) | null = null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined }) }));

import type { SessionRecord, WorkspaceRecord } from "@thingmaker/contracts";
import { Sidebar } from "./components/Sidebar";
import { emptyProjection } from "./projection";
import { useStore } from "./store";

afterEach(cleanup);

const workspace = { id: "w1", canonicalRoot: "/p/S", displayPath: "/p/S", trustState: "trusted_local", createdAt: 0 } as WorkspaceRecord;

function record(agentSessionId: string, createdAt: number, pinned: boolean): SessionRecord {
  return { id: `row-${agentSessionId}`, workspaceId: "w1", agentSessionId, origin: "desktop", archiveState: "active", pinned, provider: "claude", createdAt, autoTitle: agentSessionId };
}

function live(agentSessionId: string | null) {
  return {
    handle: { id: "X", attachmentGeneration: 1 }, workspaceId: "w1", snapshot: { agentSessionId, provider: "claude" },
    projection: { ...emptyProjection(), foreground: "running" }, attention: "none", openedAt: 3, usage: {}, inFlightRequestId: null,
  };
}

/** The row count after each of several refreshes that also reorder the rows. */
function rowCounts(agentSessionId: string | null, pinned = false): number[] {
  const refresh = (turn: number) => useStore.setState({
    sessions: { X: live(agentSessionId) } as never,
    records: { w1: turn % 2 ? [record("K", 5, pinned), record("X", 1, pinned)] : [record("X", 1, pinned), record("K", 2, pinned)] },
  });
  useStore.setState({ workspaces: [workspace], inspections: { w1: { record: workspace, trustStale: false } as never }, sessionOrder: ["X"], expandedArchives: {} });
  refresh(0);
  const { container } = render(<Sidebar />);
  return Array.from({ length: 8 }, (_, turn) => {
    act(() => refresh(turn + 1));
    return container.querySelectorAll(".session-row").length;
  });
}

it.each([false, true])("keeps one row each for a moved session and its old conversation (pinned: %s)", (pinned) => {
  expect(new Set(rowCounts("OTHER", pinned))).toEqual(new Set([3]));
});

it("lists a session once while its agent has not reported an id", () => {
  expect(new Set(rowCounts(null))).toEqual(new Set([2]));
});

it("lists an ordinary open session once", () => {
  expect(new Set(rowCounts("X"))).toEqual(new Set([2]));
});
