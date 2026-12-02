/**
 * A project's home: one box starts a session with what was typed, a team
 * can be chosen first, and the recent sessions open from their row.
 */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls = vi.hoisted(() => ({ api: {} as Record<string, ReturnType<typeof vi.fn>> }));
vi.mock("./ipc", () => ({
  api: new Proxy(calls.api, { get: (target, key: string) => (target[key] ??= vi.fn(async () => undefined)) }),
}));
import { useStore } from "./store";
import { WorkspaceView, homePath } from "./components/WorkspaceView";

const record = (n: number) => ({
  id: `r${n}`,
  workspaceId: "w1",
  agentSessionId: `agent-${n}`,
  autoTitle: `Task ${n}`,
  origin: "desktop",
  archiveState: "active",
  pinned: false,
  lastSeen: 1_000_000 - n,
  provider: "claude",
  createdAt: 0,
});

const preset = { id: "p1", name: "Big Brain", orchestrator: { provider: "claude", model: "opus" }, combo: { workers: [] }, updatedAt: 0 };

// Tests below swap these for mocks; each test starts from the real ones.
const { openSession: realOpenSession, openSessionWithPreset: realOpenSessionWithPreset } = useStore.getState();

beforeEach(() => {
  for (const key of Object.keys(calls.api)) delete calls.api[key];
  useStore.setState({
    workspaces: [{ id: "w1", displayPath: "/Users/someone/hunted", canonicalRoot: "/Users/someone/hunted" }],
    inspections: {
      w1: {
        identity: { canonicalRoot: "/Users/someone/hunted", workspaceHash: "w-b85f2f60bb294c35aa" },
        record: { trustState: "trusted_local" },
        sources: [
          { path: "CLAUDE.md", present: false, bytes: 0, executable: false, summary: [] },
          { path: ".mcp.json", present: false, bytes: 0, executable: false, summary: [] },
        ],
        trustDigest: "af1349b9f5f9a1a6ff",
        trustStale: false,
        isGitRepository: true,
        isUnityProject: false,
      },
    },
    records: { w1: [...Array.from({ length: 10 }, (_, n) => record(n)), { ...record(99), archiveState: "archived" }] },
    repoInfo: { w1: { head: "main", detached: false, ahead: 0, behind: 0 } },
    providers: [{ provider: "claude", resolved: {}, auth: { loggedIn: true } }],
    teamPresets: [preset],
    projectTeamPresetIds: {},
    sessions: {},
    sessionDefaults: {},
    providerModels: {},
    starting: null,
    openSession: realOpenSession,
    openSessionWithPreset: realOpenSessionWithPreset,
  } as never);
});
afterEach(cleanup);

describe("a project's home", () => {
  it("starts a session with what was typed", () => {
    const openSession = vi.fn(async () => undefined);
    useStore.setState({ openSession } as never);
    render(<WorkspaceView workspaceId="w1" />);
    const input = screen.getByRole("textbox", { name: "Prompt" });
    fireEvent.change(input, { target: { value: "Add the reward ladder" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(openSession).toHaveBeenCalledWith("w1", { mode: "new" }, "claude", { message: "Add the reward ladder" });
  });

  it("preselects the project team and lets the composer start this session without it", () => {
    const openSession = vi.fn(async () => undefined);
    const openSessionWithPreset = vi.fn(async () => undefined);
    useStore.setState({ openSession, openSessionWithPreset, projectTeamPresetIds: { w1: preset.id } } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSessionWithPreset).toHaveBeenCalledWith("w1", preset, undefined);
    fireEvent.click(screen.getByRole("button", { name: "Big Brain" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "No team" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSession).toHaveBeenCalledWith("w1", { mode: "new" }, "claude", {});
    expect(useStore.getState().projectTeamPresetIds).toEqual({ w1: preset.id });
  });

  it("lets the project team's lead be changed for this start, leaving the saved team alone", () => {
    const openSessionWithPreset = vi.fn(async () => undefined);
    const sonnet = { id: "sonnet", name: "Sonnet", needsCredits: false, efforts: [], inputImage: true, isDefault: false };
    useStore.setState({ openSessionWithPreset, projectTeamPresetIds: { w1: preset.id }, providerModels: { claude: [sonnet] }, loadProviderModels: vi.fn(async () => []) } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByTitle("Provider and model"));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Sonnet" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSessionWithPreset).toHaveBeenCalledWith("w1", { ...preset, orchestrator: { provider: "claude", model: "sonnet" } }, undefined);
    expect(useStore.getState().teamPresets).toEqual([preset]);
  });

  it("starts the default team on another provider with its workers", () => {
    const saved = { ...preset, combo: { workers: [{ name: "Reviewer", provider: "claude", capabilities: ["review"] }] } };
    calls.api.sessionOpen = vi.fn(() => new Promise(() => undefined));
    useStore.setState({
      teamPresets: [saved],
      projectTeamPresetIds: { w1: saved.id },
      providers: [...(useStore.getState().providers ?? []), { provider: "codex", resolved: {}, auth: { loggedIn: true } }],
      providerModels: { codex: [{ id: "gpt-test", name: "GPT Test", needsCredits: false, efforts: [], inputImage: true, isDefault: true }] },
      loadProviderModels: vi.fn(async () => []),
    } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByTitle("Provider and model"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Codex" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "GPT Test" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(calls.api.sessionOpen).toHaveBeenCalledWith({
      workspaceId: "w1", mode: { mode: "new" }, provider: "codex", model: "gpt-test", combo: saved.combo,
    });
    expect(useStore.getState().teamPresets).toEqual([saved]);
  });

  it("loads the saved project team for a default launch and falls back when the preset is missing", async () => {
    useStore.setState({ sessionDefaults: { claude: { model: "haiku" } } });
    const edited = { ...preset, orchestrator: { provider: "codex", model: "gpt-test", effort: "high" } };
    calls.api.prefGet = vi.fn(async (key) => ({ teamPresets: [edited], projectTeamPresets: { w1: preset.id, w2: "removed" } })[key as "teamPresets" | "projectTeamPresets"]);
    calls.api.sessionOpen = vi.fn(() => new Promise(() => undefined));
    await useStore.getState().loadTeamPresets();
    void useStore.getState().openSession("w1", { mode: "new" });
    expect(calls.api.sessionOpen).toHaveBeenLastCalledWith({ workspaceId: "w1", mode: { mode: "new" }, provider: "codex", model: "gpt-test", reasoningEffort: "high", combo: preset.combo });
    void useStore.getState().openSession("w1", { mode: "new" }, "claude");
    expect(calls.api.sessionOpen).toHaveBeenLastCalledWith({ workspaceId: "w1", mode: { mode: "new" }, provider: "claude", model: "haiku" });
    void useStore.getState().openSession("w2", { mode: "new" });
    expect(calls.api.sessionOpen).toHaveBeenLastCalledWith({ workspaceId: "w2", mode: { mode: "new" }, provider: "claude", model: "haiku" });
  });

  it("starts with the chosen team", () => {
    const openSessionWithPreset = vi.fn(async () => undefined);
    useStore.setState({ openSessionWithPreset } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByRole("button", { name: "Set team" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Big Brain" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSessionWithPreset).toHaveBeenCalledWith("w1", preset, undefined);
  });

  it("distinguishes local chat and agent choices and starts the selected harness with its resources", async () => {
    const openSession = vi.fn(async () => undefined);
    const localModel = { name: "qwen2.5-coder:7b", needsCredits: false, efforts: [], inputImage: false, isDefault: false };
    useStore.setState({
      openSession,
      providers: [{ provider: "local", resolved: {}, auth: { loggedIn: true } }],
      providerModels: { local: [{ ...localModel, id: "@chat/qwen2.5-coder:7b" }, { ...localModel, id: "@agent/qwen2.5-coder:7b" }, { ...localModel, id: "@agent/@codex/qwen2.5-coder:7b", name: "qwen2.5-coder:7b · Codex" }] },
      loadProviderModels: vi.fn(async () => []),
    } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByTitle("Provider and model"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Local Models" }));
    expect(screen.getByRole("menuitemradio", { name: "qwen2.5-coder:7b · Chat" })).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitemradio", { name: "qwen2.5-coder:7b · Agent" }));
    expect(screen.getByTitle("Provider and model").textContent).toContain("qwen2.5-coder:7b · Agent");
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSession).toHaveBeenCalledWith("w1", { mode: "new" }, "local", { model: "@agent/qwen2.5-coder:7b" });
    calls.api.memberResources = vi.fn(async () => ({ entries: [{ name: "probe", id: "skill:user:probe", kind: "skill", group: "user", available: true }], notes: [] }));
    fireEvent.click(screen.getByText("Skills and connections", { selector: "summary" }));
    fireEvent.change(screen.getByLabelText("Harness"), { target: { value: "codex" } });
    fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
    fireEvent.click(await screen.findByRole("checkbox", { name: "probe" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSession).toHaveBeenLastCalledWith("w1", { mode: "new" }, "local", {
      model: "@agent/@codex/qwen2.5-coder:7b", resources: { skills: ["skill:user:probe"], mcps: [] },
    });
  });

  it("offers local image models as a group of their own, and starts on one without Ollama", () => {
    const openSession = vi.fn(async () => undefined);
    const flux = { id: "@image/flux2-klein-4b", name: "FLUX.2 [klein] 4B", description: "Image · 4.6 GB · Apache 2.0", needsCredits: false, efforts: [], inputImage: true, isDefault: false };
    useStore.setState({
      openSession,
      // Ollama is not installed: only the image model is listed.
      providers: [{ provider: "claude", resolved: {}, auth: { loggedIn: true } }, { provider: "local", problem: "Ollama is not installed." }],
      providerModels: { local: [flux] },
      loadProviderModels: vi.fn(async () => []),
    } as never);
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByTitle("Provider and model"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Local Models" }));
    expect(screen.getByText("Image", { selector: ".home-choice-label" })).toBeTruthy();
    fireEvent.click(screen.getByRole("menuitemradio", { name: "FLUX.2 [klein] 4B · Image" }));
    expect(screen.getByTitle("Provider and model").textContent).toContain("FLUX.2 [klein] 4B · Image");
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSession).toHaveBeenCalledWith("w1", { mode: "new" }, "local", { model: "@image/flux2-klein-4b" });
  });

  it("lets a Claude Code session leave Local images out under Skills and connections", async () => {
    const openSession = vi.fn(async () => undefined);
    const flux = { id: "@image/flux2-klein-4b", name: "FLUX.2 [klein] 4B", description: "Image · 4.6 GB · Apache 2.0", needsCredits: false, efforts: [], inputImage: true, isDefault: false };
    useStore.setState({
      openSession,
      providers: [{ provider: "claude", resolved: {}, auth: { loggedIn: true } }],
      providerModels: { local: [flux] },
      loadProviderModels: vi.fn(async () => []),
    } as never);
    calls.api.memberResources = vi.fn(async () => ({ entries: [{ name: "Local images", id: "mcp:builtin:local-images", kind: "mcp", group: "builtin", available: true }], notes: [] }));
    render(<WorkspaceView workspaceId="w1" />);
    fireEvent.click(screen.getByText("Skills and connections", { selector: "summary" }));
    expect(screen.getByText(/Includes Local images/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
    fireEvent.click(screen.getByRole("button", { name: /MCPs/ }));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Local images" }));
    fireEvent.click(screen.getByRole("button", { name: "Start session" }));
    expect(openSession).toHaveBeenLastCalledWith("w1", { mode: "new" }, "claude", { resources: { skills: [], mcps: [] } });
  });

  it("lists recent sessions, folds the rest, and opens one from its row", () => {
    const openSession = vi.fn(async () => undefined);
    useStore.setState({ openSession } as never);
    render(<WorkspaceView workspaceId="w1" />);
    expect(screen.getByText("~/hunted")).toBeTruthy();
    expect(screen.queryByText("Task 8")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Show all 10" }));
    expect(screen.getByText("Task 9")).toBeTruthy();
    expect(screen.queryByText("Task 99")).toBeNull();
    fireEvent.click(screen.getByText("Task 0"));
    expect(openSession).toHaveBeenCalledWith("w1", { mode: "resume", session_id: "agent-0" });
  });
});

describe("a new session's first message", () => {
  it("is held until the agent is ready", () => {
    vi.mocked(calls.api.sessionOpen ?? (calls.api.sessionOpen = vi.fn())).mockReturnValue(new Promise(() => undefined) as never);
    void useStore.getState().openSession("w1", { mode: "new" }, "claude", { message: "Hello" });
    expect(useStore.getState().starting).toMatchObject({ draft: "Hello", queued: true });
  });
});

it("shows the home folder as ~", () => {
  expect(homePath("/Users/someone/hunted")).toBe("~/hunted");
  expect(homePath("C:\\Users\\someone\\hunted")).toBe("~\\hunted");
  expect(homePath("/opt/work")).toBe("/opt/work");
});
