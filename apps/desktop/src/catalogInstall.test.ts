/**
 * Installing from a catalog: names found here become ids, missing ones wait
 * in `wanted`, a model the account lacks falls back to the default, a
 * provider that is not set up is kept or its helper left out, and resources
 * that arrive later join the members that waited for them.
 */
import { describe, expect, it } from "vitest";
import type { CatalogItem, MemberResourceCatalog, ProviderModel } from "@thingmaker/contracts";
import { attachWanted, attachWantedToTeam, harnessesFor, loadResourceCatalogs, memberIssue, missingCount, planInstall, resolveHelperInstall, resolveInstall, waitsForResources, type InstallContext } from "./catalogInstall";
import type { TeamFileEntry } from "./teamFile";

const entry = (id: string, kind: "skill" | "mcp", name: string, available = true) => ({ id, kind, name, description: "", group: "user", available, problem: null });
const claudeResources: MemberResourceCatalog = { entries: [entry("skill:user:playtest", "skill", "playtest"), entry("skill:user:broken", "skill", "broken", false)], notes: [], problem: null };
const codexResources: MemberResourceCatalog = { entries: [entry("skill:codex:playtest", "skill", "Playtest"), entry("mcp:user:tracker", "mcp", "tracker")], notes: [], problem: null };
const model = (id: string, isDefault = false, efforts = ["low", "high"]): ProviderModel => ({ id, name: id.toUpperCase(), needsCredits: false, efforts, inputImage: false, isDefault });
const items: CatalogItem[] = [{ catalogId: "team-repo", kind: "skill", path: "skills/scene-tools", skill: { name: "scene-tools", description: "Scenes", files: 3, bytes: 900 } }];

const ctx = (patch: Partial<InstallContext> = {}): InstallContext => ({
  resourceCatalogs: { claude: claudeResources, codex: codexResources },
  providerModels: { claude: [model("opus", true, ["low", "high", "xhigh"])], codex: [model("gpt-6.1-sol", true, ["high"]), model("gpt-6.1-terra")] },
  usable: ["claude", "codex"],
  catalogItems: items,
  ...patch,
});

const crew = (): TeamFileEntry => ({
  name: "Crew",
  catalog: { id: "crew", version: "1.0" },
  requires: [{ kind: "mcp", name: "engine", hint: "From the engine's package manager" }],
  orchestrator: { provider: "claude", model: "opus", effort: "xhigh", uses: { skills: ["playtest"], mcps: [] } },
  combo: {
    workers: [
      { name: "Coder", provider: "codex", model: "gpt-6.1-sol", effort: "high", capabilities: ["code"], uses: { skills: ["playtest", "scene-tools"], mcps: ["tracker", "engine"] } },
      { name: "Reviewer", provider: "codex", model: "gpt-6-luna", effort: "xhigh", capabilities: ["review"] },
      { name: "Artist", provider: "gemini", model: "gemini-4", capabilities: ["image"], uses: { skills: ["sprites"], mcps: [] } },
    ],
    nativeSubagents: false,
    agentChat: "all",
  },
});

describe("planning an install", () => {
  it("says which resources are here, missing, or in the catalog, with the author's hint", () => {
    const rows = planInstall(crew(), ctx()).resources;
    const row = (name: string) => rows.find((entry) => entry.name === name);
    expect(row("playtest")).toMatchObject({ status: "available", members: ["Lead", "Coder"] });
    expect(row("scene-tools")).toMatchObject({ status: "inCatalog", skillPath: "skills/scene-tools", members: ["Coder"] });
    expect(row("tracker")).toMatchObject({ status: "available" });
    expect(row("engine")).toMatchObject({ status: "missing", kind: "mcp", hint: "From the engine's package manager" });
    expect(row("sprites")).toMatchObject({ status: "missing", members: ["Artist"] });
    expect(missingCount(crew(), ctx())).toEqual({ skills: 2, mcps: 1 });
    // Gemini takes a selection as a worker, never to lead.
    const led: TeamFileEntry = { ...crew(), orchestrator: { provider: "gemini", uses: { skills: ["sprites"], mcps: [] } }, combo: { workers: [], nativeSubagents: false } };
    expect(planInstall(led, ctx()).resources.find((entry) => entry.name === "sprites")).toMatchObject({ status: "unsupported" });
    expect(resolveInstall(led, ctx()).orchestrator).not.toHaveProperty("resources");
  });

  it("falls back to the default model for one the account lacks, and flags a provider that is not set up", () => {
    const plan = planInstall(crew(), ctx());
    expect(plan.members.map((member) => member.status)).toEqual(["ok", "ok", "modelFallback", "providerMissing"]);
    const reviewer = plan.members[2]!;
    expect(reviewer).not.toHaveProperty("model");
    // xhigh is not an effort the default model has.
    expect(reviewer).not.toHaveProperty("effort");
    expect(memberIssue(reviewer, ctx().providerModels.codex)).toBe("gpt-6-luna isn’t on your Codex plan. It uses the Codex default model.");
    expect(memberIssue(plan.members[3]!, undefined)).toBe("Gemini isn’t set up and signed in on this computer");
    const lead = planInstall(crew(), ctx({ usable: ["codex"] })).members[0]!;
    expect(memberIssue(lead, undefined)).toContain("This team needs it to lead.");
  });
});

describe("resolving an install", () => {
  it("puts ids of what is here in resources, and names of what is not in wanted", () => {
    const team = resolveInstall(crew(), ctx());
    expect(team.orchestrator).toEqual({ provider: "claude", model: "opus", effort: "xhigh", resources: { skills: ["skill:user:playtest"], mcps: [] } });
    const coder = team.combo.workers[0]!;
    expect(coder.resources).toEqual({ skills: ["skill:codex:playtest"], mcps: ["mcp:user:tracker"] });
    expect(coder.wanted).toEqual({ skills: ["scene-tools"], mcps: ["engine"] });
    expect(coder).not.toHaveProperty("uses");
    // A member without uses inherits, as before.
    expect(team.combo.workers[1]).not.toHaveProperty("resources");
    expect(team.combo.workers[1]).not.toHaveProperty("model");
    // A Gemini worker gets none but what is named, like the others.
    expect(team.combo.workers[2]).toMatchObject({ provider: "gemini", model: "gemini-4", wanted: { skills: ["sprites"], mcps: [] } });
    expect(team.combo.workers[2]?.resources).toEqual({ skills: [], mcps: [] });
  });

  it("starts agent chat at the default", () => {
    expect(resolveInstall(crew(), ctx()).combo).not.toHaveProperty("agentChat");
  });

  it("leaves out helpers the person chose to leave out", () => {
    const team = resolveInstall(crew(), ctx(), new Set([2]));
    expect(team.combo.workers.map((worker) => worker.name)).toEqual(["Coder", "Reviewer"]);
  });

  it("uses a skill just installed from the catalog", () => {
    const team = resolveInstall(crew(), ctx({ installedSkills: { "scene-tools": "skill:thingmaker:scene-tools" } }));
    expect(team.combo.workers[0]?.resources?.skills).toContain("skill:thingmaker:scene-tools");
    expect(team.combo.workers[0]?.wanted).toEqual({ skills: [], mcps: ["engine"] });
  });

  it("gives a local member without a model the first local agent here", () => {
    const helper = resolveHelperInstall({ name: "Local", provider: "local", capabilities: [], uses: { skills: ["playtest"], mcps: [] } }, ctx({ usable: ["local"], providerModels: { local: [model("@chat/tiny"), model("@agent/coder:7b")] }, resourceCatalogs: { "local:claude": claudeResources } }));
    expect(helper).toMatchObject({ model: "@agent/coder:7b", resources: { skills: ["skill:user:playtest"], mcps: [] } });
  });
});

describe("resources that arrive later", () => {
  it("moves a wanted name into resources once it appears, and leaves the rest waiting", () => {
    const coder = resolveInstall(crew(), ctx()).combo.workers[0]!;
    expect(attachWanted(coder, { codex: codexResources })).toBe(coder);
    const later = { codex: { ...codexResources, entries: [...codexResources.entries, entry("skill:thingmaker:scene-tools", "skill", "scene-tools")] } };
    const attached = attachWanted(coder, later);
    expect(attached.resources?.skills).toEqual(["skill:codex:playtest", "skill:thingmaker:scene-tools"]);
    expect(attached.wanted).toEqual({ skills: [], mcps: ["engine"] });
    const all = attachWanted(attached, { codex: { ...later.codex, entries: [...later.codex.entries, entry("mcp:user:engine", "mcp", "engine")] } });
    expect(all).not.toHaveProperty("wanted");
    expect(all.resources?.mcps).toEqual(["mcp:user:tracker", "mcp:user:engine"]);
  });

  it("works across a team, returning the same team when nothing changed", () => {
    const team = { ...resolveInstall(crew(), ctx()), name: "Crew" };
    expect(waitsForResources(team)).toBe(true);
    expect(attachWantedToTeam(team, {})).toBe(team);
    const next = attachWantedToTeam(team, { codex: { ...codexResources, entries: [...codexResources.entries, entry("mcp:x:engine", "mcp", "engine")] } });
    expect(next).not.toBe(team);
    expect(next.combo.workers[0]?.wanted).toEqual({ skills: ["scene-tools"], mcps: [] });
    expect(next.combo.workers[2]).toBe(team.combo.workers[2]);
    // A Gemini worker's names attach from its own catalog.
    const drawn = attachWantedToTeam(team, { gemini: { ...codexResources, entries: [entry("skill:user:sprites", "skill", "sprites")] } });
    expect(drawn.combo.workers[2]).toMatchObject({ resources: { skills: ["skill:user:sprites"], mcps: [] } });
    expect(drawn.combo.workers[2]).not.toHaveProperty("wanted");
  });

  it("loads the catalogs a team needs, skipping one that fails", async () => {
    expect(harnessesFor(crew().combo.workers)).toEqual(["codex", "gemini"]);
    const loaded = await loadResourceCatalogs(["claude", "codex", "local:codex"], async (_workspace, provider, local) => {
      if (provider === "claude") throw new Error("no");
      return { entries: [], notes: [local ? "local" : provider], problem: null };
    });
    expect(Object.keys(loaded).sort()).toEqual(["codex", "local:codex"]);
    expect(loaded["local:codex"]?.notes).toEqual(["local"]);
  });
});
