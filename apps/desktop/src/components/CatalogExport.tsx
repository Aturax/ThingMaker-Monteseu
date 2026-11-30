/**
 * Export for a catalog: one team, or one saved helper, as a catalog file
 * (team file version 3), with a description, tags, version and author, a line per skill and MCP
 * server on where to get it, and a check, before anything is saved, for
 * folders, email addresses and tokens in its names, notes and prompts.
 */
import { useMemo, useRef, useState } from "react";
import type { Provider, TeamPreset } from "@thingmaker/contracts";
import type { HelperPreset } from "../team";
import { api } from "../ipc";
import { t } from "../i18n";
import { harnessesFor } from "../catalogInstall";
import { findingId, privacyFindings, type PrivacyField, type PrivacyFinding } from "../catalogPrivacy";
import { exportForCatalog, exportHelperForCatalog, isVersion, requirementKey, slug, teamUses } from "../teamFile";
import { resourceHarness } from "../memberResourceDependencies";
import { CatalogDialog } from "./CatalogDialog";
import { errorText, useResourceCatalogs } from "./catalogShared";
import { IconAlertCircle } from "./icons";
import { listNames } from "./CatalogInstall";

/** Fields in a member, by the key a privacy finding names them with. */
type MemberField = { index: number; field: "name" | "note" | "prompt" };
const memberKey = ({ index, field }: MemberField) => `member:${index}:${field}`;
function parseMemberKey(key: string): MemberField | null {
  const match = /^member:(\d+):(name|note|prompt)$/.exec(key);
  return match ? { index: Number(match[1]), field: match[2] as MemberField["field"] } : null;
}

function findingText(finding: PrivacyFinding): string {
  if (finding.kind === "path") return t("{where} mentions a folder on this computer", { where: finding.label });
  if (finding.kind === "email") return t("{where} contains an email address", { where: finding.label });
  return t("{where} contains what looks like a token", { where: finding.label });
}

/** A saved helper as a team with only that helper, so both are checked and edited the same way. Its lead names nothing. */
function helperAsTeam(helper: HelperPreset): TeamPreset {
  return { id: helper.id, name: helper.name, orchestrator: { provider: helper.worker.provider }, combo: { workers: [{ ...helper.worker, name: helper.name }], nativeSubagents: false }, updatedAt: helper.updatedAt, ...(helper.source ? { source: helper.source } : {}) };
}

/** Export for a catalog, for a team (`preset`) or a saved helper (`helper`). */
export function CatalogExport({ onClose, ...target }: { onClose: () => void } & ({ preset: TeamPreset; helper?: undefined } | { helper: HelperPreset; preset?: undefined })) {
  const isHelper = target.helper !== undefined;
  const preset = useMemo(() => (target.helper ? helperAsTeam(target.helper) : target.preset!), [target.helper, target.preset]);
  const [draft, setDraft] = useState(preset);
  const [description, setDescription] = useState("");
  const [tags, setTags] = useState("");
  const [version, setVersion] = useState(preset.source?.version ?? "1.0");
  const [author, setAuthor] = useState("");
  const [hints, setHints] = useState<Record<string, string>>({});
  const [kept, setKept] = useState<Set<string>>(new Set());
  const [editing, setEditing] = useState<string | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [saved, setSaved] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const inputs = useRef<Record<string, HTMLInputElement | HTMLTextAreaElement | null>>({});
  const harnesses = useMemo(() => harnessesFor(isHelper ? preset.combo.workers : [preset.orchestrator, ...preset.combo.workers]), [preset, isHelper]);
  const { catalogs } = useResourceCatalogs(harnesses);
  const lookup = (member: { provider: Provider; model?: string }) => {
    const harness = resourceHarness(member.provider, member.model);
    return harness ? catalogs?.[harness] : undefined;
  };
  const id = preset.source?.entryId ?? (slug(preset.name) || (isHelper ? "helper" : "team"));
  const meta = {
    id,
    version: version.trim(),
    description,
    author,
    tags: tags.split(",").map((tag) => tag.trim()).filter(Boolean),
    hints,
  };
  const { uses, unnamed } = teamUses(draft, lookup, t("Lead"));
  const fileName = isHelper ? `${id}.helper.json` : `${id}.team.json`;

  const fields: PrivacyField[] = [
    ...(isHelper ? [] : [{ key: "name", label: t("The team’s name"), text: draft.name }]),
    { key: "description", label: t("The description"), text: description },
    { key: "tags", label: t("The tags"), text: tags },
    { key: "author", label: t("The author"), text: author },
    ...draft.combo.workers.flatMap((worker, index) => [
      { key: memberKey({ index, field: "name" }), label: isHelper ? t("The helper’s name") : t("A helper’s name"), text: worker.name },
      { key: memberKey({ index, field: "note" }), label: t("{name}’s note", { name: worker.name }), text: worker.note ?? "" },
      { key: memberKey({ index, field: "prompt" }), label: t("{name}’s instructions", { name: worker.name }), text: worker.prompt ?? "" },
    ]),
    ...uses.map((use) => ({ key: `hint:${requirementKey(use.kind, use.name)}`, label: t("Where to get {name}", { name: use.name }), text: hints[requirementKey(use.kind, use.name)] ?? "" })),
  ];
  const findings = privacyFindings(fields).filter((finding) => !kept.has(findingId(finding)));
  const versionOk = isVersion(version);

  const setMember = (key: string, value: string) => {
    const at = parseMemberKey(key);
    if (!at) return;
    setDraft({ ...draft, combo: { ...draft.combo, workers: draft.combo.workers.map((worker, index) => (index === at.index ? { ...worker, [at.field]: value } : worker)) } });
  };
  const memberValue = (key: string) => {
    const at = parseMemberKey(key);
    const worker = at ? draft.combo.workers[at.index] : undefined;
    return (at && worker ? worker[at.field] : undefined) ?? "";
  };
  const edit = (finding: PrivacyFinding) => {
    if (parseMemberKey(finding.key)) {
      setEditing(finding.key);
      return;
    }
    inputs.current[finding.key]?.focus();
  };

  const save = async () => {
    setBusy(true);
    setProblem(null);
    try {
      const helper = draft.combo.workers[0];
      const file = isHelper && helper ? exportHelperForCatalog({ name: helper.name.trim() || preset.name, worker: helper }, meta, lookup) : exportForCatalog(draft, meta, lookup, "Lead");
      const path = await api.saveTextFile(file.fileName, file.text);
      if (path !== null) setSaved(path);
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
          <span className="small muted">{isHelper ? t("Then add helpers/{file} to the catalog in a pull request.", { file: fileName }) : t("Then add teams/{file} to the catalog in a pull request.", { file: fileName })}</span>
          <span className="composer-spacer" />
          <button className="button" disabled={busy} onClick={onClose} type="button">
            {saved ? t("Close") : t("Cancel")}
          </button>
          <button className="button button-primary" disabled={busy || !versionOk || findings.length > 0 || catalogs === null} onClick={() => void save()} type="button">
            {t("Save catalog file…")}
          </button>
        </>
      }
      onClose={onClose}
      title={t("Export “{name}” for a catalog", { name: preset.name })}
      wide
    >
      <p className="small muted">{t("Writes a catalog file you can add to a catalog’s repository with a pull request.")}</p>
      <section aria-labelledby="catalog-about" className="catalog-section">
        <h3 id="catalog-about">{isHelper ? t("About this helper") : t("About this team")}</h3>
        <label className="field">
          {t("Description")}
          <textarea className="input" data-autofocus onChange={(event) => setDescription(event.target.value)} ref={(element) => void (inputs.current.description = element)} rows={2} value={description} />
        </label>
        <label className="field">
          {t("Tags")}
          <input className="input" onChange={(event) => setTags(event.target.value)} placeholder={t("Separated by commas")} ref={(element) => void (inputs.current.tags = element)} type="text" value={tags} />
        </label>
        <div className="team-grid team-grid-worker">
          <label className="field">
            {t("Version")}
            <input aria-invalid={!versionOk} className="input" onChange={(event) => setVersion(event.target.value)} type="text" value={version} />
          </label>
          <label className="field">
            {t("Author")}
            <input className="input" onChange={(event) => setAuthor(event.target.value)} ref={(element) => void (inputs.current.author = element)} type="text" value={author} />
          </label>
        </div>
        {!versionOk && <span className="small catalog-warn">{t("A version is numbers with dots, such as 1.0 or 2.1.3.")}</span>}
      </section>
      <section aria-labelledby="catalog-uses" className="catalog-section">
        <h3 id="catalog-uses">{t("Skills and MCP servers it uses")}</h3>
        {catalogs === null ? (
          <p className="small muted">{t("Checking this computer…")}</p>
        ) : uses.length === 0 ? (
          <p className="small muted">{isHelper ? t("This helper doesn’t pick any skills or MCP servers of its own.") : t("This team doesn’t pick any skills or MCP servers of its own.")}</p>
        ) : (
          <>
            <p className="small muted">{isHelper ? t("They go in the file by name, so people who install the helper are told what they’re missing. Add a line on where to get each one.") : t("They go in the file by name, so people who install the team are told what they’re missing. Add a line on where to get each one.")}</p>
            <ul className="catalog-list">
              {uses.map((use) => {
                const key = requirementKey(use.kind, use.name);
                return (
                  <li className="catalog-resource" key={key}>
                    <div className="catalog-resource-text">
                      <span>
                        <strong>{use.name}</strong> · {use.kind === "skill" ? t("skill") : t("MCP server")} · {t("used by {members}", { members: listNames(use.members) })}
                      </span>
                      <label className="field">
                        {t("Where to get it")}
                        <input
                          className="input"
                          onChange={(event) => setHints({ ...hints, [key]: event.target.value })}
                          placeholder={use.kind === "skill" ? t("For example: the Codex image skill, in Codex’s plugin catalog") : t("For example: the app’s own MCP server, turned on in its settings")}
                          ref={(element) => void (inputs.current[`hint:${key}`] = element)}
                          type="text"
                          value={hints[key] ?? ""}
                        />
                      </label>
                      {use.kind === "mcp" && <p className="small muted">{t("Only its name and your note go in the file. How it is set up on this computer stays here.")}</p>}
                    </div>
                  </li>
                );
              })}
            </ul>
          </>
        )}
        {unnamed.length > 0 && <p className="small catalog-warn">{isHelper ? t("Some resources this helper picks aren’t on this computer any more, so they can’t be named and are left out: {ids}", { ids: unnamed.join(", ") }) : t("Some resources this team picks aren’t on this computer any more, so they can’t be named and are left out: {ids}", { ids: unnamed.join(", ") })}</p>}
      </section>
      <section aria-labelledby="catalog-privacy" className="catalog-section">
        <h3 id="catalog-privacy">{t("Before you share it")}</h3>
        {findings.length === 0 ? (
          <p className="small muted">{t("Nothing in its names, notes or instructions points at this computer or at you.")}</p>
        ) : (
          <ul className="catalog-list">
            {findings.map((finding) => (
              <li className="catalog-finding" key={findingId(finding)}>
                <IconAlertCircle aria-hidden="true" className="catalog-warn" />
                <div className="catalog-resource-text">
                  <span>{findingText(finding)}</span>
                  <span className="small muted mono">{finding.excerpt}</span>
                </div>
                <div className="row">
                  <button className="button button-small" onClick={() => edit(finding)} type="button">
                    {t("Edit")}
                  </button>
                  <button className="button button-small" onClick={() => setKept(new Set([...kept, findingId(finding)]))} type="button">
                    {t("Keep it")}
                  </button>
                </div>
              </li>
            ))}
          </ul>
        )}
        {editing && (
          <div className="catalog-edit">
            <label className="field">
              {fields.find((field) => field.key === editing)?.label}
              <textarea autoFocus className="input" onChange={(event) => setMember(editing, event.target.value)} rows={5} value={memberValue(editing)} />
            </label>
            <div className="row wrap">
              <span className="small muted">{isHelper ? t("Changes here go only into the file, not into your saved helper.") : t("Changes here go only into the file, not into your team.")}</span>
              <span className="composer-spacer" />
              <button className="button button-small" onClick={() => setEditing(null)} type="button">
                {t("Done")}
              </button>
            </div>
          </div>
        )}
        <p className="small muted">{t("Accounts, project folders and local model names never go in the file.")}</p>
      </section>
      {saved && (
        <p className="small catalog-ok" role="status">
          {isHelper ? t("Saved {path}. Then add helpers/{file} to the catalog in a pull request.", { path: saved, file: fileName }) : t("Saved {path}. Then add teams/{file} to the catalog in a pull request.", { path: saved, file: fileName })}
        </p>
      )}
      {problem && (
        <p className="small catalog-warn" role="alert">
          {problem}
        </p>
      )}
    </CatalogDialog>
  );
}
