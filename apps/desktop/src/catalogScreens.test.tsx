/**
 * The catalog screens: Browse lists what catalogs offer against what is
 * here, installing goes through a preview that asks to trust any catalog but
 * the default, the sources screen shows problems and takes a token without
 * keeping it, updates say what changes and keep an edited team by default,
 * and Export for a catalog checks for private details before saving.
 */
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CatalogItem, CatalogStatus, MemberResourceCatalog, ProviderModel, TeamPreset } from "@thingmaker/contracts";

const calls = vi.hoisted(() => ({ api: {} as Record<string, ReturnType<typeof vi.fn>> }));
vi.mock("./ipc", () => ({
  api: new Proxy(calls.api, { get: (target, key: string) => (target[key] ??= vi.fn(async () => undefined)) }),
}));
import { api } from "./ipc";
import { useStore } from "./store";
import { CatalogBrowse } from "./components/CatalogBrowse";
import { CatalogInstall } from "./components/CatalogInstall";
import { CatalogSources } from "./components/CatalogSources";
import { CatalogUpdate } from "./components/CatalogUpdate";
import { CatalogExport } from "./components/CatalogExport";
import { TeamsView } from "./components/TeamsView";
import { readCatalogItems, sourceFor } from "./catalog";
import { teamContentHash } from "./teamFile";
import { FEATURES } from "./features";

const status = (id: string, name: string, patch: Partial<CatalogStatus> = {}): CatalogStatus => ({
  source: { id, location: id === "default" ? "owner/teams" : `https://git.example.com/${id}.git`, isDefault: id === "default", hasToken: false },
  name,
  description: null,
  maintainer: null,
  allowsSkills: true,
  refreshedAt: Date.now() - 10 * 60_000,
  counts: { teams: 1, helpers: 0, skills: 1 },
  problem: null,
  ...patch,
});
const OTHER = "a1b2c3d4e5f6";
const teamText = (id: string, name: string, version: string, extra: Record<string, unknown> = {}) =>
  JSON.stringify({
    format: "thingmaker.teams",
    version: 3,
    teams: [
      {
        name,
        catalog: { id, version, description: `${name} does things`, author: "Example Author", tags: ["games"] },
        requires: [{ kind: "mcp", name: "engine", hint: "From the engine's package manager" }],
        orchestrator: { provider: "claude", model: "opus", effort: "high", uses: { skills: ["playtest"], mcps: [] } },
        combo: {
          workers: [
            { name: "Coder", provider: "codex", model: "gpt-6.1-sol", effort: "high", capabilities: ["code"], prompt: "Keep changes small.\nRun the tests.", uses: { skills: ["scene-tools"], mcps: ["engine"] } },
            { name: "Reviewer", provider: "codex", model: "gpt-6-luna", capabilities: ["review"], note: "Checks the work" },
          ],
          nativeSubagents: false,
          agentChat: "all",
        },
        ...extra,
      },
    ],
  });
const items = (): CatalogItem[] => [
  { catalogId: "default", kind: "team", path: "teams/game-crew.team.json", text: teamText("game-crew", "Game Crew", "1.3") },
  { catalogId: "default", kind: "skill", path: "skills/scene-tools", skill: { name: "scene-tools", description: "Builds scenes", files: 3, bytes: 1200 } },
  { catalogId: OTHER, kind: "team", path: "teams/ops.team.json", text: teamText("ops", "Ops Analyst", "0.4") },
];
const resources: MemberResourceCatalog = {
  entries: [
    { id: "skill:user:playtest", kind: "skill", name: "playtest", description: "", group: "user", available: true, problem: null },
    { id: "skill:user:private", kind: "skill", name: "private-notes", description: "", group: "user", available: true, problem: null },
  ],
  notes: [],
  problem: null,
};
const model = (id: string, isDefault = false): ProviderModel => ({ id, name: id, needsCredits: false, efforts: ["low", "high"], inputImage: false, isDefault });

function setup(patch: Record<string, unknown> = {}) {
  useStore.setState({
    catalogs: [status("default", "Team repo"), status(OTHER, "Studio internal")],
    catalogItems: items(),
    catalogDismissed: {},
    catalogRefreshing: null,
    teamPresets: [],
    helperPresets: [],
    error: null,
    providers: [
      { provider: "claude", label: "Claude Code", resolved: { program: "claude" } as never, auth: { provider: "claude", loggedIn: true } },
      { provider: "codex", label: "Codex", resolved: { program: "codex" } as never, auth: { provider: "codex", loggedIn: true } },
    ],
    providerModels: { claude: [model("opus", true)], codex: [model("gpt-6.1-sol", true)], gemini: [], local: [] },
    ...patch,
  } as never);
}

beforeEach(() => {
  // The screens are held back in the app (features.ts); their tests turn them on.
  FEATURES.catalogs = true;
  for (const key of Object.keys(calls.api)) delete calls.api[key];
  vi.mocked(api.memberResources).mockResolvedValue(resources);
  vi.mocked(api.prefSet).mockResolvedValue(undefined);
  setup();
});
afterEach(() => {
  cleanup();
  FEATURES.catalogs = false;
});

const entryOf = (catalogId: string) => readCatalogItems(useStore.getState().catalogItems).entries.find((entry) => entry.catalogId === catalogId)!;

describe("Browse", () => {
  it("lists teams with providers, lead, tags, author and version, and what this computer lacks", async () => {
    render(<CatalogBrowse />);
    const card = screen.getByRole("article", { name: "Game Crew" });
    expect(within(card).getByText("Claude Code leads · 2 helpers")).toBeTruthy();
    expect(within(card).getByText("games")).toBeTruthy();
    expect(within(card).getByText("by Example Author · v1.3")).toBeTruthy();
    expect(await within(card).findByText("Uses 1 skill and 1 MCP server you don’t have")).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Install…" })).toBeTruthy();
    expect(screen.getByText(/Refreshed 10 minutes ago/)).toBeTruthy();
    expect(within(screen.getByRole("article", { name: "Ops Analyst" })).getByText("Studio internal")).toBeTruthy();
  });

  it("searches, switches to skills and filters by catalog", () => {
    render(<CatalogBrowse />);
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "ops" } });
    expect(screen.queryByRole("article", { name: "Game Crew" })).toBeNull();
    expect(screen.getByRole("article", { name: "Ops Analyst" })).toBeTruthy();
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: "Team repo · default" }));
    expect(screen.queryByRole("article", { name: "Ops Analyst" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Skills" }));
    expect(screen.getByRole("article", { name: "scene-tools" })).toBeTruthy();
  });

  it("says a team is installed, or offers its update", () => {
    const entry = entryOf("default");
    const installed: TeamPreset = { id: "mine", name: "Game Crew", orchestrator: { provider: "claude" }, combo: { workers: [], nativeSubagents: false }, updatedAt: 1, source: sourceFor(entry, undefined, "x") };
    useStore.setState({ teamPresets: [installed] } as never);
    const { unmount } = render(<CatalogBrowse />);
    expect(within(screen.getByRole("article", { name: "Game Crew" })).getByText("Already installed")).toBeTruthy();
    unmount();
    useStore.setState({ teamPresets: [{ ...installed, source: { ...installed.source!, version: "1.2" } }] } as never);
    render(<CatalogBrowse />);
    expect(within(screen.getByRole("article", { name: "Game Crew" })).getByRole("button", { name: "Update to v1.3…" })).toBeTruthy();
  });

  it("keeps showing a catalog that couldn't refresh, saying so, and opens the sources screen", () => {
    setup({ catalogs: [status("default", "Team repo", { problem: { kind: "network", message: "Could not reach the server.", detail: null } }), status(OTHER, "Studio internal")] });
    render(<CatalogBrowse />);
    expect(screen.getByRole("alert").textContent).toContain("“Team repo” couldn’t refresh: Could not reach the server.");
    expect(screen.getByRole("article", { name: "Game Crew" })).toBeTruthy();
    fireEvent.click(screen.getAllByRole("button", { name: "Catalogs…" })[0]!);
    expect(screen.getByRole("heading", { name: "Catalogs" })).toBeTruthy();
  });
});

describe("the install preview", () => {
  it("installs from the default catalog without asking for trust, mapping members onto this computer", async () => {
    const onInstalled = vi.fn();
    render(<CatalogInstall entry={entryOf("default")} onClose={() => undefined} onInstalled={onInstalled} />);
    const dialog = screen.getByRole("dialog", { name: "Install “Game Crew”" });
    expect(within(dialog).queryByRole("checkbox", { name: /I trust/ })).toBeNull();
    expect(await within(dialog).findByText("You have it. These members get it.")).toBeTruthy();
    expect(within(dialog).getByText("gpt-6-luna isn’t on your Codex plan. It uses the Codex default model.")).toBeTruthy();
    expect(within(dialog).getByText("Author’s note: “From the engine's package manager”")).toBeTruthy();
    expect(within(dialog).getByText(/ThingMaker never installs MCP servers from a catalog/)).toBeTruthy();
    // The first member's instructions are open; the others fold.
    expect(within(dialog).getByText(/Keep changes small/)).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: /Reviewer · 3 words/ }).getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(within(dialog).getByRole("button", { name: "Install team" }));
    await waitFor(() => expect(onInstalled).toHaveBeenCalled());
    const [preset] = useStore.getState().teamPresets;
    expect(preset?.source).toMatchObject({ catalogId: "default", catalogName: "Team repo", entryId: "game-crew", version: "1.3" });
    expect(preset?.source?.contentHash).toBe(teamContentHash(preset!));
    expect(preset?.orchestrator.resources).toEqual({ skills: ["skill:user:playtest"], mcps: [] });
    expect(preset?.combo.workers[0]?.wanted).toEqual({ skills: ["scene-tools"], mcps: ["engine"] });
    expect(preset?.combo).not.toHaveProperty("agentChat");
    expect(preset?.combo.workers[1]).not.toHaveProperty("model");
  });

  it("keeps Install off until the person trusts a catalog they added", async () => {
    render(<CatalogInstall entry={entryOf(OTHER)} onClose={() => undefined} />);
    const install = screen.getByRole("button", { name: "Install team" });
    await screen.findAllByText("You have it. These members get it.");
    expect(install.hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByRole("checkbox", { name: /I trust Studio internal/ }));
    expect(install.hasAttribute("disabled")).toBe(false);
  });

  it("installs a missing skill the catalog carries, then gives it to the member", async () => {
    vi.mocked(api.catalogSkillInstall).mockResolvedValue("skill:thingmaker:scene-tools");
    vi.mocked(api.catalogSkillRead).mockResolvedValue({ name: "scene-tools", skillMd: "# Scene tools\nBuild scenes.", files: ["run.sh"] });
    render(<CatalogInstall entry={entryOf("default")} onClose={() => undefined} />);
    await screen.findByText("You don’t have this skill. This catalog includes it.");
    fireEvent.click(screen.getByRole("button", { name: "Read the skill first" }));
    expect(await screen.findByText(/Build scenes\./)).toBeTruthy();
    fireEvent.click(screen.getByRole("checkbox", { name: "Also install this skill from the catalog" }));
    fireEvent.click(screen.getByRole("button", { name: "Install team" }));
    await waitFor(() => expect(useStore.getState().teamPresets).toHaveLength(1));
    expect(api.catalogSkillInstall).toHaveBeenCalledWith("default", "skills/scene-tools");
    expect(useStore.getState().teamPresets[0]?.combo.workers[0]?.resources?.skills).toEqual(["skill:thingmaker:scene-tools"]);
  });

  it("offers to leave out a helper whose provider is not set up", async () => {
    setup({ providers: [{ provider: "claude", label: "Claude Code", resolved: { program: "claude" } as never, auth: { provider: "claude", loggedIn: true } }] });
    render(<CatalogInstall entry={entryOf("default")} onClose={() => undefined} />);
    const choices = screen.getAllByRole("combobox");
    expect(choices).toHaveLength(2);
    fireEvent.change(choices[1]!, { target: { value: "leaveOut" } });
    await screen.findAllByText("Codex isn’t set up and signed in on this computer");
    fireEvent.click(screen.getByRole("button", { name: "Install team" }));
    await waitFor(() => expect(useStore.getState().teamPresets).toHaveLength(1));
    expect(useStore.getState().teamPresets[0]?.combo.workers.map((worker) => worker.name)).toEqual(["Coder"]);
  });
});

describe("the sources screen", () => {
  it("shows a problem with git's words, and takes a token without keeping it", async () => {
    setup({ catalogs: [status("default", "Team repo"), status(OTHER, "Studio internal", { refreshedAt: null, problem: { kind: "noAccess", message: "You don’t have access to this catalog.", detail: "remote: Repository not found." } })] });
    vi.mocked(api.catalogSources).mockResolvedValue(useStore.getState().catalogs ?? []);
    vi.mocked(api.catalogItems).mockResolvedValue(items());
    render(<CatalogSources onBack={() => undefined} />);
    const card = screen.getByRole("article", { name: "Studio internal" });
    expect(within(card).getByText("No access")).toBeTruthy();
    expect(within(card).getByText("Git said: remote: Repository not found.")).toBeTruthy();
    expect(within(card).getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(within(screen.getByRole("article", { name: "Team repo" })).getByText("Default")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "add an access token" }));
    const field = within(card).getByLabelText("Access token") as HTMLInputElement;
    expect(field.type).toBe("password");
    fireEvent.change(field, { target: { value: "secret-value-123" } });
    await act(async () => {
      fireEvent.click(within(card).getByRole("button", { name: "Save token" }));
    });
    expect(api.catalogTokenSet).toHaveBeenCalledWith(OTHER, "secret-value-123");
    expect(field.value).toBe("");
    expect(JSON.stringify(useStore.getState())).not.toContain("secret-value-123");
    expect(await within(card).findByText("Token saved in your system keychain.")).toBeTruthy();
  });

  it("adds a catalog by owner/name with a branch, and checks what was typed", async () => {
    vi.mocked(api.catalogSourceAdd).mockResolvedValue(status("0123456789ab", "Added one"));
    vi.mocked(api.catalogSources).mockResolvedValue([]);
    vi.mocked(api.catalogItems).mockResolvedValue([]);
    render(<CatalogSources onBack={() => undefined} />);
    const location = screen.getByLabelText("GitHub owner/name, or any git URL");
    fireEvent.change(location, { target: { value: "not a location" } });
    expect(screen.getByText("Type owner/name, or a git URL (https://, ssh:// or git@…).")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add catalog" }).hasAttribute("disabled")).toBe(true);
    fireEvent.change(location, { target: { value: "someone/teams" } });
    fireEvent.change(screen.getByLabelText("Branch (optional)"), { target: { value: "main" } });
    fireEvent.click(screen.getByRole("button", { name: "Add catalog" }));
    expect(await screen.findByText("Added Added one.")).toBeTruthy();
    expect(api.catalogSourceAdd).toHaveBeenCalledWith("someone/teams", "main");
    expect(screen.getByText(/Add only catalogs you trust/)).toBeTruthy();
  });

  it("removes a catalog after a second press", async () => {
    vi.mocked(api.catalogSources).mockResolvedValue([status("default", "Team repo")]);
    vi.mocked(api.catalogItems).mockResolvedValue([]);
    render(<CatalogSources onBack={() => undefined} />);
    const card = screen.getByRole("article", { name: "Studio internal" });
    fireEvent.click(within(card).getByRole("button", { name: "Remove" }));
    fireEvent.click(within(card).getByRole("button", { name: "Remove “Studio internal”" }));
    await waitFor(() => expect(api.catalogSourceRemove).toHaveBeenCalledWith(OTHER));
    await waitFor(() => expect(screen.queryByRole("article", { name: "Studio internal" })).toBeNull());
  });
});

describe("the update dialog", () => {
  function installedOld(edit = false): TeamPreset {
    const old = readCatalogItems([{ catalogId: "default", kind: "team", path: "teams/game-crew.team.json", text: teamText("game-crew", "Game Crew", "1.2") }]).entries[0]!;
    const team = { orchestrator: { provider: "claude" as const, model: "opus", effort: "high" }, combo: { workers: old.team!.combo.workers.map(({ uses: _uses, ...worker }) => (worker.name === "Coder" ? { ...worker, prompt: "Keep changes small." } : worker)), nativeSubagents: false } };
    const preset: TeamPreset = { id: "mine", name: "Game Crew", ...team, updatedAt: 1, source: sourceFor(old, status("default", "Team repo"), teamContentHash(team)) };
    return edit ? { ...preset, combo: { ...preset.combo, workers: preset.combo.workers.map((worker) => ({ ...worker, effort: "low" })) } } : preset;
  }

  it("says what changes, with instructions as a line diff, and replaces an unedited team", async () => {
    useStore.setState({ teamPresets: [installedOld()] } as never);
    render(<CatalogUpdate entry={entryOf("default")} onClose={() => undefined} targetId="mine" />);
    const dialog = screen.getByRole("dialog", { name: "Update “Game Crew” to v1.3" });
    expect(within(dialog).getByText(/You have v1.2/)).toBeTruthy();
    expect(within(dialog).getByText("Coder’s instructions")).toBeTruthy();
    expect(within(dialog).getByText(/\+ Run the tests\./)).toBeTruthy();
    expect(within(dialog).getByText("Now uses the skill playtest")).toBeTruthy();
    expect(within(dialog).queryByRole("radiogroup")).toBeNull();
    await screen.findByRole("button", { name: "Update" }).then((button) => waitFor(() => expect(button.hasAttribute("disabled")).toBe(false)));
    fireEvent.click(within(dialog).getByRole("button", { name: "Update" }));
    await waitFor(() => expect(useStore.getState().teamPresets[0]?.source?.version).toBe("1.3"));
    expect(useStore.getState().teamPresets).toHaveLength(1);
    expect(useStore.getState().teamPresets[0]?.id).toBe("mine");
  });

  it("keeps an edited team and adds the new version beside it by default", async () => {
    useStore.setState({ teamPresets: [installedOld(true)] } as never);
    render(<CatalogUpdate entry={entryOf("default")} onClose={() => undefined} targetId="mine" />);
    const keep = screen.getByRole("radio", { name: /Keep my team and add v1.3 as a new team/ }) as HTMLInputElement;
    expect(keep.checked).toBe(true);
    expect(screen.getByText(/The new one is called “Game Crew \(v1.3\)”/)).toBeTruthy();
    const update = screen.getByRole("button", { name: "Update" });
    await waitFor(() => expect(update.hasAttribute("disabled")).toBe(false));
    fireEvent.click(update);
    await waitFor(() => expect(useStore.getState().teamPresets).toHaveLength(2));
    const names = useStore.getState().teamPresets.map((preset) => [preset.name, preset.source?.version]);
    expect(names).toEqual(expect.arrayContaining([["Game Crew", "1.2"], ["Game Crew (v1.3)", "1.3"]]));
  });

  it("remembers not to remind about this version", async () => {
    useStore.setState({ teamPresets: [installedOld()] } as never);
    const onClose = vi.fn();
    render(<CatalogUpdate entry={entryOf("default")} onClose={onClose} targetId="mine" />);
    fireEvent.click(screen.getByRole("button", { name: "Don’t remind me about v1.3" }));
    expect(onClose).toHaveBeenCalled();
    await waitFor(() => expect(api.prefSet).toHaveBeenCalledWith("catalogDismissedUpdates", { mine: "1.3" }));
    expect(useStore.getState().catalogDismissed).toEqual({ mine: "1.3" });
  });

  it("maps members onto this computer as the install preview does, and leaves out a helper the person chose to", async () => {
    setup({ teamPresets: [installedOld()], providers: [{ provider: "claude", label: "Claude Code", resolved: { program: "claude" } as never, auth: { provider: "claude", loggedIn: true } }] });
    render(<CatalogUpdate entry={entryOf("default")} onClose={() => undefined} targetId="mine" />);
    const members = screen.getByRole("region", { name: "Members on this computer" });
    expect(within(members).getAllByText("Codex isn’t set up and signed in on this computer")).toHaveLength(2);
    const choices = within(members).getAllByRole("combobox");
    expect(choices).toHaveLength(2);
    fireEvent.change(choices[1]!, { target: { value: "leaveOut" } });
    const update = screen.getByRole("button", { name: "Update" });
    await waitFor(() => expect(update.hasAttribute("disabled")).toBe(false));
    fireEvent.click(update);
    await waitFor(() => expect(useStore.getState().teamPresets[0]?.source?.version).toBe("1.3"));
    expect(useStore.getState().teamPresets[0]?.combo.workers.map((worker) => worker.name)).toEqual(["Coder"]);
  });

  it("shows the model fallback per member, and never offers to leave out the lead", async () => {
    setup({ teamPresets: [installedOld()] });
    const { unmount } = render(<CatalogUpdate entry={entryOf("default")} onClose={() => undefined} targetId="mine" />);
    const members = screen.getByRole("region", { name: "Members on this computer" });
    expect(within(members).getByText("gpt-6-luna isn’t on your Codex plan. It uses the Codex default model.")).toBeTruthy();
    unmount();
    setup({ teamPresets: [installedOld()], providers: [{ provider: "codex", label: "Codex", resolved: { program: "codex" } as never, auth: { provider: "codex", loggedIn: true } }] });
    render(<CatalogUpdate entry={entryOf("default")} onClose={() => undefined} targetId="mine" />);
    const lead = screen.getByRole("region", { name: "Members on this computer" });
    expect(within(lead).getByText("Claude Code isn’t set up and signed in on this computer. This team needs it to lead.")).toBeTruthy();
    expect(within(lead).queryAllByRole("combobox")).toHaveLength(0);
  });
});

describe("Export for a catalog for a saved helper", () => {
  it("opens from the helper presets, checks the helper and saves <id>.helper.json for helpers/", async () => {
    const helper = { id: "h1", name: "Luna Artist", worker: { name: "Luna Artist", provider: "codex" as const, model: "gpt-6-luna", capabilities: ["image"], note: "Images only", prompt: "Mail drafts to someone@example.com first.", resources: { skills: ["skill:user:playtest"], mcps: [] } }, updatedAt: 1 };
    const loadHelperPresets = useStore.getState().loadHelperPresets;
    useStore.setState({ helperPresets: [helper], loadHelperPresets: vi.fn(async () => undefined), quotas: {} } as never);
    vi.mocked(api.saveTextFile).mockResolvedValue("/tmp/luna-artist.helper.json");
    const { TeamChart } = await import("./components/TeamChart");
    try {
      render(<TeamChart combo={{ workers: [], nativeSubagents: false }} onChange={() => undefined} orchestrator={{ provider: "claude" }} />);
      fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
      fireEvent.click(screen.getByRole("button", { name: "Export the helper preset “Luna Artist” for a catalog" }));
      const dialog = screen.getByRole("dialog", { name: "Export “Luna Artist” for a catalog" });
      expect(within(dialog).getByRole("heading", { name: "About this helper" })).toBeTruthy();
      expect(await within(dialog).findByText("playtest")).toBeTruthy();
      expect(within(dialog).getByText("Luna Artist’s instructions contains an email address")).toBeTruthy();
      expect(within(dialog).getByText("Then add helpers/luna-artist.helper.json to the catalog in a pull request.")).toBeTruthy();
      const save = within(dialog).getByRole("button", { name: "Save catalog file…" });
      expect(save.hasAttribute("disabled")).toBe(true);
      fireEvent.click(within(dialog).getByRole("button", { name: "Keep it" }));
      fireEvent.change(within(dialog).getByLabelText("Where to get it"), { target: { value: "Bundled with the engine" } });
      fireEvent.change(within(dialog).getByLabelText("Version"), { target: { value: "2.0" } });
      fireEvent.click(save);
      await waitFor(() => expect(api.saveTextFile).toHaveBeenCalled());
      const [name, content] = vi.mocked(api.saveTextFile).mock.calls[0] as [string, string];
      expect(name).toBe("luna-artist.helper.json");
      const file = JSON.parse(content);
      expect(Object.keys(file)).toEqual(["format", "version", "helpers"]);
      expect(file.helpers).toHaveLength(1);
      expect(file.helpers[0]).toMatchObject({ name: "Luna Artist", model: "gpt-6-luna", uses: { skills: ["playtest"], mcps: [] }, catalog: { id: "luna-artist", version: "2.0" }, requires: [{ kind: "skill", name: "playtest", hint: "Bundled with the engine" }] });
      expect(content).not.toContain('"resources"');
      expect(await within(dialog).findByText("Saved /tmp/luna-artist.helper.json. Then add helpers/luna-artist.helper.json to the catalog in a pull request.")).toBeTruthy();
    } finally {
      useStore.setState({ loadHelperPresets } as never);
    }
  });
});

describe("Export for a catalog", () => {
  const preset = (): TeamPreset => ({
    id: "p1",
    name: "Balanced Main",
    orchestrator: { provider: "claude", model: "opus", resources: { skills: ["skill:user:playtest"], mcps: [] } },
    combo: {
      workers: [
        { name: "Coder", provider: "codex", capabilities: [], prompt: "Keep generated assets in /Users/someone/Projects/game/Art please." },
        { name: "Artist", provider: "codex", capabilities: [], note: "Send exports to someone@example.com" },
      ],
      nativeSubagents: false,
    },
    updatedAt: 1,
  });

  it("flags private details, and saves the catalog file once each is kept or edited", async () => {
    vi.mocked(api.saveTextFile).mockResolvedValue("/tmp/balanced-main.team.json");
    render(<CatalogExport onClose={() => undefined} preset={preset()} />);
    const dialog = screen.getByRole("dialog", { name: "Export “Balanced Main” for a catalog" });
    expect(await within(dialog).findByText("playtest")).toBeTruthy();
    expect(within(dialog).getByText("Coder’s instructions mentions a folder on this computer")).toBeTruthy();
    expect(within(dialog).getByText("Artist’s note contains an email address")).toBeTruthy();
    const save = within(dialog).getByRole("button", { name: "Save catalog file…" });
    expect(save.hasAttribute("disabled")).toBe(true);
    expect(within(dialog).getByText("Then add teams/balanced-main.team.json to the catalog in a pull request.")).toBeTruthy();

    // Edit opens the text; taking the folder out clears the finding.
    fireEvent.click(within(dialog).getAllByRole("button", { name: "Edit" })[0]!);
    const text = within(dialog).getByLabelText("Coder’s instructions");
    fireEvent.change(text, { target: { value: "Keep generated assets in the project's Art folder." } });
    expect(within(dialog).queryByText("Coder’s instructions mentions a folder on this computer")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep it" }));
    expect(save.hasAttribute("disabled")).toBe(false);

    fireEvent.change(within(dialog).getByLabelText("Description"), { target: { value: "Opus leads." } });
    fireEvent.change(within(dialog).getByLabelText("Tags"), { target: { value: "general, ui" } });
    fireEvent.change(within(dialog).getByLabelText("Where to get it"), { target: { value: "Bundled with the engine" } });
    fireEvent.click(save);
    await waitFor(() => expect(api.saveTextFile).toHaveBeenCalled());
    const [name, content] = vi.mocked(api.saveTextFile).mock.calls[0] as [string, string];
    expect(name).toBe("balanced-main.team.json");
    const file = JSON.parse(content);
    expect(file.version).toBe(3);
    expect(file.teams[0].catalog).toEqual({ id: "balanced-main", version: "1.0", description: "Opus leads.", tags: ["general", "ui"] });
    expect(file.teams[0].requires).toEqual([{ kind: "skill", name: "playtest", hint: "Bundled with the engine" }]);
    expect(file.teams[0].combo.workers[0].prompt).toBe("Keep generated assets in the project's Art folder.");
    expect(content).not.toContain('"resources"');
    // The team itself is left as it was.
    expect(useStore.getState().teamPresets).toEqual([]);
  });

  it("refuses a version that is not a number", async () => {
    render(<CatalogExport onClose={() => undefined} preset={{ ...preset(), combo: { workers: [], nativeSubagents: false } }} />);
    await screen.findByText("playtest");
    fireEvent.change(screen.getByLabelText("Version"), { target: { value: "first" } });
    expect(screen.getByText("A version is numbers with dots, such as 1.0 or 2.1.3.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Save catalog file…" }).hasAttribute("disabled")).toBe(true);
  });
});

describe("the Teams page", () => {
  it("has My teams and Browse, offers an update and Export for a catalog", async () => {
    const entry = entryOf("default");
    const team: TeamPreset = { id: "mine", name: "Game Crew", orchestrator: { provider: "claude" }, combo: { workers: [], nativeSubagents: false }, updatedAt: 1, source: { ...sourceFor(entry, undefined, ""), version: "1.0" } };
    vi.mocked(api.prefGet).mockImplementation(async (key: string) => (key === "teamPresets" ? [team] : undefined) as never);
    render(<TeamsView />);
    expect(await screen.findByRole("tab", { name: /My teams/ })).toBeTruthy();
    expect(await screen.findByText("Update available")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Update to v1.3…" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Export for a catalog…" })).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "Browse" }));
    expect(screen.getByRole("article", { name: "Ops Analyst" })).toBeTruthy();
  });

  it("shows none of it while catalogs are held back, and fetches no catalog", async () => {
    FEATURES.catalogs = false;
    useStore.setState({ catalogs: null });
    const entry = entryOf("default");
    const team: TeamPreset = { id: "mine", name: "Game Crew", orchestrator: { provider: "claude" }, combo: { workers: [], nativeSubagents: false }, updatedAt: 1, source: { ...sourceFor(entry, undefined, ""), version: "1.0" } };
    vi.mocked(api.prefGet).mockImplementation(async (key: string) => (key === "teamPresets" ? [team] : undefined) as never);
    render(<TeamsView />);
    expect(await screen.findByRole("button", { name: "Duplicate" })).toBeTruthy();
    expect(screen.queryByRole("tab", { name: /My teams/ })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Browse" })).toBeNull();
    expect(screen.queryByText("Update available")).toBeNull();
    expect(screen.queryByText(/^From /)).toBeNull();
    expect(screen.queryByRole("button", { name: "Export for a catalog…" })).toBeNull();
    expect(screen.queryByRole("button", { name: /for a catalog/ })).toBeNull();
    expect(api.catalogSources).not.toHaveBeenCalled();
    expect(api.catalogItems).not.toHaveBeenCalled();
  });
});

describe("resources arriving later", () => {
  it("joins a waiting member, and an unedited team still reads as unedited", async () => {
    const team = { orchestrator: { provider: "codex" as const, resources: { skills: [], mcps: [] }, wanted: { skills: ["private-notes"], mcps: [] } }, combo: { workers: [], nativeSubagents: false } };
    useStore.setState({ teamPresets: [{ id: "t", name: "T", ...team, updatedAt: 1, source: { catalogId: "default", catalogName: "Team repo", entryId: "t", version: "1", contentHash: teamContentHash(team) } }] } as never);
    await useStore.getState().attachWantedResources({ codex: resources });
    const [after] = useStore.getState().teamPresets;
    expect(after?.orchestrator.resources?.skills).toEqual(["skill:user:private"]);
    expect(after?.orchestrator).not.toHaveProperty("wanted");
    expect(after?.source?.contentHash).toBe(teamContentHash(after!));
  });
});
