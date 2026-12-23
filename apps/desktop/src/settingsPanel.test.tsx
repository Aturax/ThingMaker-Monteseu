/**
 * Settings in tabs: the tab comes from the view (⌘I opens Integrations),
 * reply suggestions are one menu over every ready provider's models, and a
 * default model chosen here is what new sessions start with.
 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ProviderModel } from "@thingmaker/contracts";

const calls = vi.hoisted(() => ({ api: {} as Record<string, ReturnType<typeof vi.fn>> }));
vi.mock("./ipc", () => ({
  api: new Proxy(calls.api, { get: (target, key: string) => (target[key] ??= vi.fn(async () => undefined)) }),
}));
import { useStore } from "./store";
import { SettingsPanel } from "./components/SettingsPanel";

const model = (id: string, efforts: string[] = []): ProviderModel => ({ id, name: id, needsCredits: false, efforts, inputImage: false, isDefault: false });
const settings = {
  enabled: true,
  notifyCompleted: true,
  notifyFailed: true,
  notifyNeedsInput: true,
  quietHoursStart: "00:00",
  quietHoursEnd: "00:00",
  mutedWorkspaceIds: [],
  closeBehavior: "ask",
  keepAwake: true,
  keepAwakeOnBattery: false,
  replySuggestionModel: "",
};

beforeEach(() => {
  for (const key of Object.keys(calls.api)) delete calls.api[key];
  useStore.setState({
    settings,
    providers: [
      { provider: "claude", label: "Claude Code", resolved: {}, auth: { loggedIn: true } },
      { provider: "codex", label: "Codex", resolved: {}, auth: { loggedIn: true } },
    ],
    providerModels: { claude: [model("opus", ["low", "high"]), model("haiku")], codex: [model("gpt-test")] },
    sessionDefaults: {},
    workspaces: [],
    teamPresets: [],
    projectTeamPresetIds: {},
    quickChats: [],
    view: { kind: "settings" },
  } as never);
});
afterEach(cleanup);

describe("Settings", () => {
  it("selects dictation cleanup independently from reply suggestions", async () => {
    calls.api.voiceStatus = vi.fn(async () => false);
    calls.api.voiceDevices = vi.fn(async () => []);
    const saveSettings = vi.fn(async () => undefined);
    useStore.setState({ view: { kind: "settings", tab: "chat" }, saveSettings,
      settings: { ...settings, replySuggestionProvider: "claude", replySuggestionModel: "haiku" } } as never);
    render(<SettingsPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Dictation cleanup" }));
    fireEvent.click(screen.getByRole("option", { name: "Codex · gpt-test" }));
    expect(saveSettings).toHaveBeenCalledWith(expect.objectContaining({ voiceCleanupProvider: "codex", voiceCleanupModel: "gpt-test", replySuggestionProvider: "claude", replySuggestionModel: "haiku" }));
    await act(async () => {});
  });
  it("opens on the tab the view asks for, and switches from the bar", () => {
    useStore.setState({ view: { kind: "settings", tab: "chat" } } as never);
    render(<SettingsPanel />);
    expect(screen.getByRole("tab", { name: "Chat" }).getAttribute("aria-selected")).toBe("true");
    fireEvent.click(screen.getByRole("tab", { name: "Default Models" }));
    expect(useStore.getState().view).toEqual({ kind: "settings", tab: "models" });
  });

  it("offers reply suggestions from every ready provider in one menu", async () => {
    const saveSettings = vi.fn(async () => undefined);
    useStore.setState({ view: { kind: "settings", tab: "chat" }, saveSettings } as never);
    render(<SettingsPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Reply suggestions" }));
    fireEvent.click(screen.getByRole("option", { name: "Codex · gpt-test" }));
    expect(saveSettings).toHaveBeenCalledWith(expect.objectContaining({ replySuggestionProvider: "codex", replySuggestionModel: "gpt-test" }));
  });

  it("sets the model and effort new sessions start with", async () => {
    calls.api.prefSet = vi.fn(async () => undefined);
    useStore.setState({ view: { kind: "settings", tab: "models" } } as never);
    render(<SettingsPanel />);
    fireEvent.click(screen.getByRole("button", { name: "Claude Code model" }));
    await act(async () => {
      fireEvent.click(screen.getByRole("option", { name: "haiku" }));
    });
    expect(useStore.getState().sessionDefaults.claude).toEqual({ model: "haiku" });
    expect(calls.api.prefSet).toHaveBeenCalledWith("session_defaults", { claude: { model: "haiku" } });
  });

  it("saves a default team for the selected project and can return to a single agent", async () => {
    calls.api.prefSet = vi.fn(async () => undefined);
    useStore.setState({
      view: { kind: "settings", tab: "integrations" },
      workspaces: [{ id: "w1", displayPath: "/work/Studio" }, { id: "w2", displayPath: "/work/Lab" }],
      teamPresets: [{ id: "p1", name: "Game team", orchestrator: { provider: "claude" }, combo: { workers: [] }, updatedAt: 0 }],
    } as never);
    render(<SettingsPanel />);
    expect(screen.getByRole("button", { name: "Default team" }).textContent).toContain("Single agent");
    fireEvent.click(screen.getByRole("button", { name: "Default team" }));
    await act(async () => fireEvent.click(screen.getByRole("option", { name: "Game team" })));
    expect(calls.api.prefSet).toHaveBeenLastCalledWith("projectTeamPresets", { w1: "p1" });
    fireEvent.click(screen.getByRole("button", { name: "Project" }));
    fireEvent.click(screen.getByRole("option", { name: "Lab" }));
    expect(screen.getByRole("button", { name: "Default team" }).textContent).toContain("Single agent");
    fireEvent.click(screen.getByRole("button", { name: "Project" }));
    fireEvent.click(screen.getByRole("option", { name: "Studio" }));
    expect(screen.getByRole("button", { name: "Default team" }).textContent).toContain("Game team");
    fireEvent.click(screen.getByRole("button", { name: "Default team" }));
    await act(async () => fireEvent.click(screen.getByRole("option", { name: "Single agent" })));
    expect(calls.api.prefSet).toHaveBeenLastCalledWith("projectTeamPresets", {});
  });

  describe("Quota fallback", () => {
    const cooling = (over = {}) => ({ provider: "claude", accountId: "a2", pool: "five_hour", poolLabel: "Claude/GPT · 5h", untilUnixMs: Date.now() + 90 * 60_000 - 5_000, reason: "limit", source: "reactive", ...over });
    const open = (extra = {}) => {
      useStore.setState({
        view: { kind: "settings", tab: "models" },
        settings: { ...settings, quotaFallbackEnabled: true },
        accounts: { claude: [{ id: "a1", label: "Main", isDefault: true }, { id: "a2", label: "Work", isDefault: false }] },
        ...extra,
      } as never);
    };

    it("is off by default and saves the mode and legacy flag together", async () => {
      const saveSettings = vi.fn(async () => undefined);
      useStore.setState({ view: { kind: "settings", tab: "models" }, saveSettings } as never);
      render(<SettingsPanel />);
      const chooser = screen.getByRole("button", { name: "When a usage limit is reached" });
      expect(chooser.textContent).toBe("Off");
      expect(screen.queryByText("Cooling down")).toBeNull();
      fireEvent.click(chooser);
      fireEvent.click(screen.getByRole("option", { name: /Ask me/ }));
      expect(saveSettings).toHaveBeenLastCalledWith(expect.objectContaining({ quotaFallbackMode: "ask", quotaFallbackEnabled: false }));
      fireEvent.click(chooser);
      fireEvent.click(screen.getByRole("option", { name: /Automatic/ }));
      expect(saveSettings).toHaveBeenLastCalledWith(expect.objectContaining({ quotaFallbackMode: "auto", quotaFallbackEnabled: true }));
      await act(async () => { open(); });
      fireEvent.click(chooser);
      fireEvent.click(screen.getByRole("option", { name: /Off/ }));
      expect(saveSettings).toHaveBeenLastCalledWith(expect.objectContaining({ quotaFallbackMode: "off", quotaFallbackEnabled: false }));
    });

    it.each([
      [{ quotaFallbackEnabled: true }, "Automatic", true],
      [{ quotaFallbackEnabled: false }, "Off", false],
      [{ quotaFallbackMode: "ask", quotaFallbackEnabled: false }, "Ask me", true],
      [{ quotaFallbackMode: "off", quotaFallbackEnabled: true }, "Off", false],
    ])("maps %j to %s", async (extra, label, cooling) => {
      open({ settings: { ...settings, ...extra } });
      render(<SettingsPanel />);
      await act(async () => {});
      expect(screen.getByRole("button", { name: "When a usage limit is reached" }).textContent).toBe(label);
      expect(Boolean(screen.queryByText("Cooling down"))).toBe(cooling);
    });

    it("lists the accounts cooling down and resets one or all", async () => {
      calls.api.quotaCooldownsGet = vi.fn(async () => [cooling(), cooling({ provider: "codex", accountId: "x9", pool: "weekly", poolLabel: "GPT · week" })]);
      calls.api.quotaCooldownsReset = vi.fn(async () => undefined);
      open();
      render(<SettingsPanel />);
      await act(async () => {});
      expect(screen.getByText("Claude Code · Work")).toBeTruthy();
      expect(screen.getByText(/Claude\/GPT · 5h · back in 1 h 30 min/)).toBeTruthy();
      await act(async () => fireEvent.click(screen.getByRole("button", { name: "Reset Claude Code · Work" })));
      expect(calls.api.quotaCooldownsReset).toHaveBeenLastCalledWith({ provider: "claude", accountId: "a2", pool: "five_hour" });
      await act(async () => fireEvent.click(screen.getByRole("button", { name: "Reset all" })));
      expect(calls.api.quotaCooldownsReset).toHaveBeenLastCalledWith({});
    });

    it("says so when nothing is cooling down", async () => {
      calls.api.quotaCooldownsGet = vi.fn(async () => []);
      open();
      render(<SettingsPanel />);
      await act(async () => {});
      expect(screen.getByText("No account is cooling down")).toBeTruthy();
    });

    it("shows an error and retries", async () => {
      calls.api.quotaCooldownsGet = vi.fn().mockRejectedValueOnce(new Error("boom")).mockResolvedValueOnce([]);
      open();
      render(<SettingsPanel />);
      await act(async () => {});
      expect(screen.getByText("Could not load the accounts that are cooling down.")).toBeTruthy();
      await act(async () => fireEvent.click(screen.getByRole("button", { name: "Retry" })));
      expect(screen.getByText("No account is cooling down")).toBeTruthy();
    });
  });

  it("shows the alert types only while notifications are on", () => {
    useStore.setState({ view: { kind: "settings", tab: "notifications" } } as never);
    const { rerender } = render(<SettingsPanel />);
    expect(screen.getByRole("switch", { name: "A turn finished" })).toBeTruthy();
    useStore.setState({ settings: { ...settings, enabled: false } } as never);
    rerender(<SettingsPanel />);
    expect(screen.queryByRole("switch", { name: "A turn finished" })).toBeNull();
  });
});
