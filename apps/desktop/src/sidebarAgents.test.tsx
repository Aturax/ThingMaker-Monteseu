/**
 * A session the sidebar would otherwise never show
 * (docs/plans/odyssey-second-orchestrator.md §2.2).
 *
 * Every non-live row in this list comes from Kit — its `session/list`, or a
 * listing of its session store. A session another agent wrote is in neither.
 * That is how a live goal ended up on a Claude session with no row, no
 * "move to…" and no way back: the desktop had created a state it could not
 * show, which is worse than any single bug in it.
 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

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

import { invoke } from "@tauri-apps/api/core";
import { Sidebar } from "./components/Sidebar";
import { useStore } from "./store";
import type { SessionRecord, WorkspaceRecord } from "@thingmaker/contracts";

afterEach(() => {
  cleanup();
  localStorage.removeItem("thingmaker.sidebar.sessionOrders");
  localStorage.removeItem("thingmaker.sidebar.newestFirst");
});

const workspace: WorkspaceRecord = {
  id: "w1",
  environmentId: "e1",
  canonicalRoot: "/Users/p/P3",
  displayPath: "/Users/p/P3",
  workspaceHash: "w-hash",
  trustState: "trusted_local",
  createdAt: 0,
};

function record(overrides: Partial<SessionRecord> & { agentSessionId: string }): SessionRecord {
  return {
    id: `row-${overrides.agentSessionId}`,
    workspaceId: "w1",
    origin: "desktop",
    archiveState: "active",
    pinned: false,
    provider: "codex",
    createdAt: 0,
    ...overrides,
  };
}

function seed(records: SessionRecord[]) {
  useStore.setState({
    workspaces: [workspace],
    inspections: { w1: { record: workspace, trustStale: false } as never },
    sessions: {},
    sessionOrder: [],
    records: { w1: records },
    expandedArchives: {},
  });
}

describe("the session list comes from the desktop's own records", () => {
  it("lists every provider's sessions, each tagged with the provider it spends", () => {
    seed([
      record({ agentSessionId: "9e08bad3-0015-4de2-9591-53bf1e167ef4", provider: "claude" }),
      record({ agentSessionId: "019a0b0c-1111-7222-8333-944455556666", provider: "codex" }),
    ]);
    render(<Sidebar />);
    expect(screen.getAllByText("New Session…")).toHaveLength(2);
    expect(screen.getByTitle("Runs on Claude Code")).toBeTruthy();
    expect(screen.getByTitle("Runs on Codex")).toBeTruthy();
  });

  it("names a closed session by the title it kept, and a rename over that", () => {
    seed([
      record({ agentSessionId: "a863adcb-c16c-4a8d-9c87-d1bfbf6ee562", provider: "claude", autoTitle: "Game loading screen with chibi animation" }),
      record({ agentSessionId: "ff5cd57a-4ebf-4396-a4ba-c7af7a453b49", provider: "claude", autoTitle: "First chapter plot review", titleOverlay: "Chapter 1" }),
      // Looked for, and the provider had none: it reads as a new session, never an id.
      record({ agentSessionId: "2ce87303-2136-4193-8017-aa127291767f", provider: "claude", autoTitle: "" }),
    ]);
    render(<Sidebar />);
    expect(screen.getByText("Game loading screen with chibi animation")).toBeTruthy();
    expect(screen.getByText("Chapter 1")).toBeTruthy();
    expect(screen.queryByText("First chapter plot review")).toBeNull();
    expect(screen.getByText("New Session…")).toBeTruthy();
  });

  it("keeps a kept title when a session's title event arrives", () => {
    seed([record({ agentSessionId: "a863adcb-c16c-4a8d-9c87-d1bfbf6ee562", provider: "claude" })]);
    useStore.getState().noteSessionTitle({ agentSessionId: "a863adcb-c16c-4a8d-9c87-d1bfbf6ee562", title: "IAP system investigation" });
    render(<Sidebar />);
    expect(screen.getByText("IAP system investigation")).toBeTruthy();
  });

  it("uses the rename overlay over the derived title", () => {
    seed([record({ agentSessionId: "b220f825-b257-41f9-b650-def339b83253", titleOverlay: "Season 2 planning" })]);
    render(<Sidebar />);
    expect(screen.getByText("Season 2 planning")).toBeTruthy();
    expect(screen.queryByText("New Session…")).toBeNull();
  });

  it("hides archived sessions until the folder menu shows them, for each project on its own", () => {
    const first = record({ agentSessionId: "first", autoTitle: "First archive", archiveState: "archived" });
    const second = record({ agentSessionId: "second", workspaceId: "w2", autoTitle: "Second archive", archiveState: "archived" });
    seed([first]);
    useStore.setState({
      workspaces: [workspace, { ...workspace, id: "w2", displayPath: "/Users/p/P4", canonicalRoot: "/Users/p/P4" }],
      records: { w1: [first], w2: [second] },
    });
    render(<Sidebar />);
    const toggle = (project: string, name: RegExp) => {
      fireEvent.contextMenu(screen.getByText(project));
      fireEvent.click(screen.getByRole("menuitem", { name }));
    };
    expect(screen.queryByRole("button", { name: /Archived/ })).toBeNull();
    expect(screen.queryByText("First archive")).toBeNull();
    expect(screen.getAllByText("Its only session is archived.")).toHaveLength(2);
    toggle("P3", /^Show archived \(1\)$/);
    expect(screen.getByText("First archive")).toBeTruthy();
    expect(screen.queryByText("Second archive")).toBeNull();
    toggle("P4", /^Show archived \(1\)$/);
    expect(screen.getByText("First archive")).toBeTruthy();
    expect(screen.getByText("Second archive")).toBeTruthy();
    toggle("P3", /^Hide archived$/);
    expect(screen.queryByText("First archive")).toBeNull();
    expect(screen.getByText("Second archive")).toBeTruthy();
  });

  it("opens a terminal in the project folder from its menu", async () => {
    seed([record({ agentSessionId: "one", autoTitle: "One" })]);
    render(<Sidebar />);
    fireEvent.contextMenu(screen.getByText("P3"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Open in terminal" }));
    await act(async () => undefined);
    expect(vi.mocked(invoke)).toHaveBeenCalledWith("open_in_terminal", { path: workspace.canonicalRoot });
  });

  it("leaves a tombstoned row out", () => {
    seed([record({ agentSessionId: "0ff8c852-5379-4b8f-886c-eac51c9a6c7d", provider: "claude", archiveState: "unavailable" })]);
    render(<Sidebar />);
    expect(screen.queryByText(/0ff8c852/)).toBeNull();
  });
});

describe("manual session order", () => {
  function titles(container: HTMLElement) {
    return Array.from(container.querySelectorAll(".session-row .sidebar-title"), (title) => title.textContent);
  }

  it("keeps nested sessions with their parent and saves the order across remounts", () => {
    const first = record({ agentSessionId: "first", autoTitle: "First topic" });
    const fork = record({ agentSessionId: "fork", autoTitle: "Nested topic", origin: "fork", parentSessionId: first.id });
    const second = record({ agentSessionId: "second", autoTitle: "Second topic" });
    seed([first, fork, second]);
    const { container, unmount } = render(<Sidebar />);
    expect(titles(container)).toEqual(["First topic", "Nested topic", "Second topic"]);

    const firstButton = screen.getByText("First topic").closest("button")!;
    fireEvent.keyDown(firstButton, { key: "F10", shiftKey: true });
    expect(screen.getByRole<HTMLButtonElement>("menuitem", { name: "Move up" }).disabled).toBe(true);
    const moveDown = screen.getByRole("menuitem", { name: "Move down" });
    expect(document.activeElement).toBe(moveDown);
    fireEvent.click(moveDown);
    expect(document.activeElement).toBe(firstButton);
    expect(titles(container)).toEqual(["Second topic", "First topic", "Nested topic"]);

    fireEvent.contextMenu(screen.getByText("Nested topic"));
    expect(screen.queryByRole("menuitem", { name: "Move up" })).toBeNull();
    unmount();
    const added = record({ agentSessionId: "new", autoTitle: "New topic" });
    seed([added, first, fork, second]);
    const mounted = render(<Sidebar />);
    // A session the saved order has not seen yet goes to the top.
    expect(titles(mounted.container)).toEqual(["New topic", "Second topic", "First topic", "Nested topic"]);
  });

  it("remembers which end receives new sessions in a project", () => {
    const older = record({ agentSessionId: "older", autoTitle: "Older", createdAt: 1 });
    const newer = record({ agentSessionId: "newer", autoTitle: "Newer", createdAt: 2 });
    seed([newer, older]);
    const view = render(<Sidebar />);
    // Newest on top unless a project says otherwise.
    expect(titles(view.container)).toEqual(["Newer", "Older"]);
    fireEvent.contextMenu(screen.getByText("P3"));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /New sessions at the top/ }));
    view.unmount();
    seed([older, newer, record({ agentSessionId: "latest", autoTitle: "Latest", createdAt: 3 })]);
    expect(titles(render(<Sidebar />).container)).toEqual(["Older", "Newer", "Latest"]);
  });

  it("follows the general setting until a project chooses otherwise", () => {
    const initial = useStore.getState().uiPrefs;
    seed([record({ agentSessionId: "older", autoTitle: "Older", createdAt: 1 }), record({ agentSessionId: "newer", autoTitle: "Newer", createdAt: 2 })]);
    useStore.setState({ uiPrefs: { ...initial, newSessionsAtTop: true } });
    const { container } = render(<Sidebar />);
    expect(titles(container)).toEqual(["Newer", "Older"]);

    const toggle = () => {
      fireEvent.contextMenu(screen.getByText("P3"));
      fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /New sessions at the top/ }));
    };
    toggle();
    expect(titles(container)).toEqual(["Older", "Newer"]);
    // Back to what the general setting says: the project follows it again.
    toggle();
    act(() => useStore.setState({ uiPrefs: { ...initial, newSessionsAtTop: false } }));
    expect(titles(container)).toEqual(["Older", "Newer"]);
    act(() => useStore.setState({ uiPrefs: initial }));
  });

  it("reorders the pinned list independently of project sessions", () => {
    const first = record({ agentSessionId: "first", autoTitle: "First topic" });
    const second = record({ agentSessionId: "second", autoTitle: "Second topic" });
    const pinnedA = record({ agentSessionId: "pinned-a", autoTitle: "Pinned A", pinned: true });
    const pinnedB = record({ agentSessionId: "pinned-b", autoTitle: "Pinned B", pinned: true });
    const other = { ...workspace, id: "w2", displayPath: "/Users/p/P4" };
    seed([first, second, pinnedA]);
    useStore.setState({ workspaces: [workspace, other], records: { w1: [first, second, pinnedA], w2: [{ ...pinnedB, workspaceId: "w2" }] } });
    const { container } = render(<Sidebar />);

    fireEvent.click(screen.getByRole("button", { name: "Actions for Pinned B" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Move up" }));
    expect(titles(container)).toEqual(["Pinned B", "Pinned A", "First topic", "Second topic"]);
  });
});

describe("workers under their orchestrator", () => {
  it("fold finished workers away behind a count, and show them on request", async () => {
    const { fireEvent } = await import("@testing-library/react");
    localStorage.removeItem("thingmaker.sidebar.openTeams");
    seed([
      record({ agentSessionId: "o-1", titleOverlay: "Orchestrator run" }),
      record({ agentSessionId: "w-1", titleOverlay: "luna · first job", parentSessionId: "row-o-1" }),
      record({ agentSessionId: "w-2", titleOverlay: "luna · second job", parentSessionId: "row-o-1" }),
    ]);
    render(<Sidebar />);
    fireEvent.click(screen.getByRole("button", { name: /2 workers/ }));
    expect(screen.queryByText("luna · first job")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "show 2 finished" }));
    expect(screen.getByText("luna · first job")).toBeTruthy();
    expect(screen.getByText("luna · second job")).toBeTruthy();
  });
});

describe("the sidebar's layout outlives a restart", () => {
  it("keeps a folded workspace folded when the sidebar comes back", () => {
    localStorage.clear();
    seed([record({ agentSessionId: "5f1e2d3c-0000-4000-8000-000000000001", provider: "claude" })]);
    const first = render(<Sidebar />);
    expect(screen.getByText("New Session…")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Collapse" }));
    expect(screen.queryByText("New Session…")).toBeNull();
    first.unmount();
    render(<Sidebar />);
    expect(screen.queryByText("New Session…")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Expand" }));
    expect(screen.getByText("New Session…")).toBeTruthy();
    localStorage.clear();
  });

  it("folds and unfolds a project from its title too", () => {
    localStorage.clear();
    seed([record({ agentSessionId: "5f1e2d3c-0000-4000-8000-000000000002", provider: "claude" })]);
    render(<Sidebar />);
    const title = screen.getByText("P3").closest("button")!;
    expect(title.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(title);
    expect(screen.queryByText("New Session…")).toBeNull();
    expect(title.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(title);
    expect(screen.getByText("New Session…")).toBeTruthy();
    localStorage.clear();
  });
});
