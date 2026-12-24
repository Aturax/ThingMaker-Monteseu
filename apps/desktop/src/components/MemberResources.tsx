import { useEffect, useState } from "react";
import { LOCAL_IMAGES_CONNECTION, PROVIDER_LABELS, isLocalImageModel, localAgentHarness, localModelId, parseLocalModel } from "@thingmaker/contracts";
import type { ImportedSkillsProvider, ImportedSkillsStatus, MemberResourceCatalog, MemberResourceSelection, WorkerSlot } from "@thingmaker/contracts";
import { api } from "../ipc";
import { referencedSkills, resourceGroupLabel, storedSelection } from "../memberResourceDependencies";
import { startReason } from "../startReason";
import { useStore } from "../store";
import { t } from "../i18n";
import { SkillConnections } from "./SkillConnections";
import { Segmented } from "./settings/controls";

const errorText = (failure: unknown) => typeof failure === "object" && failure !== null && "message" in failure ? String(failure.message) : String(failure);
const IMPORT_PROVIDERS: ImportedSkillsProvider[] = ["claude", "codex", "gemini"];

/** Importing a provider's skills into ThingMaker, and importing them again:
 * the copies change only when the person asks here. The previewed workspace
 * adds the plugins installed for that project. */
function ImportedSkillsSetup({ imports, workspaceId, onDone }: { imports: ImportedSkillsStatus[]; workspaceId: string | null; onDone: () => void }) {
  const [busy, setBusy] = useState<ImportedSkillsProvider | null>(null);
  const [failure, setFailure] = useState<{ provider: ImportedSkillsProvider; message: string } | null>(null);
  const setup = (provider: ImportedSkillsProvider) => {
    setBusy(provider);
    setFailure(null);
    void api.importedSkillsSetup(provider, workspaceId).then(
      (status) => { if (status.problem) setFailure({ provider, message: status.problem }); onDone(); },
      (error: unknown) => setFailure({ provider, message: errorText(error) }),
    ).finally(() => setBusy(null));
  };
  return <section className="imported-skills" aria-label={t("Imported skills")}>
    <p className="small muted">{t("Import a provider's skills to select ThingMaker's copies here instead of the provider's own. The copies change only when you import again.")}</p>
    {IMPORT_PROVIDERS.map((provider) => {
      const status = imports.find((entry) => entry.provider === provider);
      const problem = failure?.provider === provider ? failure.message : status?.problem;
      return <div className="row wrap" key={provider} role="group" aria-label={PROVIDER_LABELS[provider]}>
        <strong>{PROVIDER_LABELS[provider]}</strong>
        <span className="small muted">{status?.imported
          ? t("{count} skills imported · last import {time}", { count: status.skills, time: status.syncedAt ? new Date(status.syncedAt).toLocaleString() : t("never") })
          : t("Not set up")}</span>
        {status?.imported && status.outdated > 0 && <span className="small">{t("{count} changed since then", { count: status.outdated })}</span>}
        <button className="button button-small" disabled={busy !== null} type="button" onClick={() => setup(provider)}>{busy === provider ? t("Importing…") : status?.imported ? t("Import again") : t("Set up")}</button>
        {problem && <span className="small" role="alert">{problem}</span>}
      </div>;
    })}
  </section>;
}

/** The workspace is a preview: saved references resolve against the actual
 * job workspace at launch. Selecting a group is a snapshot, never a wildcard. */
export function MemberResources({ worker, onChange, initialWorkspace = "" }: { initialWorkspace?: string; worker: WorkerSlot; onChange: (worker: WorkerSlot) => void }) {
  const workspaces = useStore((s) => s.workspaces);
  const account = useStore((s) => `${s.accounts.claude?.find((entry) => entry.active)?.id ?? ""}:${s.accounts.codex?.find((entry) => entry.active)?.id ?? ""}`);
  const [workspaceId, setWorkspaceId] = useState(initialWorkspace);
  const [refresh, setRefresh] = useState(0);
  const [catalog, setCatalog] = useState<MemberResourceCatalog | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [search, setSearch] = useState("");
  const [tab, setTab] = useState<"skills" | "mcps">("skills");
  const localHarness = worker.provider === "local" ? localAgentHarness(worker.model) : undefined;
  const models = useStore((s) => s.providerModels.local);
  const loadModels = useStore((s) => s.loadProviderModels);
  const harness = localHarness ?? worker.provider;
  const supported = harness === "claude" || harness === "codex" || harness === "gemini";
  // Known before asking the host; the rest of its reasons come with the catalog.
  const ownAccount = harness === "gemini" && worker.accountId !== undefined && worker.accountId !== "default";
  const custom = worker.resources !== undefined;
  // Local Models' list says whether pictures can be made here: it holds the
  // installed image models once image generation is set up.
  useEffect(() => {
    if ((localHarness || supported) && !models) void loadModels("local");
  }, [localHarness, supported, models, loadModels]);
  const images = models?.some((model) => isLocalImageModel(model.id)) ?? false;
  // A local agent's own model already fills this computer's memory: it gets
  // Local images only when ticked.
  // Gemini's inherited workers do not have them.
  const imagesByDefault = images && supported && !localHarness && harness !== "gemini";

  useEffect(() => {
    if (!supported || !custom) return;
    let cancelled = false;
    setCatalog(null);
    setError(null);
    const preview = localHarness ? api.memberResources(workspaceId || null, harness, true) : api.memberResources(workspaceId || null, harness);
    void preview.then(
      (value) => { if (!cancelled) setCatalog(value); },
      (failure: unknown) => { if (!cancelled) setError(errorText(failure)); },
    );
    return () => { cancelled = true; };
  }, [workspaceId, refresh, supported, custom, account, harness, localHarness]);

  if (!supported && !custom) return null;
  // Custom starts with Local images ticked where it is on by default, asked
  // first when the list of local models has not arrived yet.
  const startCustom = async () => {
    const list = models ?? await loadModels("local");
    const on = supported && !localHarness && harness !== "gemini" && list.some((model) => isLocalImageModel(model.id));
    patch({ skills: [], mcps: on ? [LOCAL_IMAGES_CONNECTION] : [] });
  };
  const inherit = () => {
    const { resources: _resources, ...rest } = worker;
    onChange(rest);
  };
  const selection = worker.resources ?? { skills: [], mcps: [] };
  const patch = (next: MemberResourceSelection) => onChange({ ...worker, resources: storedSelection(next) });
  const kind = tab === "skills" ? "skill" : "mcp";
  const visible = (catalog?.entries ?? []).filter((entry) => entry.kind === kind && `${entry.name} ${entry.description} ${entry.group} ${entry.source ?? ""} ${entry.target ?? ""}`.toLowerCase().includes(search.toLowerCase()));
  const groups = [...new Set(visible.map((entry) => entry.group))].sort();
  // What the ticked skills refer to is derived on every render and never
  // stored. It is loaded only when this member's selection asks for it.
  const { included, removed } = referencedSkills(catalog?.entries ?? [], selection);
  const effective = { ...selection, skills: [...selection.skills, ...included.keys()] };
  const refers = (catalog?.entries ?? []).some((entry) => selection.skills.includes(entry.id) && (entry.skillDependencies ?? []).length > 0);
  const without = (id: string) => (selection.excludedSkills ?? []).filter((entry) => entry !== id);
  const names = new Map(catalog?.entries.map((entry) => [entry.id, entry.name]));
  const nameList = (ids: string[]) => ids.map((id) => names.get(id) ?? id).join(", ");
  const known = new Set(catalog?.entries.map((entry) => entry.id));
  const missing = catalog ? [...selection.skills, ...selection.mcps].filter((id) => !known.has(id)) : [];

  return (
    <section className="member-resources" aria-label={t("Skills and connections")}>
      <div className="row wrap">
        {localHarness && <label>{t("Harness")} <select className="input" value={localHarness} onChange={(event) => onChange({
          ...worker, model: localModelId("agent", parseLocalModel(worker.model).name, event.target.value === "codex" ? "codex" : "claude"),
        })}>
          {(["claude", "codex"] as const).filter((id) => id === localHarness ||
            models?.some((model) => model.id === localModelId("agent", parseLocalModel(worker.model).name, id)))
            .map((id) => <option key={id} value={id}>{id === "codex" ? "Codex" : "Claude Code"}</option>)}
        </select></label>}
        <strong>{t("Skills and connections")}</strong>
        <select className="input" aria-label={t("Resource mode")} value={custom ? "custom" : "inherit"} onChange={(event) => event.target.value === "inherit" ? inherit() : void startCustom()}>
          <option value="inherit">{t("Inherit configuration")}</option>
          <option value="custom" disabled={!supported}>{t("Custom selection")}</option>
        </select>
      </div>
      {!supported && <p role="alert">{t("This selection requires Claude Code, Codex or Gemini. Restore inherited configuration to use another provider.")}</p>}
      {imagesByDefault && !custom && <p className="small muted">{t("Includes Local images: this agent can make pictures on this computer. To leave it out, choose Custom selection and untick it.")}</p>}
      {custom && supported && <>
        <p className="small muted">{t("Only checked resources are available to this member. An empty selection enables none. The internal team connection stays available.")}</p>
        <label className="field">{t("Preview project")}
          <select className="input" value={workspaceId} onChange={(event) => setWorkspaceId(event.target.value)}>
            <option value="">{t("User resources only")}</option>
            {workspaces.map((workspace) => <option key={workspace.id} value={workspace.id}>{workspace.displayPath || workspace.canonicalRoot}</option>)}
          </select>
        </label>
        <div className="row wrap">
          <Segmented label={t("Resource type")} value={tab} onChange={setTab} choices={[{ value: "skills", label: `${t("Skills")} · ${effective.skills.length}` }, { value: "mcps", label: `MCPs · ${selection.mcps.length}` }]} />
          <button className="button button-small" onClick={() => setRefresh((value) => value + 1)} type="button">{t("Refresh")}</button>
          <input className="input" aria-label={t("Search resources")} placeholder={t("Search resources")} value={search} onChange={(event) => setSearch(event.target.value)} />
        </div>
        {error && <p role="alert">{error}</p>}
        {(ownAccount || catalog?.problem) && <p role="alert">{ownAccount ? t("Gemini can use custom member resources only on the default Antigravity account.") : startReason(catalog!.problem!)}{harness === "gemini" && ` ${t("Your selection is kept, but this member cannot start until this is solved.")}`}</p>}
        {catalog && tab === "skills" && catalog.imports && <ImportedSkillsSetup imports={catalog.imports} workspaceId={workspaceId || null} onDone={() => setRefresh((value) => value + 1)} />}
        {catalog && <SkillConnections catalog={catalog} selection={effective} onChange={(next) => patch({ ...selection, mcps: next.mcps })} />}
        {!catalog && !error && <p className="small muted">{t("Loading resources…")}</p>}
        {catalog && tab === "skills" && (refers || selection.referencedSkills) && <label className="check small">
          <input type="checkbox" checked={selection.referencedSkills === true} onChange={(event) => patch({ ...selection, referencedSkills: event.target.checked })} />
          {t("Also load the skills that the selected ones refer to")}
          <span className="muted">{selection.referencedSkills ? t("Each one says below which skill brings it in, and can be left out.") : t("Off: this member loads only what is ticked.")}</span>
        </label>}
        {missing.length > 0 && <div role="alert"><p>{t("Some selected resources are missing from this preview. They must be available in the task's project before this member can start.")}</p>{missing.map((id) => <label className="member-resource" key={id}><input type="checkbox" checked onChange={() => patch({ ...selection, skills: selection.skills.filter((entry) => entry !== id), mcps: selection.mcps.filter((entry) => entry !== id) })} />{id}</label>)}</div>}
        <div className="member-resource-list">
          {groups.map((group) => {
            const entries = visible.filter((entry) => entry.group === group);
            const available = entries.filter((entry) => entry.available).map((entry) => entry.id);
            const all = available.length > 0 && available.every((id) => selection[tab].includes(id));
            return <details key={group} open>
              <summary>{resourceGroupLabel(group)} · {entries.length}</summary>
              <button className="button button-small" disabled={available.length === 0} type="button" onClick={() => patch({ ...selection, [tab]: all ? selection[tab].filter((id) => !available.includes(id)) : [...new Set([...selection[tab], ...available])] })}>{all ? t("Deselect group") : t("Select group")}</button>
              {entries.map((entry) => {
                const explicit = selection[tab].includes(entry.id);
                const includedBy = explicit || tab !== "skills" ? undefined : included.get(entry.id);
                const removedFrom = explicit || tab !== "skills" ? undefined : removed.get(entry.id);
                const dependencies = entry.skillDependencies ?? [];
                // Unticking a skill that only came along leaves it out; ticking one makes it the person's own pick.
                const toggle = (checked: boolean) => checked ? patch({ ...selection, [tab]: [...selection[tab], entry.id], ...(tab === "skills" ? { excludedSkills: without(entry.id) } : {}) })
                  : includedBy ? patch({ ...selection, excludedSkills: [...without(entry.id), entry.id] })
                  : patch({ ...selection, [tab]: selection[tab].filter((id) => id !== entry.id) });
                return <label className={`member-resource ${entry.available ? "" : "muted"}`} key={entry.id}>
                  <input type="checkbox" aria-label={entry.name} checked={explicit || includedBy !== undefined} disabled={!entry.available && !explicit} onChange={(event) => toggle(event.target.checked)} />
                  <span><strong>{entry.name}</strong>{entry.source && <span className="small muted">{entry.source}</span>}{entry.target && <span className="small muted">{entry.target}</span>}<span className="small muted">{entry.problem ? startReason(entry.problem) : entry.description}</span>
                    {entry.duplicateOf && <span className="small muted">{t("Same skill as ThingMaker's own copy")}</span>}
                    {dependencies.length > 0 && <span className="small muted">{t("Uses {skills}", { skills: nameList(dependencies) })}</span>}
                    {includedBy && <span className="small muted">{t("Included by {skills}", { skills: nameList(includedBy) })} <button className="link" type="button" onClick={() => patch({ ...selection, skills: [...selection.skills, entry.id] })}>{t("Keep selected")}</button> <button className="link" type="button" onClick={() => toggle(false)}>{t("Leave out")}</button></span>}
                    {removedFrom && <span className="small muted">{t("Left out. {skills} refers to it.", { skills: nameList(removedFrom) })} <button className="link" type="button" onClick={() => patch({ ...selection, excludedSkills: without(entry.id) })}>{t("Include again")}</button></span>}
                  </span>
                </label>;
              })}
            </details>;
          })}
          {catalog && visible.length === 0 && <p className="small muted">{t("No matching resources.")}</p>}
        </div>
        <p className="small muted">{t("Changes apply to new tasks. Files, terminal access and plugin hooks are controlled separately.")}</p>
        <details><summary className="small muted">{t("Pilot scope")}</summary>{catalog?.notes.map((note) => <p className="small muted" key={note}>{note}</p>)}</details>
      </>}
    </section>
  );
}
