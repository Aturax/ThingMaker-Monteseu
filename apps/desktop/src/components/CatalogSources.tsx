/**
 * Catalogs: the git repositories this computer reads teams, helpers and
 * skills from. Each shows how it was last fetched, or why it could not be;
 * one git cannot sign in to can take an access token, kept in the system
 * keychain and never in the interface once saved. New ones are added by
 * GitHub owner/name or any git URL.
 */
import { useState } from "react";
import type { CatalogProblem, CatalogStatus } from "@thingmaker/contracts";
import { t } from "../i18n";
import { useStore } from "../store";
import { catalogName, isDefaultCatalog } from "../catalog";
import { timeAgo } from "./catalogShared";
import { IconAlertCircle, IconBack } from "./icons";

function problemLabel(kind: CatalogProblem["kind"]): string {
  switch (kind) {
    case "noAccess":
      return t("No access");
    case "notFound":
      return t("Not found");
    case "gitMissing":
      return t("Git not found");
    case "network":
      return t("Can’t connect");
    case "invalid":
      return t("Not a catalog");
    case "other":
      return t("Problem");
  }
}

/** `12 teams, 4 helpers`: what a catalog offers, leaving out what it has none of. */
export function catalogCounts(counts: CatalogStatus["counts"]): string {
  const parts = [
    counts.teams > 0 ? (counts.teams === 1 ? t("1 team") : t("{count} teams", { count: counts.teams })) : null,
    counts.helpers > 0 ? (counts.helpers === 1 ? t("1 helper") : t("{count} helpers", { count: counts.helpers })) : null,
    counts.skills > 0 ? (counts.skills === 1 ? t("1 skill") : t("{count} skills", { count: counts.skills })) : null,
  ].filter((part): part is string => part !== null);
  return parts.length > 0 ? parts.join(", ") : t("nothing yet");
}

/** A password field for a catalog's access token. What is typed is cleared as soon as it is saved. */
function TokenForm({ id, hasToken }: { id: string; hasToken: boolean }) {
  const setCatalogToken = useStore((s) => s.setCatalogToken);
  const [token, setToken] = useState("");
  const [saved, setSaved] = useState<string | null>(null);
  const save = () => {
    const value = token.trim();
    setToken("");
    if (!value) return;
    void setCatalogToken(id, value).then((done) => done && setSaved(t("Token saved in your system keychain.")));
  };
  return (
    <form
      className="catalog-token"
      onSubmit={(event) => {
        event.preventDefault();
        save();
      }}
    >
      <label className="field">
        {t("Access token")}
        <input autoComplete="off" className="input" onChange={(event) => setToken(event.target.value)} spellCheck={false} type="password" value={token} />
      </label>
      <div className="row wrap">
        <button className="button button-small button-primary" disabled={!token.trim()} type="submit">
          {t("Save token")}
        </button>
        {hasToken && (
          <button className="button button-small" onClick={() => void setCatalogToken(id, null).then((done) => done && setSaved(t("Token removed.")))} type="button">
            {t("Remove the saved token")}
          </button>
        )}
      </div>
      {saved && (
        <span className="small muted" role="status">
          {saved}
        </span>
      )}
      <p className="small muted">{t("Only for a server git on this computer can’t sign in to. It is kept in your system keychain.")}</p>
    </form>
  );
}

function SourceCard({ status }: { status: CatalogStatus }) {
  const refreshCatalog = useStore((s) => s.refreshCatalog);
  const removeCatalog = useStore((s) => s.removeCatalog);
  const refreshing = useStore((s) => s.catalogRefreshing);
  const [confirm, setConfirm] = useState(false);
  const [tokenOpen, setTokenOpen] = useState(false);
  const name = catalogName(status);
  const busy = refreshing === status.source.id || refreshing === "";
  const problem = status.problem;
  return (
    <article aria-label={name} className="catalog-source">
      <div className="catalog-source-head">
        <h3>{name}</h3>
        {isDefaultCatalog(status) && <span className="chip small">{t("Default")}</span>}
        {status.allowsSkills && <span className="chip small">{t("Includes skills")}</span>}
        {status.source.hasToken && <span className="chip small">{t("Access token saved")}</span>}
        {problem && <span className="chip small chip-warn">{problemLabel(problem.kind)}</span>}
        <span className="composer-spacer" />
        <button className="button button-small" disabled={busy} onClick={() => void refreshCatalog(status.source.id)} type="button">
          {busy ? t("Refreshing…") : problem ? t("Try again") : t("Refresh")}
        </button>
        {confirm ? (
          <button className="button button-small button-warn" onClick={() => void removeCatalog(status.source.id)} type="button">
            {t("Remove “{name}”", { name })}
          </button>
        ) : (
          <button className="button button-small" onClick={() => setConfirm(true)} type="button">
            {t("Remove")}
          </button>
        )}
      </div>
      <span className="small muted mono">
        {status.source.location}
        {status.source.branch ? ` · ${t("branch {branch}", { branch: status.source.branch })}` : ""}
      </span>
      {status.description && <p className="small">{status.description}</p>}
      {!problem && (
        <span className="small muted">
          {status.refreshedAt ? `${t("Refreshed {when}", { when: timeAgo(status.refreshedAt) })} · ${catalogCounts(status.counts)}` : t("Not fetched yet")}
        </span>
      )}
      {problem && (
        <div className="catalog-problem" role="alert">
          <strong>
            <IconAlertCircle aria-hidden="true" /> {problem.message}
          </strong>
          {problem.detail && <span className="small mono">{t("Git said: {detail}", { detail: problem.detail })}</span>}
          {problem.kind === "noAccess" && (
            <span className="small">
              {t("Check that you can clone it with git on this computer, then try again. If git here can’t sign in to this server,")}{" "}
              <button aria-expanded={tokenOpen} className="catalog-link" onClick={() => setTokenOpen(!tokenOpen)} type="button">
                {t("add an access token")}
              </button>
              .
            </span>
          )}
          {problem.kind === "gitMissing" && <span className="small">{t("ThingMaker fetches catalogs with git. Install git, then try again.")}</span>}
        </div>
      )}
      {(tokenOpen || (status.source.hasToken && problem?.kind === "noAccess")) && <TokenForm hasToken={status.source.hasToken} id={status.source.id} />}
    </article>
  );
}

const LOCATION = /^(?:[\w.-]+\/[\w.-]+|https?:\/\/\S+|ssh:\/\/\S+|git@[^\s:]+:\S+)$/;

function AddForm() {
  const addCatalog = useStore((s) => s.addCatalog);
  const setCatalogToken = useStore((s) => s.setCatalogToken);
  const [location, setLocation] = useState("");
  const [branch, setBranch] = useState("");
  const [tokenOpen, setTokenOpen] = useState(false);
  const [token, setToken] = useState("");
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const valid = LOCATION.test(location.trim());
  const add = async () => {
    if (!valid) return;
    const typed = token.trim();
    setToken("");
    setBusy(true);
    setNote(null);
    const added = await addCatalog(location, branch || undefined);
    if (added && typed) await setCatalogToken(added.source.id, typed);
    setBusy(false);
    if (added) {
      setLocation("");
      setBranch("");
      setTokenOpen(false);
      setNote(t("Added {name}.", { name: catalogName(added) }));
    }
  };
  return (
    <section aria-labelledby="catalog-add" className="catalog-section">
      <h3 id="catalog-add">{t("Add a catalog")}</h3>
      <form
        className="catalog-add"
        onSubmit={(event) => {
          event.preventDefault();
          void add();
        }}
      >
        <label className="field catalog-add-location">
          {t("GitHub owner/name, or any git URL")}
          <input className="input" onChange={(event) => setLocation(event.target.value)} placeholder="owner/name · https://… · git@…" spellCheck={false} type="text" value={location} />
        </label>
        <label className="field catalog-add-branch">
          {t("Branch (optional)")}
          <input className="input" onChange={(event) => setBranch(event.target.value)} placeholder="main" spellCheck={false} type="text" value={branch} />
        </label>
        <button className="button button-primary" disabled={!valid || busy} type="submit">
          {busy ? t("Adding…") : t("Add catalog")}
        </button>
      </form>
      {location.trim() !== "" && !valid && <span className="small catalog-warn">{t("Type owner/name, or a git URL (https://, ssh:// or git@…).")}</span>}
      <button aria-expanded={tokenOpen} className="catalog-link small" onClick={() => setTokenOpen(!tokenOpen)} type="button">
        {t("Access token, only if git on this computer can’t sign in to the server")}
      </button>
      {tokenOpen && (
        <label className="field">
          {t("Access token")}
          <input autoComplete="off" className="input" onChange={(event) => setToken(event.target.value)} spellCheck={false} type="password" value={token} />
        </label>
      )}
      {note && (
        <span className="small muted" role="status">
          {note}
        </span>
      )}
      <p className="small catalog-warn">
        <IconAlertCircle aria-hidden="true" /> {t("A catalog’s teams can instruct your agents. Add only catalogs you trust. Installing from any catalog but the default asks you to confirm.")}
      </p>
      <p className="small muted">{t("ThingMaker keeps a copy of each catalog and only reads its team, helper and skill files. It never runs anything from it. A token is kept in your system keychain.")}</p>
    </section>
  );
}

export function CatalogSources({ onBack }: { onBack: () => void }) {
  const catalogs = useStore((s) => s.catalogs);
  return (
    <div className="catalog-sources">
      <button className="button button-small catalog-back" onClick={onBack} type="button">
        <IconBack aria-hidden="true" /> {t("Browse")}
      </button>
      <h3 className="catalog-title">{t("Catalogs")}</h3>
      <p className="small muted">
        {t("A catalog is a git repository of teams, helpers and skills. ThingMaker fetches it with the git on this computer, so a private repository works for anyone who can already clone it.")}
      </p>
      {catalogs === null ? (
        <p className="small muted">{t("Loading catalogs…")}</p>
      ) : catalogs.length === 0 ? (
        <p className="small muted">{t("No catalogs yet.")}</p>
      ) : (
        catalogs.map((status) => <SourceCard key={status.source.id} status={status} />)
      )}
      <AddForm />
    </div>
  );
}
