/**
 * Browse: what the catalogs offer, beside the person's own teams. Teams,
 * helpers and skills from every catalog (or one), searchable, each saying
 * whether it is installed, has an update, or what this computer lacks to run
 * it. Installing always goes through a preview (CatalogInstall).
 */
import { useEffect, useMemo, useState } from "react";
import { PROVIDER_LABELS, type CatalogItem, type Provider } from "@thingmaker/contracts";
import { t } from "../i18n";
import { useStore } from "../store";
import { catalogName, helperUpdates, installedFrom, isDefaultCatalog, readCatalogItems, teamUpdates, type CatalogEntry } from "../catalog";
import { findResource, harnessesFor, membersOf, missingCount } from "../catalogInstall";
import type { HelperPreset } from "../team";
import { CatalogInstall, CatalogSkillInstall } from "./CatalogInstall";
import { CatalogSources } from "./CatalogSources";
import { CatalogUpdate } from "./CatalogUpdate";
import { ProviderBadge } from "./ProviderMark";
import { timeAgo, useInstallContext, useResourceCatalogs } from "./catalogShared";
import { IconAlertCircle, IconCheck, IconSearch } from "./icons";

type Kind = "team" | "helper" | "skill";

/** `Claude Code leads · 3 helpers`. */
function leadLine(entry: CatalogEntry): string {
  if (entry.helper) return [PROVIDER_LABELS[entry.helper.provider], entry.helper.model].filter(Boolean).join(" · ");
  if (!entry.team) return "";
  const lead = PROVIDER_LABELS[entry.team.orchestrator.provider];
  const count = entry.team.combo.workers.length;
  return count === 0 ? t("{lead} leads, on its own", { lead }) : count === 1 ? t("{lead} leads · 1 helper", { lead }) : t("{lead} leads · {count} helpers", { lead, count });
}

/** `Uses 1 skill and 1 MCP server you don’t have`. */
function needsLine(missing: { skills: number; mcps: number }): string | null {
  const skills = missing.skills === 1 ? t("1 skill") : t("{count} skills", { count: missing.skills });
  const mcps = missing.mcps === 1 ? t("1 MCP server") : t("{count} MCP servers", { count: missing.mcps });
  if (missing.skills > 0 && missing.mcps > 0) return t("Uses {skills} and {mcps} you don’t have", { skills, mcps });
  if (missing.skills > 0) return t("Uses {what} you don’t have", { what: skills });
  if (missing.mcps > 0) return t("Uses {what} you don’t have", { what: mcps });
  return null;
}

function matches(search: string, ...fields: Array<string | undefined | string[]>): boolean {
  const needle = search.trim().toLowerCase();
  if (!needle) return true;
  return fields.flat().some((field) => field?.toLowerCase().includes(needle));
}

export function CatalogBrowse({ onInstalled }: { onInstalled?: (id: string) => void }) {
  const catalogs = useStore((s) => s.catalogs);
  const items = useStore((s) => s.catalogItems);
  const presets = useStore((s) => s.teamPresets);
  const helpers = useStore((s) => s.helperPresets);
  const dismissed = useStore((s) => s.catalogDismissed);
  const refreshing = useStore((s) => s.catalogRefreshing);
  const loadCatalogs = useStore((s) => s.loadCatalogs);
  const refreshCatalog = useStore((s) => s.refreshCatalog);
  const [view, setView] = useState<"browse" | "sources">("browse");
  const [kind, setKind] = useState<Kind>("team");
  const [filter, setFilter] = useState<string>("all");
  const [search, setSearch] = useState("");
  const [installing, setInstalling] = useState<CatalogEntry | null>(null);
  const [updating, setUpdating] = useState<{ entry: CatalogEntry; id: string } | null>(null);
  const [skill, setSkill] = useState<CatalogItem | null>(null);

  useEffect(() => {
    if (catalogs === null) void loadCatalogs();
  }, [catalogs, loadCatalogs]);

  const { entries } = useMemo(() => readCatalogItems(items), [items]);
  const shown = (catalogId: string) => filter === "all" || filter === catalogId;
  const status = (catalogId: string) => catalogs?.find((catalog) => catalog.source.id === catalogId);
  const visible = entries.filter((entry) => entry.kind === kind && shown(entry.catalogId)).filter((entry) => {
    const meta = entry.team?.catalog ?? entry.helper?.catalog;
    return matches(search, entry.name, meta?.description, meta?.author, meta?.tags, entry.helper?.note);
  });
  const skills = items.filter((item) => item.kind === "skill" && item.skill && shown(item.catalogId) && matches(search, item.skill.name, item.skill.description));
  const harnesses = useMemo(() => harnessesFor(entries.flatMap((entry) => (entry.team ? membersOf(entry.team) : entry.helper ? [entry.helper] : []))), [entries]);
  const { catalogs: resourceCatalogs } = useResourceCatalogs(harnesses);
  const context = useInstallContext(null, resourceCatalogs);
  const updates = useMemo(() => teamUpdates(presets, entries, dismissed), [presets, entries, dismissed]);
  const helperUpdatesById = useMemo(() => helperUpdates(helpers, entries, dismissed), [helpers, entries, dismissed]);
  const newest = Math.max(0, ...(catalogs ?? []).filter((catalog) => shown(catalog.source.id)).map((catalog) => catalog.refreshedAt ?? 0));
  const broken = (catalogs ?? []).filter((catalog) => catalog.problem && shown(catalog.source.id));

  if (view === "sources") return <CatalogSources onBack={() => setView("browse")} />;

  const card = (entry: CatalogEntry) => {
    const catalog = status(entry.catalogId);
    const meta = entry.team?.catalog ?? entry.helper?.catalog;
    const installed = entry.kind === "team" ? installedFrom(presets, entry) : installedFrom<HelperPreset>(helpers, entry);
    const update = installed ? (entry.kind === "team" ? updates.get(installed.id) : helperUpdatesById.get(installed.id)) : undefined;
    const isUpdate = update?.key === entry.key;
    const ctx = { ...context, catalogItems: items.filter((item) => item.catalogId === entry.catalogId) };
    const missing = resourceCatalogs && (entry.team ?? entry.helper) ? missingCount(entry.team ?? { orchestrator: entry.helper!, combo: { workers: [], nativeSubagents: false }, ...(entry.helper?.requires ? { requires: entry.helper.requires } : {}) }, ctx) : null;
    const needs = missing ? needsLine(missing) : null;
    const lead = entry.team?.orchestrator.provider ?? entry.helper?.provider;
    const noLead = lead && !context.usable.includes(lead) ? t("Needs {provider}, which isn’t set up on this computer", { provider: PROVIDER_LABELS[lead] }) : null;
    const providers: Provider[] = entry.team ? [entry.team.orchestrator.provider, ...entry.team.combo.workers.map((worker) => worker.provider)].slice(0, 6) : entry.helper ? [entry.helper.provider] : [];
    return (
      <article aria-label={entry.name} className="catalog-card" key={entry.key}>
        <div className="catalog-card-head">
          <h3>{entry.name}</h3>
          {catalog && <span className={`chip small ${isDefaultCatalog(catalog) ? "" : "chip-accent"}`}>{catalogName(catalog)}</span>}
        </div>
        <div className="catalog-card-lead">
          <span className="teams-faces">
            {providers.map((provider, index) => (
              <ProviderBadge key={index} provider={provider} />
            ))}
          </span>
          <span className="small muted">{leadLine(entry)}</span>
        </div>
        {meta?.description && <p className="small">{meta.description}</p>}
        {meta?.tags && meta.tags.length > 0 && (
          <div className="row wrap catalog-tags">
            {meta.tags.map((tag) => (
              <span className="chip small" key={tag}>
                {tag}
              </span>
            ))}
          </div>
        )}
        {(noLead ?? needs) && (
          <p className="small catalog-warn">
            <IconAlertCircle aria-hidden="true" /> {noLead ?? needs}
          </p>
        )}
        <div className="catalog-card-foot">
          <span className="small muted">{meta?.author ? t("by {author} · v{version}", { author: meta.author, version: entry.version }) : t("v{version}", { version: entry.version })}</span>
          <span className="composer-spacer" />
          {installed && isUpdate ? (
            <button className="button button-small button-primary" onClick={() => setUpdating({ entry, id: installed.id })} type="button">
              {t("Update to v{version}…", { version: entry.version })}
            </button>
          ) : installed ? (
            <span className="small catalog-ok">
              <IconCheck aria-hidden="true" /> {t("Already installed")}
            </span>
          ) : (
            <button className="button button-small" onClick={() => setInstalling(entry)} type="button">
              {t("Install…")}
            </button>
          )}
        </div>
      </article>
    );
  };

  const skillInstalled = (name: string) => Object.values(resourceCatalogs ?? {}).some((catalog) => findResource(catalog, "skill", name));

  return (
    <div className="catalog-browse">
      <div className="row wrap catalog-toolbar">
        <label className="catalog-search">
          <IconSearch aria-hidden="true" />
          <span className="sr-only">{t("Search catalogs")}</span>
          <input className="input" onChange={(event) => setSearch(event.target.value)} placeholder={t("Search teams, helpers and skills")} type="search" value={search} />
        </label>
        <div aria-label={t("Show")} className="segmented" role="group">
          {(["team", "helper", "skill"] as const).map((value) => (
            <button aria-pressed={kind === value} className={`seg ${kind === value ? "seg-on" : ""}`} key={value} onClick={() => setKind(value)} type="button">
              {value === "team" ? t("Teams") : value === "helper" ? t("Helpers") : t("Skills")}
            </button>
          ))}
        </div>
        <span className="composer-spacer" />
        <button className="button" onClick={() => setView("sources")} type="button">
          {t("Catalogs…")}
        </button>
      </div>
      {catalogs && catalogs.length > 1 && (
        <div aria-label={t("Catalog")} className="row wrap catalog-filters" role="group">
          <button aria-pressed={filter === "all"} className={`chip chip-button ${filter === "all" ? "chip-on" : ""}`} onClick={() => setFilter("all")} type="button">
            {t("All catalogs")}
          </button>
          {catalogs.map((catalog) => (
            <button aria-pressed={filter === catalog.source.id} className={`chip chip-button ${filter === catalog.source.id ? "chip-on" : ""}`} key={catalog.source.id} onClick={() => setFilter(catalog.source.id)} type="button">
              {isDefaultCatalog(catalog) ? t("{name} · default", { name: catalogName(catalog) }) : catalogName(catalog)}
            </button>
          ))}
        </div>
      )}
      <p className="small muted catalog-refreshed">
        {newest > 0 ? t("Refreshed {when}", { when: timeAgo(newest) }) : t("Not fetched yet")}
        {" · "}
        <button className="catalog-link" disabled={refreshing !== null} onClick={() => void refreshCatalog(filter === "all" ? undefined : filter)} type="button">
          {refreshing !== null ? t("Refreshing…") : t("Refresh")}
        </button>
      </p>
      {broken.map((catalog) => (
        <p className="small catalog-warn" key={catalog.source.id} role="alert">
          <IconAlertCircle aria-hidden="true" /> {catalog.refreshedAt
            ? t("“{name}” couldn’t refresh: {message} Showing what it offered last time.", { name: catalogName(catalog), message: catalog.problem?.message ?? "" })
            : t("“{name}” couldn’t be fetched: {message}", { name: catalogName(catalog), message: catalog.problem?.message ?? "" })}{" "}
          <button className="catalog-link" onClick={() => setView("sources")} type="button">
            {t("Catalogs…")}
          </button>
        </p>
      ))}
      {catalogs !== null && catalogs.length === 0 && <p className="small muted">{t("No catalogs yet. Add one in Catalogs….")}</p>}
      {kind !== "skill" ? (
        visible.length === 0 ? (
          catalogs && catalogs.length > 0 && <p className="small muted">{search ? t("Nothing matches “{search}”.", { search }) : kind === "team" ? t("No teams in these catalogs.") : t("No helpers in these catalogs.")}</p>
        ) : (
          <div className="catalog-grid">{visible.map(card)}</div>
        )
      ) : skills.length === 0 ? (
        catalogs && catalogs.length > 0 && <p className="small muted">{search ? t("Nothing matches “{search}”.", { search }) : t("No skills in these catalogs.")}</p>
      ) : (
        <div className="catalog-grid">
          {skills.map((item) => {
            const catalog = status(item.catalogId);
            const installed = skillInstalled(item.skill!.name);
            return (
              <article aria-label={item.skill!.name} className="catalog-card" key={`${item.catalogId}:${item.path}`}>
                <div className="catalog-card-head">
                  <h3>{item.skill!.name}</h3>
                  {catalog && <span className={`chip small ${isDefaultCatalog(catalog) ? "" : "chip-accent"}`}>{catalogName(catalog)}</span>}
                </div>
                <p className="small">{item.skill!.description}</p>
                <div className="catalog-card-foot">
                  <span className="small muted">{item.skill!.files === 1 ? t("1 file") : t("{count} files", { count: item.skill!.files })}</span>
                  <span className="composer-spacer" />
                  {installed ? (
                    <span className="small catalog-ok">
                      <IconCheck aria-hidden="true" /> {t("Already installed")}
                    </span>
                  ) : (
                    <button className="button button-small" onClick={() => setSkill(item)} type="button">
                      {t("Install…")}
                    </button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      )}
      {installing && <CatalogInstall entry={installing} onClose={() => setInstalling(null)} {...(onInstalled ? { onInstalled } : {})} />}
      {updating && <CatalogUpdate entry={updating.entry} onClose={() => setUpdating(null)} targetId={updating.id} />}
      {skill?.skill && <CatalogSkillInstall catalogId={skill.catalogId} onClose={() => setSkill(null)} path={skill.path} skillName={skill.skill.name} />}
    </div>
  );
}
