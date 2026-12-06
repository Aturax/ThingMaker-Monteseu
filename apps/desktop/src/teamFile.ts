/**
 * Teams as JSON files: export one or more saved teams, and saved helpers
 * (helper presets), and import them back on this machine or another.
 *
 * A file holds the teams' names, leads and helpers, never ids or anything of
 * the machine's: an imported team is a new team, named apart from the ones
 * already here. Reading is forgiving of what it does not know (a newer
 * file's extra fields are ignored) and strict about what a team needs, so a
 * hand-edited file either imports cleanly or says what is wrong with it.
 *
 * Version 3 adds what a catalog file carries: a team's (or helper's)
 * `catalog` details, the skills and MCP servers it `requires` with the
 * author's hint on where to get each, and each member's `uses`: resources by
 * name. A catalog file never carries `resources`, whose ids mean nothing on
 * another computer.
 */
import { DEFAULT_AGENT_CHAT, PROVIDERS, type Combo, type MemberResourceCatalog, type OrchestratorChoice, type Provider, type TeamPreset, type WantedResources, type WorkerSlot } from "@thingmaker/contracts";
import { version as APP_VERSION } from "../package.json";
import { t } from "./i18n";
import { resourceHarness, storedSelection } from "./memberResourceDependencies";
import { newPreset, uniqueName, type HelperPreset } from "./team";

export const TEAMS_FORMAT = "thingmaker.teams";
// Older importers would silently discard a member's resource restrictions.
export const TEAMS_VERSION = 2;
/** Catalog files: `catalog`, `requires` and `uses`. Plain Export still writes 1 or 2. */
export const CATALOG_TEAMS_VERSION = 3;
export { APP_VERSION };

/** Skills and MCP servers by name, as a catalog file names what a member uses. */
export type ResourceNames = WantedResources;
/** Who made a catalog team, which version it is, and the oldest ThingMaker that can run it. */
export type CatalogMeta = { id: string; version: string; description?: string; author?: string; tags?: string[]; minAppVersion?: string };
/** A skill or MCP server a catalog team uses, with the author's line on where to get it. */
export type Requirement = { kind: "skill" | "mcp"; name: string; hint?: string };

export type FileLead = OrchestratorChoice & { uses?: ResourceNames };
export type FileWorker = WorkerSlot & { uses?: ResourceNames };
/** One team as a file carries it. */
export type TeamFileEntry = { name: string; orchestrator: FileLead; combo: Omit<Combo, "workers"> & { workers: FileWorker[] }; catalog?: CatalogMeta; requires?: Requirement[] };
/** A saved helper as a file carries it. */
export type FileHelper = FileWorker & { catalog?: CatalogMeta; requires?: Requirement[] };
/** Saved helpers ride along as `helpers`, each a helper as a team has it.
 *  An older ThingMaker ignores them and still imports the teams. */
export type TeamsFile = { format: typeof TEAMS_FORMAT; version: number; exportedAt?: string; teams: TeamFileEntry[]; helpers?: FileHelper[] };

/** What a file holds once read. */
export type TeamsFileContent = { teams: TeamFileEntry[]; helpers: FileHelper[] };

function portableMember<T extends WorkerSlot | OrchestratorChoice>({ accountId: _accountId, ...member }: T): Omit<T, "accountId"> {
  return member;
}

/** The file for these teams and helpers, pretty-printed so it can be read and edited by hand. */
export function exportTeams(presets: readonly TeamPreset[], helpers: readonly HelperPreset[] = [], now = new Date()): string {
  const file: TeamsFile = {
    format: TEAMS_FORMAT,
    version: presets.some((preset) => preset.orchestrator.resources !== undefined || preset.combo.workers.some((worker) => worker.resources !== undefined)) || helpers.some((helper) => helper.worker.resources !== undefined) ? TEAMS_VERSION : 1,
    exportedAt: now.toISOString(),
    teams: presets.map((preset) => ({ name: preset.name, orchestrator: portableMember(preset.orchestrator), combo: { workers: preset.combo.workers.map(portableMember), nativeSubagents: preset.combo.nativeSubagents, ...(preset.combo.agentChat && preset.combo.agentChat !== DEFAULT_AGENT_CHAT ? { agentChat: preset.combo.agentChat } : {}) } })),
    ...(helpers.length > 0 ? { helpers: helpers.map((helper) => ({ ...portableMember(helper.worker), name: helper.name })) } : {}),
  };
  return `${JSON.stringify(file, null, 2)}\n`;
}

/** A file name for the export: the team's own for one team. */
export function exportFileName(presets: readonly TeamPreset[], helpers: readonly HelperPreset[] = []): string {
  if (presets.length === 0 && helpers.length > 0) return "thingmaker-helpers.json";
  if (presets.length !== 1 || helpers.length > 0) return "thingmaker-teams.json";
  const name = (presets[0]?.name ?? "team")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
  return `${name || "team"}.team.json`;
}

/** `Unity Game Crew` → `unity-game-crew`, for a file name or a catalog id. */
export function slug(name: string): string {
  return name
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
}

const isProvider = (value: unknown): value is Provider => typeof value === "string" && (PROVIDERS as readonly string[]).includes(value);
const text = (value: unknown): string | undefined => (typeof value === "string" && value.trim() ? value.trim() : undefined);
const SLUG = /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/;
const VERSION = /^v?\d+(?:\.\d+){0,3}(?:[-+][0-9A-Za-z.-]+)?$/;

/** Whether a string reads as a version number: `1`, `1.3`, `2.0.1`, `1.0.0-beta`. */
export function isVersion(value: string): boolean {
  return VERSION.test(value.trim());
}

/**
 * Orders two versions by their numbers, part by part (`1.10` is after `1.9`;
 * `1.3` and `1.3.0` are the same). A pre-release (`1.0.0-beta`) comes before
 * its release. Negative when `a` is older.
 */
export function compareVersions(a: string, b: string): number {
  const split = (value: string) => {
    // Build metadata (`+…`) never orders; a pre-release follows the first dash.
    const release = value.trim().replace(/^v/i, "").split("+")[0] ?? "";
    const dash = release.indexOf("-");
    const core = dash === -1 ? release : release.slice(0, dash);
    return { parts: core.split(".").map((part) => Number.parseInt(part, 10) || 0), pre: dash === -1 ? "" : release.slice(dash + 1) };
  };
  const left = split(a);
  const right = split(b);
  for (let index = 0; index < Math.max(left.parts.length, right.parts.length); index += 1) {
    const difference = (left.parts[index] ?? 0) - (right.parts[index] ?? 0);
    if (difference !== 0) return difference;
  }
  if (left.pre && !right.pre) return -1;
  if (!left.pre && right.pre) return 1;
  return left.pre.localeCompare(right.pre, undefined, { numeric: true });
}

function readSelection(resources: WorkerSlot["resources"]) {
  if (resources !== undefined && (resources === null || typeof resources !== "object" || !Array.isArray(resources.skills) || !Array.isArray(resources.mcps)
    || Object.keys(resources).some((key) => key !== "skills" && key !== "mcps" && key !== "referencedSkills" && key !== "excludedSkills")
    || (resources.referencedSkills !== undefined && typeof resources.referencedSkills !== "boolean")
    || (resources.excludedSkills !== undefined && !Array.isArray(resources.excludedSkills))
    || [...resources.skills, ...resources.mcps, ...(resources.excludedSkills ?? [])].some((id) => typeof id !== "string" || !id.trim()))) {
    throw new Error(t("Invalid member resource selection."));
  }
  // A team that does not ask for referenced skills is written and read as before they existed.
  return resources ? { resources: storedSelection({ ...resources, skills: [...new Set(resources.skills)], mcps: [...new Set(resources.mcps)] }) } : {};
}

function readNames(value: unknown, where: string): { uses?: ResourceNames } {
  if (value === undefined) return {};
  const uses = value as Partial<ResourceNames> | null;
  const list = (names: unknown) => Array.isArray(names) && names.every((name) => typeof name === "string" && name.trim() !== "");
  if (!uses || typeof uses !== "object" || !list(uses.skills ?? []) || !list(uses.mcps ?? [])) throw new Error(t("{where}: “uses” needs lists of skill and MCP server names.", { where }));
  return { uses: { skills: [...new Set((uses.skills ?? []).map((name) => name.trim()))], mcps: [...new Set((uses.mcps ?? []).map((name) => name.trim()))] } };
}

/** A member's resources: by id in a plain file, by name in a catalog file (whose ids would mean nothing here). */
function readResources(member: { resources?: unknown; uses?: unknown }, where: string, catalog: boolean) {
  if (catalog) return readNames(member.uses, where);
  return { ...readSelection(member.resources as WorkerSlot["resources"]), ...readNames(member.uses, where) };
}

function readLead(value: unknown, where: string, catalog: boolean): FileLead {
  const lead = value as Partial<FileLead> | null;
  if (!lead || typeof lead !== "object" || !isProvider(lead.provider)) throw new Error(t("{where}: its lead needs a provider (claude, codex or gemini).", { where }));
  const model = text(lead.model);
  const effort = text(lead.effort);
  return { provider: lead.provider, ...readResources(lead, where, catalog), ...(model ? { model } : {}), ...(effort ? { effort } : {}) };
}

function readHelper(value: unknown, where: string, catalog: boolean): FileWorker {
  const helper = value as Partial<FileWorker> | null;
  const name = text(helper?.name);
  if (!helper || typeof helper !== "object" || !name) throw new Error(t("{where}: every helper needs a name.", { where }));
  if (!isProvider(helper.provider)) throw new Error(t("{where}: the helper “{name}” needs a provider (claude, codex or gemini).", { where, name }));
  const model = text(helper.model);
  const effort = text(helper.effort);
  const note = text(helper.note);
  const prompt = text(helper.prompt);
  const selection = readResources(helper, where, catalog);
  const capabilities = Array.isArray(helper.capabilities) ? helper.capabilities.filter((capability): capability is string => typeof capability === "string" && capability.trim() !== "").map((capability) => capability.trim()) : [];
  return { name, provider: helper.provider, ...(model ? { model } : {}), ...(effort ? { effort } : {}), capabilities, ...(note ? { note } : {}), ...(prompt ? { prompt } : {}), ...selection };
}

/** A team's or helper's `catalog` and `requires`, checked; refused when it needs a newer ThingMaker than this one. */
function readCatalog(value: { catalog?: unknown; requires?: unknown }, where: string, name: string, appVersion: string): { catalog?: CatalogMeta; requires?: Requirement[] } {
  if (value.catalog === undefined) return {};
  const meta = value.catalog as Partial<CatalogMeta> | null;
  if (!meta || typeof meta !== "object") throw new Error(t("{where}: its catalog details are not readable.", { where }));
  const id = text(meta.id);
  const version = text(meta.version);
  if (!id || !SLUG.test(id)) throw new Error(t("{where}: its catalog id must be lowercase letters, digits and dashes.", { where }));
  if (!version || !isVersion(version)) throw new Error(t("{where}: its catalog version must be a version number, such as 1.0.", { where }));
  const minAppVersion = text(meta.minAppVersion);
  if (minAppVersion && isVersion(minAppVersion) && compareVersions(minAppVersion, appVersion) > 0) {
    throw new Error(t("“{name}” needs ThingMaker {version} or newer. Update ThingMaker to use it.", { name, version: minAppVersion }));
  }
  const description = text(meta.description);
  const author = text(meta.author);
  const tags = Array.isArray(meta.tags) ? [...new Set(meta.tags.map(text).filter((tag): tag is string => tag !== undefined))] : [];
  const requires = (Array.isArray(value.requires) ? value.requires : []).map((entry) => {
    const requirement = entry as Partial<Requirement> | null;
    const requirementName = text(requirement?.name);
    if (!requirement || (requirement.kind !== "skill" && requirement.kind !== "mcp") || !requirementName) throw new Error(t("{where}: each requirement needs a kind (skill or mcp) and a name.", { where }));
    const hint = text(requirement.hint);
    return { kind: requirement.kind, name: requirementName, ...(hint ? { hint } : {}) };
  });
  return {
    catalog: { id, version, ...(description ? { description } : {}), ...(author ? { author } : {}), ...(tags.length ? { tags } : {}), ...(minAppVersion ? { minAppVersion } : {}) },
    ...(requires.length ? { requires } : {}),
  };
}

/** The teams and helpers in a file's text: a teams file, a list of teams, or one team. Throws, saying what is wrong, when it is none of those. */
export function readTeamsFile(raw: string, appVersion: string = APP_VERSION): TeamsFileContent {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error(t("That file is not JSON."));
  }
  const file = parsed as Partial<TeamsFile> | null;
  if (file && typeof file === "object" && "format" in file && file.format !== TEAMS_FORMAT) throw new Error(t("That file is not a ThingMaker teams file."));
  if (file && typeof file === "object" && typeof file.version === "number" && file.version > CATALOG_TEAMS_VERSION) throw new Error(t("That file was made by a newer ThingMaker. Update ThingMaker to import it."));
  const list: unknown[] = Array.isArray(parsed) ? parsed : file && typeof file === "object" && Array.isArray(file.teams) ? file.teams : file && typeof file === "object" && "orchestrator" in file ? [file] : [];
  const helperList: unknown[] = file && typeof file === "object" && !Array.isArray(file) && Array.isArray(file.helpers) ? file.helpers : [];
  if (list.length === 0 && helperList.length === 0) throw new Error(t("That file has no teams or helpers in it."));
  const helpers = helperList.map((value, index): FileHelper => {
    const name = text((value as Partial<WorkerSlot> | null)?.name);
    const where = name ? t("Helper preset “{name}”", { name }) : t("Helper preset {n}", { n: index + 1 });
    const record = (value ?? {}) as { catalog?: unknown; requires?: unknown };
    const catalog = typeof record === "object" ? readCatalog(record, where, name ?? "", appVersion) : {};
    return { ...readHelper(value, where, catalog.catalog !== undefined), ...catalog };
  });
  const teams = list.map((value, index): TeamFileEntry => {
    const entry = value as (Partial<TeamFileEntry> & { catalog?: unknown; requires?: unknown }) | null;
    const name = text(entry?.name);
    const where = name ? t("Team “{name}”", { name }) : t("Team {n}", { n: index + 1 });
    if (!entry || typeof entry !== "object" || !name) throw new Error(t("{where}: it needs a name.", { where }));
    const catalog = readCatalog(entry, where, name, appVersion);
    const fromCatalog = catalog.catalog !== undefined;
    const orchestrator = readLead(entry.orchestrator, where, fromCatalog);
    const combo = entry.combo as Partial<Combo> | undefined;
    const workers = (Array.isArray(combo?.workers) ? combo.workers : []).map((worker) => readHelper(worker, where, fromCatalog));
    const names = new Set<string>();
    for (const worker of workers) {
      if (names.has(worker.name.toLowerCase())) throw new Error(t("{where}: two helpers are called “{name}”.", { where, name: worker.name }));
      names.add(worker.name.toLowerCase());
    }
    // Anything but the two settings a file may ask for reads as the default.
    const agentChat = combo?.agentChat === "off" || combo?.agentChat === "all" ? { agentChat: combo.agentChat } : {};
    return { name, orchestrator, combo: { workers, nativeSubagents: combo?.nativeSubagents === true, ...agentChat }, ...catalog };
  });
  return { teams, helpers };
}

/**
 * A member read from a file, as a team keeps it. Resources a file names
 * (`uses`) wait in `wanted` until this computer has them: the member gets
 * none but those, so its selection starts empty. A member that cannot take a
 * selection (Gemini, a local chat model) keeps the names in `wanted` only.
 */
export function withoutUses<T extends FileLead | FileWorker>(member: T): Omit<T, "uses" | "catalog" | "requires"> {
  const { uses, catalog: _catalog, requires: _requires, ...rest } = member as T & { catalog?: unknown; requires?: unknown };
  if (!uses) return rest;
  const wanted = uses.skills.length + uses.mcps.length > 0 ? { wanted: { skills: [...uses.skills], mcps: [...uses.mcps] } } : {};
  const selection = resourceHarness(rest.provider, rest.model) ? { resources: { skills: [], mcps: [] } } : {};
  return { ...rest, ...selection, ...wanted };
}

/** Imported helpers as new helper presets: fresh ids, and names apart from the ones already here and from each other. */
export function importedHelpers(helpers: readonly FileHelper[], existing: readonly HelperPreset[]): HelperPreset[] {
  const taken = existing.map((preset) => preset.name);
  return helpers.map((worker) => {
    const name = uniqueName(worker.name, taken);
    taken.push(name);
    return { id: `helper-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`, name, worker: { ...withoutUses(worker), name }, updatedAt: Date.now() };
  });
}

/** Imported teams as new saved teams: fresh ids, and names apart from the ones already here and from each other. */
export function importedPresets(entries: readonly TeamFileEntry[], existing: readonly TeamPreset[]): TeamPreset[] {
  const taken = existing.map((preset) => preset.name);
  return entries.map((entry) => {
    const name = uniqueName(entry.name, taken);
    taken.push(name);
    return { ...newPreset(name, []), orchestrator: withoutUses(entry.orchestrator), combo: { ...entry.combo, workers: entry.combo.workers.map((worker) => withoutUses(worker)) } };
  });
}

// ---------------------------------------------------------------------------
// Content hashes: telling a team as installed from the same team changed
// ---------------------------------------------------------------------------

/** Keys sorted at every level and `undefined` left out, so equal content is equal text. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map((item) => (item === undefined ? "null" : canonical(item))).join(",")}]`;
  if (value && typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>)
      .filter(([, item]) => item !== undefined)
      .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonical(item)}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

/** Two 32-bit FNV-1a lanes over the UTF-16 text, as 16 hex digits. Not for security: only to notice a change. */
function hash(textValue: string): string {
  let a = 0x811c9dc5;
  let b = 0x01000193 ^ 0x5bd1e995;
  for (let index = 0; index < textValue.length; index += 1) {
    const code = textValue.charCodeAt(index);
    a = Math.imul(a ^ code, 0x01000193) >>> 0;
    b = Math.imul(b ^ code, 0x5bd1e995) >>> 0;
    b ^= b >>> 15;
  }
  return a.toString(16).padStart(8, "0") + (b >>> 0).toString(16).padStart(8, "0");
}

function memberContent<T extends { wanted?: unknown; uses?: unknown; name?: string }>(member: T, keepName: boolean) {
  const { wanted: _wanted, uses: _uses, ...rest } = member;
  if (keepName) return rest;
  const { name: _name, ...unnamed } = rest;
  return unnamed;
}

/**
 * A stable hash of what a team is: its lead and helpers with their models,
 * efforts, notes, prompts and resources. Left out: the team's name, ids,
 * where it came from (`source`), what it still waits for (`wanted`) and when
 * it was saved, so renaming a team or a resource arriving is not an edit.
 */
export function teamContentHash(entry: Pick<TeamPreset, "orchestrator" | "combo">): string {
  const combo = entry.combo;
  return hash(
    canonical({
      orchestrator: memberContent(entry.orchestrator, true),
      combo: {
        workers: combo.workers.map((worker) => memberContent(worker, true)),
        nativeSubagents: combo.nativeSubagents === true,
        agentChat: combo.agentChat && combo.agentChat !== DEFAULT_AGENT_CHAT ? combo.agentChat : undefined,
      },
    }),
  );
}

/** The same for a saved helper: everything but its name and what it waits for. */
export function helperContentHash(worker: WorkerSlot): string {
  return hash(canonical(memberContent(worker, false)));
}

// ---------------------------------------------------------------------------
// Exporting for a catalog
// ---------------------------------------------------------------------------

/** What the person filled in to share a team: the catalog details, and a line per resource on where to get it (by `skill:name` or `mcp:name`). */
export type CatalogExportMeta = CatalogMeta & { hints?: Record<string, string> };
/** The member-resources catalog a member's ids are named from (see `resourceHarness`). */
export type ResourceNameLookup = (member: { provider: Provider; model?: string }) => MemberResourceCatalog | null | undefined;
/** A resource a team uses, by name, and who uses it. */
export type UsedResource = { kind: "skill" | "mcp"; name: string; members: string[] };
/** A catalog file, what it names, and the resource ids it found no name for (and so left out). */
export type CatalogExport = { text: string; fileName: string; uses: UsedResource[]; unnamed: string[] };

export const requirementKey = (kind: "skill" | "mcp", name: string) => `${kind}:${name}`;

/** A member's resources by name: its selected ids named from its catalog, and what it still waits for. */
function memberUses(member: WorkerSlot | OrchestratorChoice, lookup: ResourceNameLookup, unnamed: Set<string>): ResourceNames | undefined {
  if (!member.resources && !member.wanted) return undefined;
  const catalog = lookup(member);
  const name = (id: string) => {
    const found = catalog?.entries.find((entry) => entry.id === id)?.name;
    if (!found) unnamed.add(id);
    return found;
  };
  const skills = (member.resources?.skills ?? []).map(name).filter((value): value is string => value !== undefined);
  const mcps = (member.resources?.mcps ?? []).map(name).filter((value): value is string => value !== undefined);
  return { skills: [...new Set([...skills, ...(member.wanted?.skills ?? [])])], mcps: [...new Set([...mcps, ...(member.wanted?.mcps ?? [])])] };
}

/** A member for a catalog file: no ids, no account choices, local model names left out. */
function catalogMember<T extends WorkerSlot | OrchestratorChoice>(member: T, lookup: ResourceNameLookup, unnamed: Set<string>): Omit<T, "resources" | "wanted" | "accountId"> & { uses?: ResourceNames } {
  const { resources: _resources, wanted: _wanted, ...rest } = portableMember(member);
  const uses = memberUses(member, lookup, unnamed);
  // A local model's name is this computer's; the installer picks one of its own.
  const { model: _model, ...withoutModel } = rest as typeof rest & { model?: string };
  return { ...(member.provider === "local" ? withoutModel : rest), ...(uses ? { uses } : {}) } as Omit<T, "resources" | "wanted" | "accountId"> & { uses?: ResourceNames };
}

function usedResources(members: Array<{ label: string; uses?: ResourceNames | undefined }>): UsedResource[] {
  const found = new Map<string, UsedResource>();
  for (const member of members) {
    for (const [kind, names] of [["skill", member.uses?.skills ?? []], ["mcp", member.uses?.mcps ?? []]] as const) {
      for (const name of names) {
        const key = requirementKey(kind, name);
        const row = found.get(key) ?? { kind, name, members: [] };
        if (!row.members.includes(member.label)) row.members.push(member.label);
        found.set(key, row);
      }
    }
  }
  return [...found.values()].sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
}

function catalogDetails(meta: CatalogExportMeta, uses: UsedResource[]): { catalog: CatalogMeta; requires?: Requirement[] } {
  const description = meta.description?.trim();
  const author = meta.author?.trim();
  const tags = [...new Set((meta.tags ?? []).map((tag) => tag.trim()).filter(Boolean))];
  const minAppVersion = meta.minAppVersion?.trim();
  const requires = uses.map((use) => {
    const hint = meta.hints?.[requirementKey(use.kind, use.name)]?.trim();
    return { kind: use.kind, name: use.name, ...(hint ? { hint } : {}) };
  });
  return {
    catalog: { id: meta.id.trim(), version: meta.version.trim(), ...(description ? { description } : {}), ...(author ? { author } : {}), ...(tags.length ? { tags } : {}), ...(minAppVersion ? { minAppVersion } : {}) },
    ...(requires.length ? { requires } : {}),
  };
}

/** One team per file under `teams`, or one helper under `helpers` (and no `teams`). */
const catalogFile = (body: Partial<Pick<TeamsFile, "teams" | "helpers">>) => `${JSON.stringify({ format: TEAMS_FORMAT, version: CATALOG_TEAMS_VERSION, ...body }, null, 2)}\n`;

/** The skills and MCP servers a team uses, by name, with who uses each, as Export for a catalog lists them. */
export function teamUses(preset: Pick<TeamPreset, "orchestrator" | "combo">, lookup: ResourceNameLookup, leadLabel: string): { uses: UsedResource[]; unnamed: string[] } {
  const unnamed = new Set<string>();
  const uses = usedResources([
    { label: leadLabel, uses: memberUses(preset.orchestrator, lookup, unnamed) },
    ...preset.combo.workers.map((worker) => ({ label: worker.name, uses: memberUses(worker, lookup, unnamed) })),
  ]);
  return { uses, unnamed: [...unnamed] };
}

/**
 * One team as a catalog file (version 3): members' resource ids turned into
 * names, `requires` with each hint the person wrote, and agent chat left to
 * the installer's default. Resource ids it found no name for are left out
 * and listed in `unnamed`.
 */
export function exportForCatalog(preset: Pick<TeamPreset, "name" | "orchestrator" | "combo">, meta: CatalogExportMeta, lookup: ResourceNameLookup, leadLabel = "Lead"): CatalogExport {
  const unnamed = new Set<string>();
  const orchestrator = catalogMember(preset.orchestrator, lookup, unnamed);
  const workers = preset.combo.workers.map((worker) => catalogMember(worker, lookup, unnamed));
  const uses = usedResources([{ label: leadLabel, uses: orchestrator.uses }, ...workers.map((worker) => ({ label: worker.name, uses: worker.uses }))]);
  const entry: TeamFileEntry = {
    name: preset.name.trim(),
    ...catalogDetails(meta, uses),
    orchestrator,
    combo: { workers, nativeSubagents: preset.combo.nativeSubagents },
  };
  return { text: catalogFile({ teams: [entry] }), fileName: `${meta.id.trim()}.team.json`, uses, unnamed: [...unnamed] };
}

/** One saved helper as a catalog file, in the same shape, under `helpers`. */
export function exportHelperForCatalog(helper: Pick<HelperPreset, "name" | "worker">, meta: CatalogExportMeta, lookup: ResourceNameLookup): CatalogExport {
  const unnamed = new Set<string>();
  const worker = catalogMember({ ...helper.worker, name: helper.name }, lookup, unnamed);
  const uses = usedResources([{ label: helper.name, uses: worker.uses }]);
  const entry: FileHelper = { ...worker, ...catalogDetails(meta, uses) };
  return { text: catalogFile({ helpers: [entry] }), fileName: `${meta.id.trim()}.helper.json`, uses, unnamed: [...unnamed] };
}
