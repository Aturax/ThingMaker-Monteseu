/**
 * Installing a team or helper from a catalog: mapping what its author named
 * onto this computer. Pure functions, apart from `loadResourceCatalogs`.
 *
 * Skills and MCP servers come by name and are looked up in each member's
 * provider's member-resources catalog: one this computer has goes into the
 * member's `resources` by id; one it lacks waits in `wanted`, so the team
 * still starts and gets it once one of that name appears. A model the
 * account does not offer falls back to the provider's default. A provider
 * that is not set up or signed in is kept for later, or the helper is left
 * out; a team cannot be installed without its lead. Agent chat starts at the
 * default.
 */
import { PROVIDER_LABELS, type CatalogItem, type Combo, type MemberResourceCatalog, type MemberResourceEntry, type MemberResourceSelection, type OrchestratorChoice, type Provider, type ProviderModel, type TeamPreset, type WorkerSlot } from "@thingmaker/contracts";
import { t } from "./i18n";
import { resourceHarness, type ResourceHarness } from "./memberResourceDependencies";
import type { FileHelper, FileLead, FileWorker, Requirement, ResourceNames, TeamFileEntry } from "./teamFile";

export type ResourceCatalogs = Partial<Record<ResourceHarness, MemberResourceCatalog>>;

/** What installing is checked against. */
export type InstallContext = {
  /** Member-resources catalogs, by harness (see `resourceHarness`). */
  resourceCatalogs: ResourceCatalogs;
  /** Each provider's models for the active account; absent when not loaded. */
  providerModels: Partial<Record<Provider, ProviderModel[]>>;
  /** Providers set up and signed in on this computer. */
  usable: readonly Provider[];
  /** What the same catalog carries, to offer its skills. */
  catalogItems?: readonly CatalogItem[];
  /** Skills just installed from the catalog, by name, with their member-resource id. */
  installedSkills?: Readonly<Record<string, string>>;
};

export type MemberRef = "lead" | number;

/** One member as it will be on this computer. */
export type MemberPlan = {
  ref: MemberRef;
  label: string;
  provider: Provider;
  /** What the file asked for. */
  askedModel?: string;
  askedEffort?: string;
  /** What it gets here; absent model is the provider's default. */
  model?: string;
  effort?: string;
  status: "ok" | "modelFallback" | "providerMissing";
};

/** A skill or MCP server the team uses, and where it stands here. */
export type ResourceRow = {
  kind: "skill" | "mcp";
  name: string;
  members: string[];
  status: "available" | "missing" | "inCatalog" | "unsupported";
  hint?: string;
  /** The catalog's skill folder, when it carries a missing skill. */
  skillPath?: string;
};

export type InstallPlan = { members: MemberPlan[]; resources: ResourceRow[] };

const same = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "accent" }) === 0;

/** The entry a name stands for in a catalog: one that is available first. */
export function findResource(catalog: MemberResourceCatalog | undefined, kind: "skill" | "mcp", name: string): MemberResourceEntry | undefined {
  const matches = (catalog?.entries ?? []).filter((entry) => entry.kind === kind && same(entry.name, name));
  return matches.find((entry) => entry.available);
}

/** The harnesses whose member-resources catalogs installing this needs. */
export function harnessesFor(members: ReadonlyArray<{ provider: Provider; model?: string }>): ResourceHarness[] {
  return [...new Set(members.map((member) => resourceHarness(member.provider, member.model)).filter((harness): harness is ResourceHarness => harness !== null))];
}

export function membersOf(entry: Pick<TeamFileEntry, "orchestrator" | "combo">): Array<FileLead | FileWorker> {
  return [entry.orchestrator, ...entry.combo.workers];
}

/** Loads the member-resources catalogs for these harnesses (user scope). One that fails is left out. */
export async function loadResourceCatalogs(harnesses: readonly ResourceHarness[], load: (workspaceId: string | null, provider: Provider, local?: boolean) => Promise<MemberResourceCatalog>): Promise<ResourceCatalogs> {
  const found = await Promise.all(
    harnesses.map(async (harness) => {
      const [provider, local] = harness.startsWith("local:") ? [harness.slice(6) as Provider, true] : [harness as Provider, false];
      try {
        return [harness, await (local ? load(null, provider, true) : load(null, provider))] as const;
      } catch {
        return null;
      }
    }),
  );
  return Object.fromEntries(found.filter((entry) => entry !== null));
}

/** A local member with no model (catalog files leave local model names out) gets the first local agent here. */
function localModel(member: { provider: Provider; model?: string }, ctx: InstallContext): string | undefined {
  if (member.provider !== "local" || member.model) return member.model;
  return ctx.providerModels.local?.find((model) => model.id.startsWith("@agent/"))?.id;
}

function planMember(member: FileLead | FileWorker, ref: MemberRef, ctx: InstallContext): MemberPlan {
  const label = ref === "lead" ? t("Lead") : (member as FileWorker).name;
  const base = { ref, label, provider: member.provider, ...(member.model ? { askedModel: member.model } : {}), ...(member.effort ? { askedEffort: member.effort } : {}) };
  const effort = member.effort ? { effort: member.effort } : {};
  if (!ctx.usable.includes(member.provider)) {
    const model = member.model ? { model: member.model } : {};
    return { ...base, ...model, ...effort, status: "providerMissing" };
  }
  const models = ctx.providerModels[member.provider];
  const wanted = localModel(member, ctx);
  if (!wanted || !models || models.length === 0 || models.some((model) => model.id === wanted)) return { ...base, ...(wanted ? { model: wanted } : {}), ...effort, status: "ok" };
  // Not on this account: the provider's default model, keeping the effort only when that model has it.
  const fallback = models.find((model) => model.isDefault) ?? models[0];
  const keepEffort = member.effort && fallback?.efforts.includes(member.effort) ? { effort: member.effort } : {};
  return { ...base, ...keepEffort, status: "modelFallback" };
}

function rowStatus(kind: "skill" | "mcp", name: string, harness: ResourceHarness | null, ctx: InstallContext): Pick<ResourceRow, "status" | "skillPath"> {
  if (!harness) return { status: "unsupported" };
  if (findResource(ctx.resourceCatalogs[harness], kind, name) || (kind === "skill" && ctx.installedSkills?.[name])) return { status: "available" };
  if (kind === "skill") {
    const carried = ctx.catalogItems?.find((item) => item.kind === "skill" && item.skill && same(item.skill.name, name));
    if (carried) return { status: "inCatalog", skillPath: carried.path };
  }
  return { status: "missing" };
}

/** Rank so a resource reads as its worst case across the members that use it. */
const RANK: Record<ResourceRow["status"], number> = { available: 0, unsupported: 1, inCatalog: 2, missing: 3 };

function planResources(members: ReadonlyArray<{ member: FileLead | FileWorker; label: string; plan: MemberPlan }>, requires: readonly Requirement[] | undefined, ctx: InstallContext): ResourceRow[] {
  const rows = new Map<string, ResourceRow>();
  for (const { member, label, plan } of members) {
    const harness = resourceHarness(member.provider, plan.model);
    for (const [kind, names] of [["skill", member.uses?.skills ?? []], ["mcp", member.uses?.mcps ?? []]] as const) {
      for (const name of names) {
        const key = `${kind}:${name.toLowerCase()}`;
        const status = rowStatus(kind, name, harness, ctx);
        const row = rows.get(key);
        if (!row) {
          const hint = requires?.find((requirement) => requirement.kind === kind && same(requirement.name, name))?.hint;
          rows.set(key, { kind, name, members: [label], ...status, ...(hint ? { hint } : {}) });
          continue;
        }
        if (!row.members.includes(label)) row.members.push(label);
        if (RANK[status.status] > RANK[row.status]) Object.assign(row, status);
      }
    }
  }
  // A requirement no member names still shows, as the author listed it.
  for (const requirement of requires ?? []) {
    const key = `${requirement.kind}:${requirement.name.toLowerCase()}`;
    if (rows.has(key)) continue;
    const harnesses = harnessesFor(members.map(({ member, plan }) => ({ provider: member.provider, ...(plan.model ? { model: plan.model } : {}) })));
    const available = harnesses.some((harness) => findResource(ctx.resourceCatalogs[harness], requirement.kind, requirement.name));
    const status = available ? { status: "available" as const } : rowStatus(requirement.kind, requirement.name, harnesses[0] ?? null, ctx);
    rows.set(key, { kind: requirement.kind, name: requirement.name, members: [], ...status, ...(requirement.hint ? { hint: requirement.hint } : {}) });
  }
  return [...rows.values()].sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name));
}

/** What installing this team would do here: each member, and each resource it uses. */
export function planInstall(entry: Pick<TeamFileEntry, "orchestrator" | "combo" | "requires">, ctx: InstallContext): InstallPlan {
  const members = [
    { member: entry.orchestrator, label: t("Lead"), plan: planMember(entry.orchestrator, "lead", ctx) },
    ...entry.combo.workers.map((worker, index) => ({ member: worker, label: worker.name, plan: planMember(worker, index, ctx) })),
  ];
  return { members: members.map(({ plan }) => plan), resources: planResources(members, entry.requires, ctx) };
}

/** The same for a saved helper. */
export function planHelperInstall(helper: FileHelper, ctx: InstallContext): InstallPlan {
  const plan = planMember(helper, 0, ctx);
  return { members: [plan], resources: planResources([{ member: helper, label: helper.name, plan }], helper.requires, ctx) };
}

/** A member's resources: names it has here by id, the rest in `wanted`. */
function resolveResources(uses: ResourceNames | undefined, harness: ResourceHarness | null, ctx: InstallContext): { resources?: MemberResourceSelection; wanted?: ResourceNames } {
  if (!uses) return {};
  if (!harness) return uses.skills.length + uses.mcps.length > 0 ? { wanted: { skills: [...uses.skills], mcps: [...uses.mcps] } } : {};
  const catalog = ctx.resourceCatalogs[harness];
  const resources: MemberResourceSelection = { skills: [], mcps: [] };
  const wanted: ResourceNames = { skills: [], mcps: [] };
  for (const name of uses.skills) {
    const id = findResource(catalog, "skill", name)?.id ?? ctx.installedSkills?.[name];
    if (id) resources.skills.push(id);
    else wanted.skills.push(name);
  }
  for (const name of uses.mcps) {
    const id = findResource(catalog, "mcp", name)?.id;
    if (id) resources.mcps.push(id);
    else wanted.mcps.push(name);
  }
  resources.skills = [...new Set(resources.skills)];
  resources.mcps = [...new Set(resources.mcps)];
  return { resources, ...(wanted.skills.length + wanted.mcps.length > 0 ? { wanted } : {}) };
}

function resolveMember<T extends FileLead | FileWorker>(member: T, plan: MemberPlan, ctx: InstallContext): Omit<T, "uses" | "model" | "effort" | "resources" | "wanted" | "catalog" | "requires"> & { model?: string; effort?: string; resources?: MemberResourceSelection; wanted?: ResourceNames } {
  const { uses, model: _model, effort: _effort, resources: _resources, wanted: _wanted, catalog: _catalog, requires: _requires, ...rest } = member as T & { catalog?: unknown; requires?: unknown };
  return {
    ...rest,
    ...(plan.model ? { model: plan.model } : {}),
    ...(plan.effort ? { effort: plan.effort } : {}),
    ...resolveResources(uses, resourceHarness(member.provider, plan.model), ctx),
  };
}

/**
 * The team as it is saved here. `leaveOut` holds the helpers (by index) the
 * person chose to leave out because their provider is not set up. Agent chat
 * is the default whatever the file said.
 */
export function resolveInstall(entry: Pick<TeamFileEntry, "orchestrator" | "combo" | "requires">, ctx: InstallContext, leaveOut: ReadonlySet<number> = new Set()): { orchestrator: OrchestratorChoice; combo: Combo } {
  const plan = planInstall(entry, ctx);
  const planOf = (ref: MemberRef) => plan.members.find((member) => member.ref === ref)!;
  return {
    orchestrator: resolveMember(entry.orchestrator, planOf("lead"), ctx) as OrchestratorChoice,
    combo: {
      workers: entry.combo.workers.flatMap((worker, index) => (leaveOut.has(index) ? [] : [{ ...(resolveMember(worker, planOf(index), ctx) as WorkerSlot), capabilities: [...worker.capabilities] }])),
      nativeSubagents: entry.combo.nativeSubagents,
    },
  };
}

/** A catalog helper as it is saved here. */
export function resolveHelperInstall(helper: FileHelper, ctx: InstallContext): WorkerSlot {
  const plan = planMember(helper, 0, ctx);
  return { ...(resolveMember(helper, plan, ctx) as WorkerSlot), capabilities: [...helper.capabilities] };
}

/** How many skills and MCP servers a team uses that this computer lacks, for a catalog card. */
export function missingCount(entry: Pick<TeamFileEntry, "orchestrator" | "combo" | "requires">, ctx: InstallContext): { skills: number; mcps: number } {
  const rows = planInstall(entry, ctx).resources.filter((row) => row.status === "missing" || row.status === "inCatalog");
  return { skills: rows.filter((row) => row.kind === "skill").length, mcps: rows.filter((row) => row.kind === "mcp").length };
}

/** The line under a member: why it differs from what the file asked for. */
export function memberIssue(plan: MemberPlan, models: ProviderModel[] | undefined): string | null {
  const provider = PROVIDER_LABELS[plan.provider];
  if (plan.status === "providerMissing") return plan.ref === "lead" ? t("{provider} isn’t set up and signed in on this computer. This team needs it to lead.", { provider }) : t("{provider} isn’t set up and signed in on this computer", { provider });
  if (plan.status === "modelFallback") return t("{model} isn’t on your {provider} plan. It uses the {provider} default model.", { model: models?.find((model) => model.id === plan.askedModel)?.name ?? plan.askedModel ?? "", provider });
  return null;
}

// ---------------------------------------------------------------------------
// Resources that arrive later
// ---------------------------------------------------------------------------

/**
 * Moves each name a member waits for that has appeared into its
 * `resources`. Returns the same member when nothing changed. A member with
 * no selection (one that cannot take one) is left as it is.
 */
export function attachWanted<T extends WorkerSlot | OrchestratorChoice>(member: T, catalogs: ResourceCatalogs): T {
  if (!member.wanted || !member.resources) return member;
  const harness = resourceHarness(member.provider, member.model);
  const catalog = harness ? catalogs[harness] : undefined;
  if (!catalog) return member;
  const resources = { ...member.resources, skills: [...member.resources.skills], mcps: [...member.resources.mcps] };
  const wanted: ResourceNames = { skills: [], mcps: [] };
  let moved = false;
  for (const [kind, key] of [["skill", "skills"], ["mcp", "mcps"]] as const) {
    for (const name of member.wanted[key]) {
      const found = findResource(catalog, kind, name);
      if (found) {
        if (!resources[key].includes(found.id)) resources[key].push(found.id);
        moved = true;
      } else wanted[key].push(name);
    }
  }
  if (!moved) return member;
  const { wanted: _wanted, ...rest } = member;
  return { ...rest, resources, ...(wanted.skills.length + wanted.mcps.length > 0 ? { wanted } : {}) } as T;
}

/** The same across a team; the same team when nothing changed. */
export function attachWantedToTeam<T extends Pick<TeamPreset, "orchestrator" | "combo">>(preset: T, catalogs: ResourceCatalogs): T {
  const orchestrator = attachWanted(preset.orchestrator, catalogs);
  const workers = preset.combo.workers.map((worker) => attachWanted(worker, catalogs));
  if (orchestrator === preset.orchestrator && workers.every((worker, index) => worker === preset.combo.workers[index])) return preset;
  return { ...preset, orchestrator, combo: { ...preset.combo, workers } };
}

/** Whether any member of a team waits for a resource. */
export function waitsForResources(preset: Pick<TeamPreset, "orchestrator" | "combo">): boolean {
  return [preset.orchestrator, ...preset.combo.workers].some((member) => member.wanted && member.resources && member.wanted.skills.length + member.wanted.mcps.length > 0);
}
