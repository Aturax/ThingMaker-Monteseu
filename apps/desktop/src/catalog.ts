/**
 * What catalogs offer, read: their team and helper files through the
 * team-file reader, and how they relate to the teams already here (installed,
 * an update waiting, changed since installing). Pure functions.
 */
import { DEFAULT_CATALOG_ID, type CatalogItem, type CatalogStatus, type OrchestratorChoice, type TeamPreset, type TeamSource, type WorkerSlot } from "@thingmaker/contracts";
import { t } from "./i18n";
import type { HelperPreset } from "./team";
import { APP_VERSION, compareVersions, helperContentHash, readTeamsFile, slug, teamContentHash, type FileHelper, type FileWorker, type ResourceNames, type TeamFileEntry } from "./teamFile";

/** One team or helper a catalog offers. `key` is unique across catalogs. */
export type CatalogEntry = {
  key: string;
  catalogId: string;
  path: string;
  kind: "team" | "helper";
  /** The catalog's id for it, which stays the same across versions. */
  id: string;
  version: string;
  name: string;
  team?: TeamFileEntry;
  helper?: FileHelper;
};

/** A file a catalog carries that could not be read, and why. */
export type CatalogEntryProblem = { catalogId: string; path: string; message: string };

const fileId = (path: string) => (path.split("/").pop() ?? path).replace(/\.(team|helper)\.json$|\.json$/i, "");

/** The teams and helpers in a catalog's files, each read as Import reads a file. */
export function readCatalogItems(items: readonly CatalogItem[], appVersion: string = APP_VERSION): { entries: CatalogEntry[]; problems: CatalogEntryProblem[] } {
  const entries: CatalogEntry[] = [];
  const problems: CatalogEntryProblem[] = [];
  for (const item of items) {
    if (item.kind === "skill" || item.text === undefined) continue;
    try {
      const content = readTeamsFile(item.text, appVersion);
      content.teams.forEach((team, index) => {
        entries.push({ key: `${item.catalogId}:${item.path}:t${index}`, catalogId: item.catalogId, path: item.path, kind: "team", id: team.catalog?.id ?? (slug(team.name) || fileId(item.path)), version: team.catalog?.version ?? "0", name: team.name, team });
      });
      content.helpers.forEach((helper, index) => {
        entries.push({ key: `${item.catalogId}:${item.path}:h${index}`, catalogId: item.catalogId, path: item.path, kind: "helper", id: helper.catalog?.id ?? (slug(helper.name) || fileId(item.path)), version: helper.catalog?.version ?? "0", name: helper.name, helper });
      });
    } catch (error) {
      problems.push({ catalogId: item.catalogId, path: item.path, message: error instanceof Error ? error.message : String(error) });
    }
  }
  return { entries, problems };
}

/** What a catalog is called: its own name, else its location. */
export function catalogName(status: Pick<CatalogStatus, "name" | "source">): string {
  return status.name?.trim() || status.source.location;
}

export const isDefaultCatalog = (status: Pick<CatalogStatus, "source">) => status.source.isDefault || status.source.id === DEFAULT_CATALOG_ID;

/** Where an installed team or helper came from, in the form a later update is compared with. */
export function sourceFor(entry: CatalogEntry, status: Pick<CatalogStatus, "name" | "source"> | undefined, contentHash: string): TeamSource {
  return { catalogId: entry.catalogId, catalogName: status ? catalogName(status) : entry.catalogId, entryId: entry.id, version: entry.version, contentHash };
}

const fromEntry = (source: TeamSource | undefined, entry: CatalogEntry) => source !== undefined && source.catalogId === entry.catalogId && source.entryId === entry.id;

/** The team or helper here that was installed from this entry (any version). */
export function installedFrom<T extends { source?: TeamSource }>(presets: readonly T[], entry: CatalogEntry): T | undefined {
  return presets.find((preset) => fromEntry(preset.source, entry));
}

/** The newest version the same catalog offers of what this came from, when it is newer than the installed one. */
export function newerEntry(source: TeamSource | undefined, entries: readonly CatalogEntry[], kind: CatalogEntry["kind"]): CatalogEntry | null {
  if (!source) return null;
  let best: CatalogEntry | null = null;
  for (const entry of entries) {
    if (entry.kind !== kind || !fromEntry(source, entry) || compareVersions(entry.version, source.version) <= 0) continue;
    if (!best || compareVersions(entry.version, best.version) > 0) best = entry;
  }
  return best;
}

/** Updates waiting, by team id, without the versions the person asked not to be reminded about. */
export function teamUpdates(presets: readonly TeamPreset[], entries: readonly CatalogEntry[], dismissed: Readonly<Record<string, string>> = {}): Map<string, CatalogEntry> {
  const updates = new Map<string, CatalogEntry>();
  for (const preset of presets) {
    const entry = newerEntry(preset.source, entries, "team");
    if (entry && dismissed[preset.id] !== entry.version) updates.set(preset.id, entry);
  }
  return updates;
}

/** The same for saved helpers. */
export function helperUpdates(helpers: readonly HelperPreset[], entries: readonly CatalogEntry[], dismissed: Readonly<Record<string, string>> = {}): Map<string, CatalogEntry> {
  const updates = new Map<string, CatalogEntry>();
  for (const helper of helpers) {
    const entry = newerEntry(helper.source, entries, "helper");
    if (entry && dismissed[helper.id] !== entry.version) updates.set(helper.id, entry);
  }
  return updates;
}

/** Whether the person changed an installed team since installing it. */
export function isEdited(preset: Pick<TeamPreset, "orchestrator" | "combo" | "source">): boolean {
  return preset.source !== undefined && teamContentHash(preset) !== preset.source.contentHash;
}

/** Whether the person changed an installed helper since installing it. */
export function isHelperEdited(helper: Pick<HelperPreset, "worker" | "source">): boolean {
  return helper.source !== undefined && helperContentHash(helper.worker) !== helper.source.contentHash;
}

// ---------------------------------------------------------------------------
// What an update changes
// ---------------------------------------------------------------------------

export type DiffLine = { op: " " | "+" | "-"; text: string };

/** A line diff of two texts (longest common subsequence), for instructions that changed. */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = before ? before.split("\n") : [];
  const b = after ? after.split("\n") : [];
  const lengths: number[][] = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) lengths[i]![j] = a[i] === b[j] ? lengths[i + 1]![j + 1]! + 1 : Math.max(lengths[i + 1]![j]!, lengths[i]![j + 1]!);
  }
  const lines: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      lines.push({ op: " ", text: a[i]! });
      i += 1;
      j += 1;
    } else if (lengths[i + 1]![j]! >= lengths[i]![j + 1]!) {
      lines.push({ op: "-", text: a[i]! });
      i += 1;
    } else {
      lines.push({ op: "+", text: b[j]! });
      j += 1;
    }
  }
  while (i < a.length) lines.push({ op: "-", text: a[i++]! });
  while (j < b.length) lines.push({ op: "+", text: b[j++]! });
  return lines;
}

export type TeamChange =
  | { kind: "added"; member: string; worker: FileWorker }
  | { kind: "removed"; member: string }
  | { kind: "provider"; member: string; from: string; to: string }
  | { kind: "model"; member: string; from?: string; to?: string }
  | { kind: "effort"; member: string; from?: string; to?: string }
  | { kind: "note"; member: string }
  | { kind: "prompt"; member: string; lines: DiffLine[] }
  | { kind: "requires"; resource: "skill" | "mcp"; name: string };

type Member = Pick<WorkerSlot, "provider" | "model" | "effort"> & { note?: string; prompt?: string };

function memberChanges(label: string, before: Member, after: Member): TeamChange[] {
  const changes: TeamChange[] = [];
  if (before.provider !== after.provider) changes.push({ kind: "provider", member: label, from: before.provider, to: after.provider });
  else if ((before.model ?? "") !== (after.model ?? "")) changes.push({ kind: "model", member: label, ...(before.model ? { from: before.model } : {}), ...(after.model ? { to: after.model } : {}) });
  if ((before.effort ?? "") !== (after.effort ?? "")) changes.push({ kind: "effort", member: label, ...(before.effort ? { from: before.effort } : {}), ...(after.effort ? { to: after.effort } : {}) });
  if ((before.note ?? "") !== (after.note ?? "")) changes.push({ kind: "note", member: label });
  if ((before.prompt ?? "") !== (after.prompt ?? "")) changes.push({ kind: "prompt", member: label, lines: lineDiff(before.prompt ?? "", after.prompt ?? "") });
  return changes;
}

/**
 * What replacing a team with a catalog version changes: helpers added or
 * removed (matched by name), model, effort and instruction changes, and
 * resources it now uses that the team does not use yet (`currentUses`, by
 * name). A local model's name is left out of catalog files, so it never
 * reads as a change.
 */
export function teamChanges(current: Pick<TeamPreset, "orchestrator" | "combo">, next: Pick<TeamFileEntry, "orchestrator" | "combo">, currentUses: ResourceNames, leadLabel: string): TeamChange[] {
  const localSafe = (before: Member, after: Member): Member => (after.provider === "local" && !after.model ? { ...after, ...(before.model ? { model: before.model } : {}) } : after);
  const changes: TeamChange[] = memberChanges(leadLabel, current.orchestrator as OrchestratorChoice, localSafe(current.orchestrator, next.orchestrator));
  const key = (name: string) => name.trim().toLowerCase();
  const before = new Map(current.combo.workers.map((worker) => [key(worker.name), worker]));
  const after = new Map(next.combo.workers.map((worker) => [key(worker.name), worker]));
  for (const worker of next.combo.workers) {
    const old = before.get(key(worker.name));
    if (!old) changes.push({ kind: "added", member: worker.name, worker });
    else changes.push(...memberChanges(worker.name, old, localSafe(old, worker)));
  }
  for (const worker of current.combo.workers) if (!after.has(key(worker.name))) changes.push({ kind: "removed", member: worker.name });
  const has = (list: string[], name: string) => list.some((entry) => key(entry) === key(name));
  const seen = new Set<string>();
  for (const member of [next.orchestrator, ...next.combo.workers]) {
    for (const [resource, names, mine] of [["skill", member.uses?.skills ?? [], currentUses.skills], ["mcp", member.uses?.mcps ?? [], currentUses.mcps]] as const) {
      for (const name of names) {
        const id = `${resource}:${key(name)}`;
        if (seen.has(id) || has(mine, name)) continue;
        seen.add(id);
        changes.push({ kind: "requires", resource, name });
      }
    }
  }
  return changes;
}

/** A newer version saved as a team of its own: `PR Reviewer (v1.4)`. */
export function versionedName(name: string, version: string): string {
  return t("{name} (v{version})", { name, version });
}
