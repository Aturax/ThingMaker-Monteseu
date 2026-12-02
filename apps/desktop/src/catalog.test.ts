/**
 * What catalogs offer, against the teams here: reading their files, telling
 * an update from what is installed, noticing a team the person edited, what
 * an update changes, and the privacy check before sharing.
 */
import { describe, expect, it } from "vitest";
import type { CatalogItem, TeamPreset } from "@thingmaker/contracts";
import { helperUpdates, installedFrom, isEdited, lineDiff, newerEntry, readCatalogItems, sourceFor, teamChanges, teamUpdates } from "./catalog";
import { findingId, privacyFindings } from "./catalogPrivacy";
import { teamContentHash, type TeamFileEntry } from "./teamFile";

const file = (id: string, version: string, patch: Partial<TeamFileEntry> = {}) =>
  JSON.stringify({ format: "thingmaker.teams", version: 3, teams: [{ name: "Reviewers", catalog: { id, version }, orchestrator: { provider: "claude", model: "opus" }, combo: { workers: [{ name: "a", provider: "codex", model: "gpt-6-luna", capabilities: [], prompt: "Read it.\nReport." }], nativeSubagents: false }, ...patch }] });
const item = (catalogId: string, path: string, text: string): CatalogItem => ({ catalogId, kind: "team", path, text });

const status = { name: "Team repo", source: { id: "default", location: "owner/teams", isDefault: true, hasToken: false } };

function installed(text: string, catalogId = "default"): TeamPreset {
  const { entries } = readCatalogItems([item(catalogId, "teams/reviewers.team.json", text)]);
  const entry = entries[0]!;
  const team = { orchestrator: { provider: entry.team!.orchestrator.provider, model: "opus" }, combo: { workers: entry.team!.combo.workers.map(({ uses: _uses, ...worker }) => worker), nativeSubagents: false } };
  return { id: "mine", name: "Reviewers", ...team, updatedAt: 1, source: sourceFor(entry, status, teamContentHash(team)) };
}

describe("reading a catalog", () => {
  it("reads teams and helpers, and keeps the files it cannot read apart", () => {
    const helper = JSON.stringify({ format: "thingmaker.teams", version: 3, helpers: [{ name: "Artist", provider: "codex", capabilities: [], catalog: { id: "artist", version: "2" } }] });
    const { entries, problems } = readCatalogItems([
      item("default", "teams/reviewers.team.json", file("reviewers", "1.2")),
      { catalogId: "default", kind: "helper", path: "helpers/artist.helper.json", text: helper },
      item("default", "teams/broken.team.json", "{ nope"),
      { catalogId: "default", kind: "skill", path: "skills/x", skill: { name: "x", description: "", files: 1, bytes: 1 } },
    ]);
    expect(entries.map((entry) => [entry.kind, entry.id, entry.version])).toEqual([["team", "reviewers", "1.2"], ["helper", "artist", "2"]]);
    expect(problems).toEqual([{ catalogId: "default", path: "teams/broken.team.json", message: "That file is not JSON." }]);
  });
});

describe("updates and edits", () => {
  it("offers a newer version from the same catalog and entry, compared by number", () => {
    const mine = installed(file("reviewers", "1.9"));
    const { entries } = readCatalogItems([
      item("default", "teams/reviewers.team.json", file("reviewers", "1.10")),
      item("other1234abcd", "teams/reviewers.team.json", file("reviewers", "5.0")),
      item("default", "teams/other.team.json", file("other", "9.0")),
    ]);
    expect(newerEntry(mine.source, entries, "team")?.version).toBe("1.10");
    expect(teamUpdates([mine], entries).get("mine")?.version).toBe("1.10");
    expect(installedFrom([mine], entries[0]!)).toBe(mine);
    expect(installedFrom([mine], entries[1]!)).toBeUndefined();
    const same = readCatalogItems([item("default", "teams/reviewers.team.json", file("reviewers", "1.9.0"))]).entries;
    expect(teamUpdates([mine], same).size).toBe(0);
  });

  it("stays quiet about a version the person dismissed, but not the next one", () => {
    const mine = installed(file("reviewers", "1.0"));
    const v11 = readCatalogItems([item("default", "teams/reviewers.team.json", file("reviewers", "1.1"))]).entries;
    expect(teamUpdates([mine], v11, { mine: "1.1" }).size).toBe(0);
    const v12 = readCatalogItems([item("default", "teams/reviewers.team.json", file("reviewers", "1.2"))]).entries;
    expect(teamUpdates([mine], v12, { mine: "1.1" }).size).toBe(1);
    expect(helperUpdates([], v12).size).toBe(0);
  });

  it("tells a team the person edited from one as installed", () => {
    const mine = installed(file("reviewers", "1.0"));
    expect(isEdited(mine)).toBe(false);
    expect(isEdited({ ...mine, name: "Renamed" } as TeamPreset)).toBe(false);
    expect(isEdited({ ...mine, combo: { ...mine.combo, workers: [{ ...mine.combo.workers[0]!, effort: "low" }] } })).toBe(true);
    expect(isEdited({ ...mine, source: undefined as never })).toBe(false);
  });
});

describe("what an update changes", () => {
  it("lists helpers added and removed, model, effort and instruction changes, and new requirements", () => {
    const mine = installed(file("reviewers", "1.0"));
    const next: TeamFileEntry = {
      name: "Reviewers",
      orchestrator: { provider: "claude", model: "opus", effort: "high" },
      combo: {
        workers: [
          { name: "A", provider: "codex", model: "gpt-6.1-sol", capabilities: [], prompt: "Read it.\nReport by severity.", uses: { skills: ["security-review"], mcps: [] } },
          { name: "Security", provider: "claude", model: "sonnet", capabilities: [] },
        ],
        nativeSubagents: false,
      },
    };
    const changes = teamChanges(mine, next, { skills: [], mcps: [] }, "Lead");
    expect(changes.map((change) => change.kind)).toEqual(["effort", "model", "prompt", "added", "requires"]);
    expect(changes.find((change) => change.kind === "model")).toMatchObject({ member: "A", from: "gpt-6-luna", to: "gpt-6.1-sol" });
    expect(changes.find((change) => change.kind === "requires")).toEqual({ kind: "requires", resource: "skill", name: "security-review" });
    expect(teamChanges(mine, next, { skills: ["Security-Review"], mcps: [] }, "Lead").some((change) => change.kind === "requires")).toBe(false);
    const dropped = teamChanges(mine, { ...next, combo: { workers: [], nativeSubagents: false } }, { skills: [], mcps: [] }, "Lead");
    expect(dropped).toContainEqual({ kind: "removed", member: "a" });
  });

  it("diffs instructions line by line", () => {
    expect(lineDiff("Read it.\nAsk two reviewers.\nNever push.", "Read it.\nAsk the reviewers,\nthen merge.\nNever push.")).toEqual([
      { op: " ", text: "Read it." },
      { op: "-", text: "Ask two reviewers." },
      { op: "+", text: "Ask the reviewers," },
      { op: "+", text: "then merge." },
      { op: " ", text: "Never push." },
    ]);
    expect(lineDiff("", "New")).toEqual([{ op: "+", text: "New" }]);
  });
});

describe("the privacy check", () => {
  it("flags home and drive paths, email addresses and token-like strings, with where they are", () => {
    const findings = privacyFindings([
      { key: "member:0:prompt", label: "Coder’s instructions", text: "Keep generated assets in /Users/someone/Projects/game/Art and never elsewhere." },
      { key: "member:1:note", label: "Artist’s note", text: "Send exports to someone@example.com when done." },
      { key: "description", label: "Description", text: "Paths like /home/dev/x or C:\\Work\\game, and keys sk-abcdefghijklmnop, ghp_abcdefghijklmn, xoxb-1234567890" },
      { key: "name", label: "Name", text: "Clean name" },
    ]);
    expect(findings.map((finding) => [finding.key, finding.kind, finding.match])).toEqual([
      ["member:0:prompt", "path", "/Users/someone/Projects/game/Art"],
      ["member:1:note", "email", "someone@example.com"],
      ["description", "path", "/home/dev/x"],
      ["description", "path", "C:\\Work\\game"],
      ["description", "token", "sk-abcdefghijklmnop"],
      ["description", "token", "ghp_abcdefghijklmn"],
      ["description", "token", "xoxb-1234567890"],
    ]);
    expect(findings[0]?.excerpt).toBe("Keep generated assets in /Users/someone/Projects/game/Art and never elsewhere.");
    expect(findings[1]?.excerpt).toBe("Send exports to someone@example.com when done.");
    expect(findingId(findings[1]!)).toBe("member:1:note|email|someone@example.com");
  });

  it("finds nothing in ordinary text", () => {
    expect(privacyFindings([{ key: "p", label: "P", text: "Use the sk skill. Ask @reviewer. Write to src/app and ~/notes." }])).toEqual([]);
  });
});
