/**
 * A newer version of an installed team or helper: what it changes, and when
 * the person edited theirs since installing, whether to keep it and add the
 * new version beside it (the default) or replace it.
 */
import { useMemo, useState } from "react";
import { PROVIDER_LABELS, type WorkerSlot } from "@thingmaker/contracts";
import { t } from "../i18n";
import { useStore } from "../store";
import { modelName } from "../teamRoles";
import { catalogName, isDefaultCatalog, isEdited, isHelperEdited, teamChanges, versionedName, type CatalogEntry, type TeamChange } from "../catalog";
import { harnessesFor, planHelperInstall, planInstall, resolveHelperInstall, resolveInstall } from "../catalogInstall";
import type { ResourceMember } from "../memberResourceDependencies";
import { teamUses, type FileWorker, type ResourceNames } from "../teamFile";
import { CatalogDialog } from "./CatalogDialog";
import { MemberList, leftOut, type MemberChoices } from "./CatalogInstall";
import { errorText, useInstallContext, useResourceCatalogs } from "./catalogShared";

function ChangeLine({ change }: { change: TeamChange }) {
  const catalogs = useStore((s) => s.providerModels);
  const model = (provider: WorkerSlot["provider"] | undefined, id: string | undefined) => (id ? (provider ? (modelName(catalogs, provider, id) ?? id) : id) : t("default"));
  switch (change.kind) {
    case "added": {
      const worker: FileWorker = change.worker;
      return (
        <li>
          <span aria-hidden="true" className="catalog-mark-add">+</span> {t("New helper")} <strong>{change.member}</strong> · {[PROVIDER_LABELS[worker.provider], worker.model && model(worker.provider, worker.model), worker.effort].filter(Boolean).join(" · ")}
        </li>
      );
    }
    case "removed":
      return (
        <li>
          <span aria-hidden="true" className="catalog-mark-remove">−</span> {t("{member} leaves the team", { member: change.member })}
        </li>
      );
    case "provider":
      return (
        <li>
          <span aria-hidden="true">~</span> {t("{member} moves from {from} to {to}", { member: change.member, from: PROVIDER_LABELS[change.from as WorkerSlot["provider"]] ?? change.from, to: PROVIDER_LABELS[change.to as WorkerSlot["provider"]] ?? change.to })}
        </li>
      );
    case "model":
      return (
        <li>
          <span aria-hidden="true">~</span> {t("{member}’s model: {from} → {to}", { member: change.member, from: model(undefined, change.from), to: model(undefined, change.to) })}
        </li>
      );
    case "effort":
      return (
        <li>
          <span aria-hidden="true">~</span> {t("{member}’s effort: {from} → {to}", { member: change.member, from: change.from ?? t("default"), to: change.to ?? t("default") })}
        </li>
      );
    case "note":
      return (
        <li>
          <span aria-hidden="true">~</span> {t("When to use {member}", { member: change.member })}
        </li>
      );
    case "prompt":
      return (
        <li>
          <span aria-hidden="true">~</span> {t("{member}’s instructions", { member: change.member })}
        </li>
      );
    case "requires":
      return (
        <li>
          <span aria-hidden="true" className="catalog-warn">!</span> {change.resource === "skill" ? t("Now uses the skill {name}", { name: change.name }) : t("Now uses the MCP server {name}", { name: change.name })}
        </li>
      );
  }
}

export function CatalogUpdate({ entry, targetId, onClose }: { entry: CatalogEntry; targetId: string; onClose: () => void }) {
  const preset = useStore((s) => (entry.kind === "team" ? s.teamPresets.find((item) => item.id === targetId) : undefined));
  const helper = useStore((s) => (entry.kind === "helper" ? s.helperPresets.find((item) => item.id === targetId) : undefined));
  const status = useStore((s) => s.catalogs?.find((catalog) => catalog.source.id === entry.catalogId));
  const installCatalogTeam = useStore((s) => s.installCatalogTeam);
  const replaceWithCatalogTeam = useStore((s) => s.replaceWithCatalogTeam);
  const installCatalogHelper = useStore((s) => s.installCatalogHelper);
  const replaceWithCatalogHelper = useStore((s) => s.replaceWithCatalogHelper);
  const dismissCatalogUpdate = useStore((s) => s.dismissCatalogUpdate);
  const current = preset ?? (helper ? { name: helper.name, orchestrator: helper.worker, combo: { workers: [], nativeSubagents: false }, source: helper.source } : undefined);
  const next = entry.team ?? (entry.helper ? { orchestrator: entry.helper, combo: { workers: [], nativeSubagents: false } } : undefined);
  const members = useMemo(() => [...(current ? [current.orchestrator, ...current.combo.workers] : []), ...(next ? [next.orchestrator, ...next.combo.workers] : [])], [current, next]);
  const { catalogs: resourceCatalogs } = useResourceCatalogs(harnessesFor(members));
  const context = useInstallContext(entry.catalogId, resourceCatalogs);
  const edited = preset ? isEdited(preset) : helper ? isHelperEdited(helper) : false;
  const [keep, setKeep] = useState(true);
  const [choices, setChoices] = useState<MemberChoices>({});
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  if (!current || !next) return null;
  const lead = entry.kind === "team" ? t("Lead") : current.name;
  const lookup = (member: ResourceMember) => {
    const harness = harnessesFor([member])[0];
    return harness ? resourceCatalogs?.[harness] : undefined;
  };
  const used = teamUses(current, lookup, lead).uses;
  const currentUses: ResourceNames = { skills: used.filter((use) => use.kind === "skill").map((use) => use.name), mcps: used.filter((use) => use.kind === "mcp").map((use) => use.name) };
  const changes = teamChanges(current, next, currentUses, lead);
  const prompts = changes.filter((change): change is Extract<TeamChange, { kind: "prompt" }> => change.kind === "prompt");
  const name = status ? catalogName(status) : (current.source?.catalogName ?? entry.catalogId);
  const copyName = versionedName(current.name, entry.version);

  const update = async () => {
    setBusy(true);
    setProblem(null);
    try {
      const addNew = edited && keep;
      if (entry.team && preset) {
        const team = resolveInstall(entry.team, context, leftOut(choices));
        const saved = addNew ? await installCatalogTeam(entry, team, copyName) : await replaceWithCatalogTeam(preset.id, entry, team);
        if (!saved) throw new Error(t("The team could not be saved."));
      } else if (entry.helper && helper) {
        const worker = resolveHelperInstall(entry.helper, context);
        const saved = addNew ? await installCatalogHelper(entry, worker, copyName) : await replaceWithCatalogHelper(helper.id, entry, worker);
        if (!saved) throw new Error(t("The helper could not be saved."));
      }
      onClose();
    } catch (error) {
      setProblem(errorText(error));
      setBusy(false);
    }
  };

  return (
    <CatalogDialog
      busy={busy}
      footer={
        <>
          <button
            className="button"
            disabled={busy}
            onClick={() => {
              void dismissCatalogUpdate(targetId, entry.version);
              onClose();
            }}
            type="button"
          >
            {t("Don’t remind me about v{version}", { version: entry.version })}
          </button>
          <span className="composer-spacer" />
          <button className="button" disabled={busy} onClick={onClose} type="button">
            {t("Not now")}
          </button>
          <button className="button button-primary" disabled={busy || resourceCatalogs === null} onClick={() => void update()} type="button">
            {busy ? t("Updating…") : t("Update")}
          </button>
        </>
      }
      onClose={onClose}
      title={t("Update “{name}” to v{version}", { name: current.name, version: entry.version })}
      wide
    >
      <p className="small muted">
        {t("You have v{version}", { version: current.source?.version ?? "?" })} · {t("from")} {name}
        {status && isDefaultCatalog(status) ? ` ${t("(default)")}` : ""}
      </p>
      <section aria-label={t("What changes")} className="catalog-section">
        <h3>{t("What changes")}</h3>
        {changes.length === 0 ? (
          <p className="small muted">{t("Nothing in the team itself changes; only its catalog details.")}</p>
        ) : (
          <ul className="catalog-changes">
            {changes.map((change, index) => (
              <ChangeLine change={change} key={index} />
            ))}
          </ul>
        )}
        {prompts.map((change) => (
          <div className="catalog-diff" key={change.member}>
            <span className="small muted">{t("{member} · instructions", { member: change.member })}</span>
            <pre>
              {change.lines.map((line, index) => (
                <span className={line.op === "+" ? "catalog-diff-add" : line.op === "-" ? "catalog-diff-remove" : ""} key={index}>
                  {`${line.op === " " ? " " : line.op === "+" ? "+" : "−"} ${line.text}\n`}
                </span>
              ))}
            </pre>
          </div>
        ))}
      </section>
      {(entry.team || entry.helper) && (
        <MemberList canLeaveOut={entry.kind === "team"} choices={choices} members={entry.team ? planInstall(entry.team, context).members : planHelperInstall(entry.helper!, context).members} onChoices={setChoices} />
      )}
      {edited && (
        <section aria-labelledby="catalog-yours" className="catalog-section">
          <h3 id="catalog-yours">{t("Your changes")}</h3>
          <p className="small muted">{entry.kind === "team" ? t("You edited this team after installing it.") : t("You edited this helper after installing it.")}</p>
          <div aria-labelledby="catalog-yours" className="catalog-choices" role="radiogroup">
            <label className="catalog-choice">
              <input checked={keep} name="catalog-keep" onChange={() => setKeep(true)} type="radio" />
              <span>
                <strong>{t("Keep my team and add v{version} as a new team", { version: entry.version })}</strong>
                <br />
                <span className="small muted">{t("Yours stays as you left it. The new one is called “{name}”.", { name: copyName })}</span>
              </span>
            </label>
            <label className="catalog-choice">
              <input checked={!keep} name="catalog-keep" onChange={() => setKeep(false)} type="radio" />
              <span>
                <strong>{t("Replace my team with v{version}", { version: entry.version })}</strong>
                <br />
                <span className="small muted">{t("Your changes are lost. Projects that use this team as their default keep using it.")}</span>
              </span>
            </label>
          </div>
        </section>
      )}
      {problem && (
        <p className="small catalog-warn" role="alert">
          {problem}
        </p>
      )}
    </CatalogDialog>
  );
}
