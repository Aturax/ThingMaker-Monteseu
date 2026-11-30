/**
 * Installing from a catalog, after a preview: each member as it will be on
 * this computer, the skills and MCP servers the team uses and whether this
 * computer has them, every member's instructions to read, and, for any
 * catalog but the default, a confirmation that the person trusts it.
 */
import { useEffect, useMemo, useState } from "react";
import { PROVIDER_LABELS, type CatalogSkillPreview } from "@thingmaker/contracts";
import { api } from "../ipc";
import { t } from "../i18n";
import { useStore } from "../store";
import { modelName } from "../teamRoles";
import { catalogName, isDefaultCatalog, type CatalogEntry } from "../catalog";
import { harnessesFor, loadResourceCatalogs, memberIssue, planHelperInstall, planInstall, resolveHelperInstall, resolveInstall, type InstallPlan, type MemberPlan, type ResourceRow } from "../catalogInstall";
import type { FileWorker } from "../teamFile";
import { CatalogDialog } from "./CatalogDialog";
import { ProviderBadge } from "./ProviderMark";
import { IconAlertCircle, IconCheck } from "./icons";
import { errorText, useInstallContext, useResourceCatalogs } from "./catalogShared";

/** `Lead and Coder`, `Lead, Coder and Artist`. */
export function listNames(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return t("{first} and {last}", { first: names.slice(0, -1).join(", "), last: names[names.length - 1]! });
}

const words = (text: string) => text.split(/\s+/).filter(Boolean).length;

/** `v1.3 by Example Author · from Team repo (default)`. */
export function EntryByline({ entry }: { entry: CatalogEntry }) {
  const status = useStore((s) => s.catalogs?.find((catalog) => catalog.source.id === entry.catalogId));
  const author = entry.team?.catalog?.author ?? entry.helper?.catalog?.author;
  const name = status ? catalogName(status) : entry.catalogId;
  const isDefault = status ? isDefaultCatalog(status) : false;
  return (
    <p className="small muted">
      {author ? t("v{version} by {author}", { version: entry.version, author }) : t("v{version}", { version: entry.version })}
      {" · "}
      {t("from")} <strong>{name}</strong>
      {isDefault ? ` ${t("(default)")}` : t(", a catalog you added")}
    </p>
  );
}

function MemberRow({ plan, choice, onChoice, canLeaveOut }: { plan: MemberPlan; choice: "keep" | "leaveOut"; onChoice: (choice: "keep" | "leaveOut") => void; canLeaveOut: boolean }) {
  const catalogs = useStore((s) => s.providerModels);
  const issue = memberIssue(plan, catalogs[plan.provider]);
  const asked = [PROVIDER_LABELS[plan.provider], modelName(catalogs, plan.provider, plan.askedModel), plan.askedEffort].filter(Boolean).join(" · ");
  return (
    <li className="catalog-member">
      <ProviderBadge provider={plan.provider} />
      <div className="catalog-member-text">
        <span>
          <strong>{plan.label}</strong> · {plan.ref === "lead" ? t("leads") : t("helper")}
        </span>
        <span className="small muted">{asked}</span>
      </div>
      {issue ? (
        <div className="catalog-member-issue">
          <span className="small catalog-warn">
            <IconAlertCircle aria-hidden="true" /> {issue}
          </span>
          {plan.status === "providerMissing" && plan.ref !== "lead" && canLeaveOut && (
            <label className="small">
              {t("Then")}{" "}
              <select className="input" onChange={(event) => onChoice(event.target.value === "leaveOut" ? "leaveOut" : "keep")} value={choice}>
                <option value="keep">{t("Keep it, sign in later")}</option>
                <option value="leaveOut">{t("Leave this helper out for now")}</option>
              </select>
            </label>
          )}
        </div>
      ) : (
        <span className="small catalog-ok">
          <IconCheck aria-hidden="true" /> {t("Available")}
        </span>
      )}
    </li>
  );
}

function ResourceLine({ row, checked, onCheck, catalogId }: { row: ResourceRow; checked: boolean; onCheck: (checked: boolean) => void; catalogId: string }) {
  const [preview, setPreview] = useState<CatalogSkillPreview | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const kind = row.kind === "skill" ? t("skill") : t("MCP server");
  const members = listNames(row.members);
  const read = () => {
    if (!row.skillPath) return;
    setProblem(null);
    api.catalogSkillRead(catalogId, row.skillPath).then(setPreview, (error: unknown) => setProblem(errorText(error)));
  };
  const status =
    row.status === "available"
      ? t("You have it. These members get it.")
      : row.status === "inCatalog"
        ? t("You don’t have this skill. This catalog includes it.")
        : row.status === "unsupported"
          ? t("Gemini members and local models that only chat can’t be given skills or MCP servers by name.")
          : row.kind === "skill"
            ? t("You don’t have this skill. {members} work without it until you add one called {name}.", { members: members || t("The team"), name: row.name })
            : t("Not set up on this computer. {members} work without these tools until you add it.", { members: members || t("The team") });
  return (
    <li className="catalog-resource">
      <span aria-label={row.status === "available" ? t("Available") : t("Missing")} className={row.status === "available" ? "catalog-ok" : "catalog-warn"} role="img">
        {row.status === "available" ? <IconCheck /> : <IconAlertCircle />}
      </span>
      <div className="catalog-resource-text">
        <span>
          <strong>{row.name}</strong> · {kind}
          {members && ` · ${t("used by {members}", { members })}`}
        </span>
        <span className="small muted">{status}</span>
        {row.hint && <p className="small">{t("Author’s note: “{hint}”", { hint: row.hint })}</p>}
        {row.status === "inCatalog" && (
          <>
            <label className="small row">
              <input checked={checked} onChange={(event) => onCheck(event.target.checked)} type="checkbox" />
              {t("Also install this skill from the catalog")}
            </label>
            <p className="small muted">
              {t("A skill is instructions and files your agents follow and can run.")}{" "}
              <button className="link-button" onClick={read} type="button">
                {t("Read the skill first")}
              </button>
            </p>
            {problem && <p className="small catalog-warn" role="alert">{problem}</p>}
            {preview && (
              <div className="catalog-skill-preview">
                <pre>{preview.skillMd}</pre>
                {preview.files.length > 0 && <p className="small muted">{t("Files: {files}", { files: preview.files.join(", ") })}</p>}
              </div>
            )}
          </>
        )}
        {row.kind === "mcp" && row.status !== "available" && (
          <p className="small muted">{t("ThingMaker never installs MCP servers from a catalog. Once you add one called {name}, {members} get it.", { name: row.name, members: members || t("the team") })}</p>
        )}
      </div>
    </li>
  );
}

/** Each member's instructions, folded except the first. */
function Instructions({ workers }: { workers: readonly FileWorker[] }) {
  const told = workers.filter((worker) => worker.prompt || worker.note);
  const [open, setOpen] = useState<Set<string>>(() => new Set(told[0] ? [told[0].name] : []));
  if (told.length === 0) return null;
  return (
    <div className="catalog-prompts">
      {told.map((worker) => {
        const expanded = open.has(worker.name);
        const text = [worker.note, worker.prompt].filter(Boolean).join(" ");
        return (
          <div key={worker.name}>
            <button
              aria-expanded={expanded}
              className="catalog-prompt-toggle"
              onClick={() => {
                const next = new Set(open);
                if (expanded) next.delete(worker.name);
                else next.add(worker.name);
                setOpen(next);
              }}
              type="button"
            >
              <span>
                <strong>{worker.name}</strong> · {t("{count} words", { count: words(text) })}
              </span>
              <span className="small muted">{expanded ? t("Hide") : t("Show")}</span>
            </button>
            {expanded && (
              <div className="catalog-prompt">
                {worker.note && <p className="small">{t("When to use it: {note}", { note: worker.note })}</p>}
                {worker.prompt && <pre>{worker.prompt}</pre>}
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}

/** Helpers the person chose to leave out, by index. */
export type MemberChoices = Record<number, "keep" | "leaveOut">;

export const leftOut = (choices: MemberChoices) => new Set(Object.entries(choices).filter(([, choice]) => choice === "leaveOut").map(([index]) => Number(index)));

/**
 * Each member as it will be on this computer: what the file asked for, and
 * a model it falls back from or a provider that is not set up, with the
 * choice to keep a helper for later or leave it out. The lead is never left
 * out, and neither is a helper installed on its own (`canLeaveOut` false).
 */
export function MemberList({ members, choices, onChoices, canLeaveOut = true }: { members: readonly MemberPlan[]; choices: MemberChoices; onChoices: (choices: MemberChoices) => void; canLeaveOut?: boolean }) {
  return (
    <section aria-label={t("Members on this computer")} className="catalog-section">
      <h3>{t("Members on this computer")}</h3>
      <ul className="catalog-list">
        {members.map((member) => (
          <MemberRow
            canLeaveOut={canLeaveOut}
            choice={typeof member.ref === "number" ? (choices[member.ref] ?? "keep") : "keep"}
            key={String(member.ref)}
            onChoice={(choice) => typeof member.ref === "number" && onChoices({ ...choices, [member.ref]: choice })}
            plan={member}
          />
        ))}
      </ul>
    </section>
  );
}

/** “I trust …”: required before installing from any catalog but the default. */
export function TrustCheck({ name, checked, onChange }: { name: string; checked: boolean; onChange: (checked: boolean) => void }) {
  return (
    <label className="small row catalog-trust">
      <input checked={checked} onChange={(event) => onChange(event.target.checked)} type="checkbox" />
      <span>{t("I trust {catalog}. Its teams can instruct my agents, which run with my accounts and answer permission prompts on their own.", { catalog: name })}</span>
    </label>
  );
}

export function CatalogInstall({ entry, onClose, onInstalled }: { entry: CatalogEntry; onClose: () => void; onInstalled?: (id: string) => void }) {
  const status = useStore((s) => s.catalogs?.find((catalog) => catalog.source.id === entry.catalogId));
  const installCatalogTeam = useStore((s) => s.installCatalogTeam);
  const installCatalogHelper = useStore((s) => s.installCatalogHelper);
  const attachWantedResources = useStore((s) => s.attachWantedResources);
  const isTeam = entry.kind === "team";
  const members = useMemo(() => (entry.team ? [entry.team.orchestrator, ...entry.team.combo.workers] : entry.helper ? [entry.helper] : []), [entry]);
  const { catalogs: resourceCatalogs, reload } = useResourceCatalogs(harnessesFor(members));
  const context = useInstallContext(entry.catalogId, resourceCatalogs);
  const [choices, setChoices] = useState<MemberChoices>({});
  const [skills, setSkills] = useState<Set<string>>(new Set());
  const [trusted, setTrusted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const plan: InstallPlan = entry.team ? planInstall(entry.team, context) : entry.helper ? planHelperInstall(entry.helper, context) : { members: [], resources: [] };
  const name = status ? catalogName(status) : entry.catalogId;
  const needsTrust = !(status && isDefaultCatalog(status));
  const ready = resourceCatalogs !== null && (!needsTrust || trusted) && !busy;

  const install = async () => {
    setBusy(true);
    setProblem(null);
    try {
      const installedSkills: Record<string, string> = {};
      for (const row of plan.resources) {
        if (row.status === "inCatalog" && row.skillPath && skills.has(row.name)) installedSkills[row.name] = await api.catalogSkillInstall(entry.catalogId, row.skillPath);
      }
      let catalogsNow = resourceCatalogs ?? {};
      if (Object.keys(installedSkills).length > 0) {
        catalogsNow = await reload();
        await attachWantedResources(catalogsNow);
      }
      const ctx = { ...context, resourceCatalogs: catalogsNow, installedSkills };
      if (entry.team) {
        const preset = await installCatalogTeam(entry, resolveInstall(entry.team, ctx, leftOut(choices)));
        if (!preset) throw new Error(t("The team could not be saved."));
        onInstalled?.(preset.id);
      } else if (entry.helper) {
        const helper = await installCatalogHelper(entry, resolveHelperInstall(entry.helper, ctx));
        if (!helper) throw new Error(t("The helper could not be saved."));
        onInstalled?.(helper.id);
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
          <span className="small muted">{isTeam ? t("Installs as a new team. You can edit it afterwards.") : t("Installs as a new saved helper. You can add it to any team.")}</span>
          <span className="composer-spacer" />
          <button className="button" disabled={busy} onClick={onClose} type="button">
            {t("Cancel")}
          </button>
          <button className="button button-primary" disabled={!ready} onClick={() => void install()} type="button">
            {busy ? t("Installing…") : isTeam ? t("Install team") : t("Install helper")}
          </button>
        </>
      }
      onClose={onClose}
      title={t("Install “{name}”", { name: entry.name })}
      wide
    >
      <EntryByline entry={entry} />
      {(entry.team?.catalog?.description ?? entry.helper?.catalog?.description) && <p>{entry.team?.catalog?.description ?? entry.helper?.catalog?.description}</p>}
      <MemberList canLeaveOut={isTeam} choices={choices} members={plan.members} onChoices={setChoices} />
      {plan.resources.length > 0 && (
        <section aria-label={t("Skills and MCP servers")} className="catalog-section">
          <h3>{t("Skills and MCP servers")}</h3>
          {resourceCatalogs === null ? (
            <p className="small muted">{t("Checking this computer…")}</p>
          ) : (
            <ul className="catalog-list">
              {plan.resources.map((row) => (
                <ResourceLine
                  catalogId={entry.catalogId}
                  checked={skills.has(row.name)}
                  key={`${row.kind}:${row.name}`}
                  onCheck={(checked) => {
                    const next = new Set(skills);
                    if (checked) next.add(row.name);
                    else next.delete(row.name);
                    setSkills(next);
                  }}
                  row={row}
                />
              ))}
            </ul>
          )}
        </section>
      )}
      <section aria-label={t("What each member is told")} className="catalog-section">
        <h3>{t("What each member is told")}</h3>
        <p className="small muted">{t("Role prompts are instructions your agents will follow with your accounts. Read them before you install.")}</p>
        <Instructions workers={entry.team ? entry.team.combo.workers : entry.helper ? [entry.helper] : []} />
        {isTeam && <p className="small muted">{t("Agent chat starts at the safe default: cloud members only. You can change it in the team afterwards.")}</p>}
      </section>
      {needsTrust && <TrustCheck checked={trusted} name={name} onChange={setTrusted} />}
      {problem && (
        <p className="small catalog-warn" role="alert">
          {problem}
        </p>
      )}
    </CatalogDialog>
  );
}

/** Installing one of a catalog's skills on its own, from the Skills list: read it, then install. */
export function CatalogSkillInstall({ catalogId, path, skillName, onClose }: { catalogId: string; path: string; skillName: string; onClose: () => void }) {
  const status = useStore((s) => s.catalogs?.find((catalog) => catalog.source.id === catalogId));
  const attachWantedResources = useStore((s) => s.attachWantedResources);
  const [preview, setPreview] = useState<CatalogSkillPreview | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [trusted, setTrusted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const name = status ? catalogName(status) : catalogId;
  const needsTrust = !(status && isDefaultCatalog(status));
  useEffect(() => {
    let current = true;
    api.catalogSkillRead(catalogId, path).then(
      (value) => current && setPreview(value),
      (error: unknown) => current && setProblem(errorText(error)),
    );
    return () => {
      current = false;
    };
  }, [catalogId, path]);
  const install = async () => {
    setBusy(true);
    setProblem(null);
    try {
      await api.catalogSkillInstall(catalogId, path);
      // Members that waited for a skill of this name get it now.
      await attachWantedResources(await loadResourceCatalogs(["claude", "codex", "local:claude", "local:codex"], api.memberResources));
      setDone(true);
    } catch (error) {
      setProblem(errorText(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <CatalogDialog
      busy={busy}
      footer={
        <>
          <span className="composer-spacer" />
          <button className="button" disabled={busy} onClick={onClose} type="button">
            {done ? t("Close") : t("Cancel")}
          </button>
          {!done && (
            <button className="button button-primary" disabled={busy || (needsTrust && !trusted) || preview === null} onClick={() => void install()} type="button">
              {busy ? t("Installing…") : t("Install skill")}
            </button>
          )}
        </>
      }
      onClose={onClose}
      title={t("Install the skill “{name}”", { name: skillName })}
      wide
    >
      <p className="small muted">
        {t("from")} <strong>{name}</strong>
        {needsTrust ? t(", a catalog you added") : ` ${t("(default)")}`}
      </p>
      <p className="small muted">{t("A skill is instructions and files your agents follow and can run. Read it before you install.")}</p>
      {preview ? (
        <div className="catalog-skill-preview">
          <pre>{preview.skillMd}</pre>
          {preview.files.length > 0 && <p className="small muted">{t("Files: {files}", { files: preview.files.join(", ") })}</p>}
        </div>
      ) : (
        !problem && <p className="small muted">{t("Reading the skill…")}</p>
      )}
      {needsTrust && !done && <TrustCheck checked={trusted} name={name} onChange={setTrusted} />}
      {done && <p className="small catalog-ok" role="status">{t("Installed {name}. Members that asked for it get it.", { name: skillName })}</p>}
      {problem && <p className="small catalog-warn" role="alert">{problem}</p>}
    </CatalogDialog>
  );
}
