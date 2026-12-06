/**
 * The team as an org chart: roles read from tags, suggested models from the
 * catalogs, and the chart's own editing — add a helper by role and model,
 * change who leads, give a helper another role.
 */
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Combo, OrchestratorChoice, ProviderModel } from "@thingmaker/contracts";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async () => {
    throw new Error("invoke is not available in tests");
  }),
  Channel: class {
    onmessage: ((event: unknown) => void) | null = null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { useStore } from "./store";
import { TeamChart } from "./components/TeamChart";
import { roleOf, starterCombo, starterLead, suggestModel, withRole } from "./teamRoles";
import { helperPresetFrom, workerFromPreset, type HelperPreset } from "./team";

const model = (id: string, name: string, efforts: string[], extra: Partial<ProviderModel> = {}): ProviderModel => ({ id, name, needsCredits: false, efforts, inputImage: true, isDefault: false, ...extra });
const catalogs = {
  claude: [model("opus", "Opus 5.5", ["low", "medium", "high", "xhigh", "max"], { isDefault: true }), model("sonnet", "Sonnet 5.5", ["low", "medium", "high"]), model("haiku", "Haiku 5.5", ["low", "high"])],
  codex: [model("gpt-6.1-sol", "GPT-6.1 Sol", ["low", "medium", "high", "xhigh"], { isDefault: true }), model("gpt-6-astra", "GPT-6 Astra", ["low", "high"])],
  gemini: [model("gemini-3.1-pro", "Gemini 3.1 Pro", ["low", "high"])],
};
const providers = [
  { provider: "claude", label: "Claude Code", resolved: { program: "claude" }, auth: { loggedIn: true } },
  { provider: "codex", label: "Codex", resolved: { program: "codex" }, auth: { loggedIn: true } },
  { provider: "gemini", label: "Gemini", resolved: { program: "agy" }, auth: { loggedIn: false } },
];

describe("roles", () => {
  it("are read from a helper's tags, and a custom set stays custom", () => {
    expect(roleOf({ capabilities: ["image", "ui"] })).toBe("artist");
    expect(roleOf({ capabilities: ["review"] })).toBe("reviewer");
    expect(roleOf({ capabilities: ["image", "ui", "code"] })).toBe("artist");
    expect(roleOf({ capabilities: [] })).toBeNull();
  });

  it("suggest a model that fits, a review on another provider than the lead", () => {
    const usable = ["claude", "codex"] as const;
    expect(suggestModel("artist", catalogs, usable, "claude").model?.id).toBe("gpt-6-astra");
    expect(suggestModel("quick", catalogs, usable, "claude").model?.id).toBe("haiku");
    expect(suggestModel("reviewer", catalogs, usable, "claude").provider).toBe("codex");
    expect(suggestModel("reviewer", catalogs, usable, "codex").model?.id).toBe("opus");
    expect(suggestModel("coder", catalogs, usable, "claude").model?.id).toBe("sonnet");
  });

  it("start a team on Opus with the helpers the shape names", () => {
    const usable = ["claude", "codex"] as const;
    expect(starterLead(catalogs, usable)).toEqual({ provider: "claude", model: "opus", effort: "high" });
    const combo = starterCombo("coders", catalogs, usable, "claude", { coder: "Coder", artist: "Artist", reviewer: "Reviewer", researcher: "Researcher", quick: "Quick helper" });
    expect(combo.workers.map((worker) => worker.name)).toEqual(["Coder", "Coder-2", "Coder-3"]);
  });

  it("keep a note the person wrote when the role changes", () => {
    const worker = { name: "Astra", provider: "codex" as const, capabilities: ["image", "ui"], note: "All the icons" };
    expect(withRole(worker, "reviewer")).toMatchObject({ capabilities: ["review"], note: "All the icons" });
    expect(withRole({ ...worker, note: "Images, icons and UI art" }, "reviewer").note).toBe("Checks another worker's result before it counts as done");
  });
});

describe("the team chart", () => {
  let orchestrator: OrchestratorChoice;
  let combo: Combo;
  const onChange = vi.fn((next: OrchestratorChoice, nextCombo: Combo) => {
    orchestrator = next;
    combo = nextCombo;
  });
  const draw = () => render(<TeamChart combo={combo} onChange={onChange} orchestrator={orchestrator} />);

  beforeEach(() => {
    orchestrator = { provider: "claude", model: "opus", effort: "xhigh" };
    combo = { workers: [{ name: "Sonnet", provider: "claude", model: "sonnet", effort: "high", capabilities: ["research"], note: "Reads docs and code, and answers questions" }], nativeSubagents: false };
    onChange.mockClear();
    useStore.setState({ providerModels: catalogs, providers, quotas: {}, loadProviderModels: vi.fn(async () => []), helperPresets: [], loadHelperPresets: vi.fn(async () => undefined) } as never);
  });
  afterEach(cleanup);

  it("assigns accounts independently to the lead and its helper", () => {
    const signIn = { provider: "claude" as const, loggedIn: true };
    useStore.setState({ accounts: { claude: [
      { id: "default", provider: "claude", label: "", active: true, isDefault: true, auth: signIn },
      { id: "helpers", provider: "claude", label: "Team work", active: false, isDefault: false, auth: signIn },
      { id: "signed-out", provider: "claude", label: "Signed out account", active: false, isDefault: false, auth: { ...signIn, loggedIn: false } },
    ] } });
    const { rerender } = draw();
    fireEvent.click(screen.getByRole("button", { name: /Leads/ }));
    expect(screen.queryByRole("option", { name: "Signed out account" })).toBeNull();
    fireEvent.change(screen.getByRole("combobox", { name: "Account" }), { target: { value: "default" } });
    expect(orchestrator.accountId).toBe("default");
    rerender(<TeamChart combo={combo} onChange={onChange} orchestrator={orchestrator} />);
    fireEvent.click(screen.getByRole("button", { name: /Sonnet/ }));
    fireEvent.change(screen.getByRole("combobox", { name: "Account" }), { target: { value: "helpers" } });
    expect(combo.workers[0]?.accountId).toBe("helpers");
    expect(orchestrator.accountId).toBe("default");
  });

  it("reads the team back in a sentence", () => {
    draw();
    expect(screen.getByText(/researches/)).toBeTruthy();
    expect(screen.getByText("Leads")).toBeTruthy();
  });

  it("adds a helper by what it does and the model picked for it", () => {
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
    const picker = screen.getByRole("region", { name: "Add a helper" });
    fireEvent.click(within(picker).getByRole("button", { name: /Artist/ }));
    const astra = within(picker).getByRole("button", { name: /GPT-6 Astra/ });
    expect(astra.textContent).toContain("suggested");
    expect((within(picker).getByRole("button", { name: /Gemini 3.1 Pro/ }) as HTMLButtonElement).getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(astra);
    expect(combo.workers[1]).toMatchObject({ name: "Artist", provider: "codex", model: "gpt-6-astra", capabilities: ["image", "ui"], note: "Images, icons and UI art" });
  });

  it("sets who may use agent chat, leaving the default out of what is saved", () => {
    const { rerender } = draw();
    fireEvent.click(screen.getByRole("button", { name: /Leads/ }));
    const chat = screen.getByRole("group", { name: "Agent chat" });
    expect(within(chat).getByRole("button", { name: "Cloud agents" }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText(/Local models are left out/)).toBeTruthy();
    fireEvent.click(within(chat).getByRole("button", { name: "Everyone" }));
    expect(combo.agentChat).toBe("all");
    rerender(<TeamChart combo={combo} onChange={onChange} orchestrator={orchestrator} />);
    expect(screen.getByText(/local models too/)).toBeTruthy();
    fireEvent.click(within(screen.getByRole("group", { name: "Agent chat" })).getByRole("button", { name: "Nobody" }));
    expect(combo.agentChat).toBe("off");
    rerender(<TeamChart combo={combo} onChange={onChange} orchestrator={orchestrator} />);
    fireEvent.click(within(screen.getByRole("group", { name: "Agent chat" })).getByRole("button", { name: "Cloud agents" }));
    expect("agentChat" in combo).toBe(false);
  });

  it("changes who leads from the same picker and keeps signed-out Gemini unavailable", () => {
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Leads/ }));
    fireEvent.click(screen.getByRole("button", { name: /Opus 5.5 · Claude Code/ }));
    const picker = screen.getByRole("region", { name: "Who leads this team" });
    const gemini = within(picker).getByRole("button", { name: /Gemini 3.1 Pro/ });
    expect(gemini.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(gemini);
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.click(within(picker).getByRole("button", { name: /GPT-6.1 Sol/ }));
    expect(orchestrator).toEqual({ provider: "codex", model: "gpt-6.1-sol", effort: "xhigh" });
  });

  it("lets signed-in Gemini lead while preserving the chosen helpers", () => {
    useStore.setState({ providers: providers.map((entry) => entry.provider === "gemini" ? { ...entry, auth: { loggedIn: true } } : entry) } as never);
    const helpers = combo;
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Leads/ }));
    fireEvent.click(screen.getByRole("button", { name: /Opus 5.5 · Claude Code/ }));
    const picker = screen.getByRole("region", { name: "Who leads this team" });
    const gemini = within(picker).getByRole("button", { name: /Gemini 3.1 Pro/ });
    expect(gemini.getAttribute("aria-disabled")).toBe("false");
    fireEvent.click(gemini);
    expect(orchestrator).toMatchObject({ provider: "gemini", model: "gemini-3.1-pro" });
    expect(orchestrator.effort).not.toBe("xhigh");
    expect(combo).toEqual(helpers);
  });

  it("keeps a helper's own instructions, sent with every task it gets", () => {
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Sonnet 5.5/ }));
    fireEvent.change(screen.getByRole("textbox", { name: "Its own instructions" }), { target: { value: "Cite the files you read." } });
    expect(combo.workers[0]?.prompt).toBe("Cite the files you read.");
    cleanup();
    draw();
    expect(screen.getByText("instructions")).toBeTruthy();
  });

  it("says when a helper's model is no longer in its provider's list", () => {
    combo = { ...combo, workers: [{ ...combo.workers[0]!, model: "sonnet-4" }] };
    draw();
    expect(screen.getByText("Not in Claude Code's model list now")).toBeTruthy();
  });

  it("gives a helper another role, and removes it", () => {
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Sonnet 5.5/ }));
    const editor = screen.getByRole("region", { name: "Sonnet" });
    fireEvent.click(within(editor).getByRole("button", { name: /Reviewer/ }));
    expect(combo.workers[0]?.capabilities).toEqual(["review"]);
    fireEvent.click(within(editor).getByRole("button", { name: "Remove helper" }));
    expect(combo.workers).toEqual([]);
  });

  it("saves a helper as a preset, with everything it is", async () => {
    const saveHelperPreset = vi.fn(async () => null);
    useStore.setState({ saveHelperPreset } as never);
    combo = { ...combo, workers: [{ ...combo.workers[0]!, prompt: "Cite the files you read." }] };
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Sonnet 5.5/ }));
    fireEvent.click(screen.getByRole("button", { name: "Save as helper preset" }));
    expect(saveHelperPreset).toHaveBeenCalledWith(combo.workers[0]);
  });

  it("offers saved helpers first when adding one, and adds one as saved", () => {
    const fixer: HelperPreset = { id: "h1", name: "Artist Fixer", worker: { name: "Artist Fixer", provider: "codex", model: "gpt-6.1-sol", effort: "high", capabilities: ["image", "ui"], note: "All icon work", prompt: "Flat pastel style" }, updatedAt: 0 };
    useStore.setState({ helperPresets: [fixer] } as never);
    combo = { ...combo, workers: [...combo.workers, { ...fixer.worker }] };
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
    const picker = screen.getByRole("region", { name: "Add a helper" });
    const presets = within(picker).getByRole("group", { name: "Helper presets" });
    fireEvent.click(within(presets).getByRole("button", { name: /^Artist Fixer/ }));
    expect(combo.workers[2]).toEqual({ ...fixer.worker, name: "Artist Fixer-2" });
  });
});

describe("helper presets", () => {
  it("update the preset with the same name, and rename on a team that has it", () => {
    const worker = { name: "Artist Fixer", provider: "codex" as const, capabilities: ["image", "ui"] };
    const first = helperPresetFrom(worker, []);
    const again = helperPresetFrom({ ...worker, name: "artist fixer", effort: "high" }, [first]);
    expect(again.id).toBe(first.id);
    expect(again.worker.effort).toBe("high");
    expect(workerFromPreset(first, ["Artist Fixer"]).name).toBe("Artist Fixer-2");
    expect(workerFromPreset(first, []).name).toBe("Artist Fixer");
  });
});
