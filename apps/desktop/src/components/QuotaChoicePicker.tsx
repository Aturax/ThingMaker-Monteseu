import { useEffect, useId, useRef, useState } from "react";
import { PROVIDER_LABELS, type PendingQuotaChoice, type QuotaChoice, type QuotaTargetView } from "@thingmaker/contracts";
import { language, t } from "../i18n";
import { startReason } from "../startReason";
import { ErrorText } from "./ErrorText";

/** The host's words (`quota_picker_accounts`) for an account with no plan confirmed. */
const PLAN_UNCONFIRMED = "Sign in with a subscription to use this account.";

export function quotaResetLabel(at: number | null): string {
  return at === null
    ? t("Reset time unknown")
    : t("Resets {time}", { time: new Date(at).toLocaleString(language(), { dateStyle: "short", timeStyle: "short" }) });
}

function usageLabel(entry: { usedPercent: number | null; resetsAtUnixMs: number | null; disabledReason: string | null }) {
  const usage = entry.usedPercent === null ? t("Usage unknown") : t("{percent}% used", { percent: Math.round(entry.usedPercent) });
  return [usage, quotaResetLabel(entry.resetsAtUnixMs), entry.disabledReason ? startReason(entry.disabledReason) : null].filter(Boolean).join(" · ");
}

function errorMessage(error: unknown, fallback: string): string {
  return typeof error === "object" && error !== null && "message" in error && typeof error.message === "string"
    ? startReason(error.message) : typeof error === "string" ? startReason(error) : fallback;
}

function accountLabel(entry: QuotaTargetView) {
  return `${PROVIDER_LABELS[entry.provider]} · ${entry.accountId === "default" ? t("Main account") : entry.label}`;
}

type Props = {
  pending: PendingQuotaChoice;
  worker: string;
  account: string;
  loadTargets: () => Promise<QuotaTargetView[]>;
  resolve: (choice: QuotaChoice) => Promise<void>;
};

/** Callers remove the picker when the authoritative pending choice goes away. */
export function QuotaChoicePicker(props: Props) {
  const { pending, worker, account, loadTargets, resolve } = props;
  return (
    <section aria-label={t("Quota choice for {worker}", { worker })} className="banner quota-recovery">
      <strong>{t("{worker} reached the usage limit on {provider} · {account}.", { worker, provider: PROVIDER_LABELS[pending.provider], account })}</strong>
      <p className="small">{quotaResetLabel(pending.resetsAtUnixMs)}</p>
      {pending.resetsAtUnixMs !== null && <p className="small muted">{t("If you do not choose, it continues with this same account after the reset. ThingMaker must stay open.")}</p>}
      <QuotaTargetPicker key={pending.id} jobActions loadTargets={loadTargets} resolve={resolve} switchLabel={t("Switch account")} />
    </section>
  );
}

export function QuotaTargetPicker({ loadTargets, resolve, jobActions, switchLabel, blocked }: Pick<Props, "loadTargets" | "resolve"> & {
  jobActions?: boolean;
  switchLabel: string;
  blocked?: boolean;
}) {
  const [targets, setTargets] = useState<QuotaTargetView[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [targetIndex, setTargetIndex] = useState("");
  const [modelId, setModelId] = useState("");
  const [effort, setEffort] = useState("");
  const [accountScope, setAccountScope] = useState(false);
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const reasonsId = useId();
  const locked = useRef(false);

  useEffect(() => {
    let active = true;
    loadTargets().then(
      (list) => { if (active) setTargets(list); },
      (error) => { if (active) setLoadError(errorMessage(error, t("Could not load accounts."))); },
    );
    return () => { active = false; };
  }, [loadTargets, attempt]);

  const unavailable = targets?.filter((entry) => entry.disabledReason) ?? [];
  // Gemini's plan can only be read while ThingMaker is the window in front, so
  // a list loaded behind another one is read again when the person comes back.
  const planUnread = !busy && unavailable.some((entry) => entry.provider === "gemini" && entry.disabledReason === PLAN_UNCONFIRMED);
  useEffect(() => {
    if (!planUnread) return;
    const again = () => setAttempt((count) => count + 1);
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, [planUnread]);
  const target = targetIndex === "" ? undefined : targets?.[Number(targetIndex)];
  const model = target?.models.find((entry) => entry.id === modelId && !entry.disabledReason);
  const submit = async (choice: QuotaChoice) => {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    setProblem(null);
    try {
      await resolve(choice);
    } catch (error) {
      setProblem(errorMessage(error, t("Could not apply your choice.")));
      locked.current = false;
      setBusy(false);
    }
  };

  return (
    <>
      {loadError ? (
        <div>
          <div className="small" role="alert"><ErrorText message={loadError} /></div>
          <button className="button button-small" disabled={busy} onClick={() => { setLoadError(null); setAttempt(attempt + 1); }} type="button">{t("Retry")}</button>
        </div>
      ) : targets === null ? (
        <p className="small" role="status">{t("Loading quota accounts…")}</p>
      ) : (
        <div className="quota-recovery-options">
          <label className="field">
            {t("Account")}
            <select aria-describedby={unavailable.length > 0 ? reasonsId : undefined} className="select" disabled={busy} value={targetIndex} onChange={(event) => {
              const value = event.target.value;
              const next = targets[Number(value)];
              setTargetIndex(value);
              setModelId(value === "" ? "" : next?.suggestedModel ?? next?.models.find((entry) => !entry.disabledReason)?.id ?? "");
              setEffort("");
            }}>
              <option value="">{t("Choose an account or provider")}</option>
              {targets.map((entry, index) => (
                <option disabled={Boolean(entry.disabledReason)} key={JSON.stringify([entry.provider, entry.accountId])} value={index}>
                  {accountLabel(entry)} · {usageLabel(entry)}
                </option>
              ))}
            </select>
          </label>
          {unavailable.length > 0 && (
            <ul aria-label={t("Accounts that cannot take this")} className="small muted quota-target-reasons" id={reasonsId}>
              {unavailable.map((entry) => <li key={JSON.stringify([entry.provider, entry.accountId])}>{accountLabel(entry)}: {startReason(entry.disabledReason!)}</li>)}
            </ul>
          )}
          {!targets.some((entry) => !entry.disabledReason) && <p className="small">{t("No account can take this task right now.")}</p>}
          {target && (
            <label className="field">
              {t("Model")}
              <select className="select" disabled={busy} value={modelId} onChange={(event) => { setModelId(event.target.value); setEffort(""); }}>
                {target.models.map((entry) => (
                  <option disabled={Boolean(entry.disabledReason)} key={entry.id} value={entry.id}>{entry.name} · {usageLabel(entry)}</option>
                ))}
              </select>
            </label>
          )}
          {model && model.efforts.length > 0 && (
            <label className="field">
              {t("Effort")}
              <select className="select" disabled={busy} value={effort} onChange={(event) => setEffort(event.target.value)}>
                <option value="">{model.defaultEffort ? t("Default ({effort})", { effort: model.defaultEffort }) : t("Default")}</option>
                {model.efforts.map((value) => <option key={value} value={value}>{value}</option>)}
              </select>
            </label>
          )}
          {target && jobActions && (
            <label className="field">
              {t("Apply switch to")}
              <select className="select" disabled={busy} value={accountScope ? "account" : "job"} onChange={(event) => setAccountScope(event.target.value === "account")}>
                <option value="job">{t("Only this task")}</option>
                <option value="account">{t("Everything using this account until it resets")}</option>
              </select>
            </label>
          )}
        </div>
      )}
      <div className="row wrap">
        <button className="button button-primary button-small" disabled={!target || !!target.disabledReason || !model || busy || blocked} onClick={() => {
          if (target && !target.disabledReason && model) void submit({
            kind: "switch", provider: target.provider, accountId: target.accountId, model: model.id,
            effort: effort || (jobActions ? null : model.defaultEffort ?? null), scope: accountScope ? "account" : "job",
          });
        }} type="button">{switchLabel}</button>
        {jobActions && <>
          <button className="button button-small" disabled={busy} onClick={() => void submit({ kind: "wait_for_reset" })} type="button">{t("Wait for the reset")}</button>
          <button className="button button-small" disabled={busy} onClick={() => void submit({ kind: "cancel" })} type="button">{t("Cancel task")}</button>
        </>}
      </div>
      {busy && <p className="small" role="status">{t("Applying your choice…")}</p>}
      {problem && <div className="small" role="alert"><ErrorText message={problem} /></div>}
    </>
  );
}
