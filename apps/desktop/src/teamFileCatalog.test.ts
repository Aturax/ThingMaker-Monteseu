/**
 * Team file version 3, the catalog file: what Export for a catalog writes
 * reads back as the same team, names resources and never carries ids, and a
 * file that needs a newer ThingMaker is refused. Versions 1 and 2 still read.
 */
import { describe, expect, it } from "vitest";
import type { MemberResourceCatalog, TeamPreset } from "@thingmaker/contracts";
import { compareVersions, exportForCatalog, exportHelperForCatalog, exportTeams, helperContentHash, importedPresets, readTeamsFile, teamContentHash, CATALOG_TEAMS_VERSION, TEAMS_FORMAT, type ResourceNameLookup } from "./teamFile";

const resources: MemberResourceCatalog = {
  entries: [
    { id: "skill:user:scene-tools", kind: "skill", name: "scene-tools", description: "", group: "user", available: true, problem: null },
    { id: "skill:user:playtest", kind: "skill", name: "playtest", description: "", group: "user", available: true, problem: null },
    { id: "mcp:user:engine", kind: "mcp", name: "engine-mcp", description: "", group: "user", available: true, problem: null },
  ],
  notes: [],
  problem: null,
};
const lookup: ResourceNameLookup = (member) => (member.provider === "claude" || member.provider === "codex" ? resources : undefined);

const team = (): TeamPreset => ({
  id: "preset-1",
  name: "Game Crew",
  orchestrator: { provider: "claude", model: "opus", effort: "xhigh", resources: { skills: ["skill:user:playtest"], mcps: [] } },
  combo: {
    workers: [
      { name: "Coder", provider: "codex", model: "gpt-6.1-sol", effort: "high", capabilities: ["code"], note: "Writes the code", prompt: "Keep changes small.", resources: { skills: ["skill:user:scene-tools", "skill:user:gone"], mcps: ["mcp:user:engine"] } },
      { name: "Local", provider: "local", model: "@agent/some-model:8b", capabilities: ["review"] },
    ],
    nativeSubagents: true,
    agentChat: "all",
  },
  updatedAt: 1,
});

const meta = { id: "game-crew", version: "1.3", description: "A crew for games", author: "Example Author", tags: ["games", " engine "], hints: { "mcp:engine-mcp": "The engine's own MCP package" } };

describe("exporting a team for a catalog", () => {
  it("writes version 3 with catalog details, requirements by name and members' uses, never resources", () => {
    const out = exportForCatalog(team(), meta, lookup);
    const file = JSON.parse(out.text);
    expect(out.fileName).toBe("game-crew.team.json");
    expect(file).toMatchObject({ format: TEAMS_FORMAT, version: CATALOG_TEAMS_VERSION });
    expect(Object.keys(file)).toEqual(["format", "version", "teams"]);
    const [entry] = file.teams;
    expect(entry.catalog).toEqual({ id: "game-crew", version: "1.3", description: "A crew for games", author: "Example Author", tags: ["games", "engine"] });
    expect(entry.requires).toEqual([
      { kind: "mcp", name: "engine-mcp", hint: "The engine's own MCP package" },
      { kind: "skill", name: "playtest" },
      { kind: "skill", name: "scene-tools" },
    ]);
    expect(entry.orchestrator.uses).toEqual({ skills: ["playtest"], mcps: [] });
    expect(entry.combo.workers[0].uses).toEqual({ skills: ["scene-tools"], mcps: ["engine-mcp"] });
    expect(out.text).not.toContain('"resources"');
    expect(out.text).not.toContain("skill:user");
    // Agent chat is the installer's default; a local model's name stays here.
    expect(entry.combo).not.toHaveProperty("agentChat");
    expect(entry.combo.workers[1]).not.toHaveProperty("model");
    expect(out.unnamed).toEqual(["skill:user:gone"]);
    expect(out.uses.find((use) => use.name === "playtest")?.members).toEqual(["Lead"]);
  });

  it("reads back as the same team, with uses kept and resources ignored", () => {
    const text = exportForCatalog(team(), meta, lookup).text;
    const withIds = JSON.parse(text);
    withIds.teams[0].combo.workers[0].resources = { skills: ["skill:user:x"], mcps: [] };
    const [entry] = readTeamsFile(JSON.stringify(withIds)).teams;
    expect(entry?.catalog?.id).toBe("game-crew");
    expect(entry?.requires).toHaveLength(3);
    expect(entry?.combo.workers[0]).toMatchObject({ name: "Coder", model: "gpt-6.1-sol", prompt: "Keep changes small.", uses: { skills: ["scene-tools"], mcps: ["engine-mcp"] } });
    expect(entry?.combo.workers[0]).not.toHaveProperty("resources");
    expect(entry?.combo.nativeSubagents).toBe(true);
  });

  it("writes a helper file with exactly one helper and no teams", () => {
    const helper = { id: "h", name: "Artist", worker: { name: "Artist", provider: "codex" as const, model: "gpt-6-luna", capabilities: ["image"], resources: { skills: [], mcps: ["mcp:user:engine"] } }, updatedAt: 1 };
    const out = exportHelperForCatalog(helper, { id: "artist", version: "2.0" }, lookup);
    const file = JSON.parse(out.text);
    expect(Object.keys(file)).toEqual(["format", "version", "helpers"]);
    expect(file.helpers).toHaveLength(1);
    expect(file.helpers[0]).toMatchObject({ name: "Artist", uses: { skills: [], mcps: ["engine-mcp"] }, catalog: { id: "artist", version: "2.0" }, requires: [{ kind: "mcp", name: "engine-mcp" }] });
    expect(out.fileName).toBe("artist.helper.json");
    const read = readTeamsFile(out.text);
    expect(read.teams).toEqual([]);
    expect(read.helpers[0]?.uses).toEqual({ skills: [], mcps: ["engine-mcp"] });
  });

  it("reads the catalog shape the default catalog uses", () => {
    const text = JSON.stringify({
      format: "thingmaker.teams",
      version: 3,
      teams: [
        {
          name: "Reviewers",
          catalog: { id: "reviewers", version: "1.0.0", description: "Three reviewers", author: "someone", tags: ["review"], minAppVersion: "2.0.0" },
          orchestrator: { provider: "claude", model: "opus", uses: { skills: ["review-kit"], mcps: [] } },
          combo: { workers: [{ name: "a", provider: "codex", capabilities: ["review"], uses: { skills: [], mcps: ["tracker"] } }], nativeSubagents: false },
          requires: [{ kind: "skill", name: "review-kit", hint: "In the catalog" }, { kind: "mcp", name: "tracker" }],
        },
      ],
    });
    const [entry] = readTeamsFile(text, "2.0.1").teams;
    expect(entry?.catalog).toEqual({ id: "reviewers", version: "1.0.0", description: "Three reviewers", author: "someone", tags: ["review"], minAppVersion: "2.0.0" });
    expect(entry?.requires).toEqual([{ kind: "skill", name: "review-kit", hint: "In the catalog" }, { kind: "mcp", name: "tracker" }]);
    expect(entry?.orchestrator.uses).toEqual({ skills: ["review-kit"], mcps: [] });
  });

  it("refuses a file that needs a newer ThingMaker, saying which", () => {
    const file = JSON.parse(exportForCatalog(team(), { ...meta, minAppVersion: "9.1" }, lookup).text);
    expect(() => readTeamsFile(JSON.stringify(file), "2.0.1")).toThrow("“Game Crew” needs ThingMaker 9.1 or newer. Update ThingMaker to use it.");
    expect(readTeamsFile(JSON.stringify(file), "9.1.0").teams).toHaveLength(1);
  });

  it("refuses catalog details it cannot use", () => {
    const file = JSON.parse(exportForCatalog(team(), meta, lookup).text);
    file.teams[0].catalog.id = "Not A Slug";
    expect(() => readTeamsFile(JSON.stringify(file))).toThrow("catalog id must be lowercase");
    file.teams[0].catalog.id = "ok";
    file.teams[0].catalog.version = "latest";
    expect(() => readTeamsFile(JSON.stringify(file))).toThrow("catalog version must be a version number");
    file.teams[0].catalog.version = "1";
    file.teams[0].requires = [{ kind: "plugin", name: "x" }];
    expect(() => readTeamsFile(JSON.stringify(file))).toThrow("each requirement needs a kind");
  });

  it("still reads version 1 and 2 files, and plain Export is unchanged", () => {
    const plain = team();
    const two = JSON.parse(exportTeams([plain]));
    expect(two.version).toBe(2);
    expect(two.teams[0].combo.workers[0].resources.skills).toContain("skill:user:scene-tools");
    expect(readTeamsFile(JSON.stringify(two)).teams[0]?.combo.workers[0]?.resources?.mcps).toEqual(["mcp:user:engine"]);
    const one = { format: TEAMS_FORMAT, version: 1, teams: [{ name: "Old", orchestrator: { provider: "codex" }, combo: { workers: [] } }] };
    expect(readTeamsFile(JSON.stringify(one)).teams[0]?.name).toBe("Old");
  });

  it("keeps a Gemini worker's selection of nothing apart from inheriting", () => {
    const crew = team();
    crew.combo.workers = [{ name: "None", provider: "gemini", capabilities: [], resources: { skills: [], mcps: [] } }, { name: "All", provider: "gemini", capabilities: [] }];
    const [preset] = importedPresets(readTeamsFile(exportForCatalog(crew, meta, lookup).text).teams, []);
    expect(preset?.combo.workers[0]?.resources).toEqual({ skills: [], mcps: [] });
    expect(preset?.combo.workers[1]).not.toHaveProperty("resources");
  });

  it("imports a catalog file's members waiting for what they use, with an empty selection", () => {
    const [preset] = importedPresets(readTeamsFile(exportForCatalog(team(), meta, lookup).text).teams, []);
    expect(preset?.orchestrator).toMatchObject({ resources: { skills: [], mcps: [] }, wanted: { skills: ["playtest"], mcps: [] } });
    expect(preset?.orchestrator).not.toHaveProperty("uses");
    expect(preset?.combo.workers[1]).not.toHaveProperty("wanted");
  });
});

describe("versions", () => {
  it("compares numerically, part by part", () => {
    expect(compareVersions("1.10", "1.9")).toBeGreaterThan(0);
    expect(compareVersions("1.3", "1.3.0")).toBe(0);
    expect(compareVersions("v2.0.1", "2.0.0")).toBeGreaterThan(0);
    expect(compareVersions("1.0.0-beta", "1.0.0")).toBeLessThan(0);
    expect(compareVersions("1.0.0+build.5", "1.0.0")).toBe(0);
    expect(compareVersions("0.9", "1")).toBeLessThan(0);
  });
});

describe("content hashes", () => {
  it("is stable across key order, and ignores name, id, source, wanted and updatedAt", () => {
    const base = team();
    const hash = teamContentHash(base);
    expect(hash).toMatch(/^[0-9a-f]{16}$/);
    const shuffled = JSON.parse(JSON.stringify({ combo: base.combo, orchestrator: { effort: "xhigh", model: "opus", provider: "claude", resources: base.orchestrator.resources } }));
    expect(teamContentHash(shuffled)).toBe(hash);
    const same = { ...base, id: "other", name: "Renamed", updatedAt: 99, source: { catalogId: "default", catalogName: "X", entryId: "x", version: "1", contentHash: "abc" }, orchestrator: { ...base.orchestrator, wanted: { skills: ["later"], mcps: [] } } };
    expect(teamContentHash(same)).toBe(hash);
    expect(teamContentHash({ ...base, combo: { ...base.combo, agentChat: "cloud" } })).toBe(teamContentHash({ ...base, combo: { ...base.combo, agentChat: undefined as never } }));
  });

  it("changes when the team does", () => {
    const base = team();
    const hash = teamContentHash(base);
    const edited = team();
    edited.combo.workers[0]!.effort = "low";
    expect(teamContentHash(edited)).not.toBe(hash);
    const prompt = team();
    prompt.combo.workers[0]!.prompt = "Keep changes tiny.";
    expect(teamContentHash(prompt)).not.toBe(hash);
    expect(helperContentHash({ name: "a", provider: "codex", capabilities: [] })).toBe(helperContentHash({ name: "b", provider: "codex", capabilities: [] }));
  });
});
