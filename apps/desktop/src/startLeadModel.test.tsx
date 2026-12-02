/**
 * Starting a session with a team: the lead's model can be chosen before the
 * first message, as it can once the session runs. The team keeps deciding
 * which provider leads.
 */
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { TeamPreset } from "@thingmaker/contracts";

vi.mock("./ipc", () => ({ api: new Proxy({}, { get: () => vi.fn(async () => undefined) }) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined }) }));

import { useStore } from "./store";
import { StartBox, withLeadModel } from "./components/WorkspaceView";

const initial = useStore.getState();
const team: TeamPreset = {
  id: "game",
  name: "Game team",
  orchestrator: { provider: "claude", model: "opus", effort: "high" },
  combo: { workers: [{ name: "Luna", provider: "codex", model: "gpt-6-luna" }], nativeSubagents: false },
  updatedAt: 0,
} as TeamPreset;
const CLAUDE = [
  { id: "opus", name: "Opus 5.5", needsCredits: false, efforts: ["low", "high"], inputImage: true, isDefault: true },
  { id: "sonnet", name: "Sonnet 5.5", needsCredits: false, efforts: ["low", "high"], inputImage: true, isDefault: false },
  { id: "haiku", name: "Haiku 5.5", needsCredits: false, efforts: [], inputImage: true, isDefault: false },
];
const CODEX = [{ id: "gpt-6", name: "GPT-6", needsCredits: false, efforts: [], inputImage: true, isDefault: true }];
const openSessionWithPreset = vi.fn(async () => undefined);

beforeEach(() => {
  openSessionWithPreset.mockClear();
  useStore.setState({
    ...initial,
    providers: [
      { provider: "claude", resolved: {}, auth: { loggedIn: true } },
      { provider: "codex", resolved: {}, auth: { loggedIn: true } },
    ],
    providerModels: { claude: CLAUDE, codex: CODEX },
    loadProviderModels: vi.fn(async () => undefined),
    teamPresets: [team],
    sessionDefaults: {},
    openSessionWithPreset,
  } as never);
});
afterEach(cleanup);

it("starts a team session on the lead model picked before the first message", () => {
  render(<StartBox initialPreset={team} name="Project" trusted workspaceId="w" />);
  const chip = screen.getByRole("button", { name: /Opus 5.5/ });
  fireEvent.click(chip);
  const menu = screen.getByRole("menu");
  // Only the team's provider is offered: the team decides who leads.
  expect(within(menu).queryByText("Codex")).toBeNull();
  fireEvent.click(within(menu).getByRole("menuitemradio", { name: /Sonnet 5.5/ }));
  expect(screen.getByRole("button", { name: /Sonnet 5.5/ })).toBeTruthy();
  fireEvent.change(screen.getByRole("textbox", { name: "Prompt" }), { target: { value: "Build it" } });
  fireEvent.click(screen.getByRole("button", { name: "Start session" }));
  expect(openSessionWithPreset).toHaveBeenCalledWith("w", { ...team, orchestrator: { provider: "claude", model: "sonnet", effort: "high" } }, "Build it");
});

it("starts on the team's own lead when nothing was picked", () => {
  render(<StartBox initialPreset={team} name="Project" trusted workspaceId="w" />);
  fireEvent.click(screen.getByRole("button", { name: "Start session" }));
  expect(openSessionWithPreset).toHaveBeenCalledWith("w", team, undefined);
});

it("drops the team's effort when the picked model does not offer it", () => {
  expect(withLeadModel(team, "haiku", CLAUDE).orchestrator).toEqual({ provider: "claude", model: "haiku" });
  expect(withLeadModel(team, "sonnet", CLAUDE).orchestrator).toEqual({ provider: "claude", model: "sonnet", effort: "high" });
});
