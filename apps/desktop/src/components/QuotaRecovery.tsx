import { useCallback, useEffect, useRef, useState } from "react";
import { ACCOUNT_PROVIDERS, PROVIDER_LABELS, type Provider, type QuotaChoice } from "@thingmaker/contracts";
import { useStore } from "../store";
import { IS_REMOTE } from "../remote/mode";
import { t } from "../i18n";
import { accountName } from "./ProviderAccounts";
import { quotaResetAt, resetCountdown } from "../usageReset";
import { ErrorText } from "./ErrorText";
import { QuotaTargetPicker } from "./QuotaChoicePicker";
import { asksAboutQuota, refusedPrompt } from "../quotaRecovery";
import { api } from "../ipc";

/** An explicit escape from an exhausted subscription, scoped to this session. */
export function QuotaRecovery({ sessionId }: { sessionId: string }) {
  const session = useStore((s) => s.sessions[sessionId]);
  const accounts = useStore((s) => s.accounts);
  const autoContinuity = useStore((s) => s.uiPrefs.autoContinuity !== false);
  const providers = useStore((s) => s.providers);
  const loadAccounts = useStore((s) => s.loadAccounts);
  const prepare = useStore((s) => s.prepareQuotaContinuation);
  const ask = useStore((s) => asksAboutQuota(s.settings));
  const openJobs = useStore((s) => s.jobs[sessionId]?.some((job) => ["starting", "running", "waiting"].includes(job.status)) ?? false);
  const activeGoal = useStore((s) => {
    const goal = s.odyssey[sessionId]?.goal;
    return !!goal && goal.state !== "complete" && goal.state !== "abandoned";
  });
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState("");
  const [working, setWorking] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const locked = useRef(false);
  const exhausted = session?.projection.quotaFailure;
  const refusalId = session?.projection.quotaRefusalId;
  const askHere = ask && !!session && ACCOUNT_PROVIDERS.includes(session.snapshot.provider) && !activeGoal;
  const resume = useStore((s) => s.usageResume[sessionId]);
  const setResume = useStore((s) => s.setUsageResume);
  const resetAt = exhausted ? (askHere ? session?.projection.quotaResetAt : undefined) ?? quotaResetAt(session?.projection.quota) : null;
  const [now, setNow] = useState(() => Date.now());
  const handle = session?.handle;
  const loadTargets = useCallback(() => handle ? api.sessionQuotaTargets(handle) : Promise.resolve([]), [handle]);

  // The countdown moves on by itself; a minute is its finest step.
  useEffect(() => {
    if (resetAt === null) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 15_000);
    return () => clearInterval(timer);
  }, [resetAt]);

  useEffect(() => {
    setOpen(false);
    setSelected("");
    setProblem(null);
  }, [sessionId]);

  useEffect(() => {
    if (!open || !exhausted || askHere || IS_REMOTE) return;
    for (const provider of ACCOUNT_PROVIDERS) void loadAccounts(provider);
  }, [open, exhausted, askHere, loadAccounts]);

  if (!session || !exhausted || (IS_REMOTE && !askHere)) return null;
  const source = session.snapshot.provider;
  const active = ["running", "awaiting_user", "cancelling"].includes(session.projection.foreground) || Boolean(session.inFlightRequestId);
  const heading = t("{provider} reported that this session's usage limit was reached.", { provider: PROVIDER_LABELS[source] });
  const waitControls = (
    <>
      {resetAt !== null && (
        <div className="quota-reset">
          <p className="small quota-reset-countdown">{resetCountdown(resetAt, now)}</p>
          <label className="quota-reset-toggle small">
            <input checked={resume?.armed === true} onChange={(event) => {
              if (askHere) setResume(sessionId, event.target.checked, true);
              else setResume(sessionId, event.target.checked);
            }} type="checkbox" />
            {askHere ? t("Wait for the reset") : t("Continue after usage reset")}
          </label>
          <p className="small muted">
            {resume?.armed
              ? t("Sends “continue” about a minute after the reset, unless you send something first. Stays on while ThingMaker is open.")
              : t("Sends “continue” by itself once the limit resets.")}
          </p>
        </div>
      )}
      {resume?.problem && !resume.armed && <p className="small" role="alert"><ErrorText message={resume.problem} /></p>}
    </>
  );
  if (askHere) {
    if (refusalId !== undefined && session.continuedQuotaRefusalId === refusalId) return null;
    const original = refusedPrompt(session);
    const applyChoice = async (choice: QuotaChoice) => {
      if (choice.kind !== "switch" || refusalId === undefined) return;
      const { provider, accountId, model, effort } = choice;
      const result = await prepare(sessionId, {
        provider, accountId, model, effort: effort ?? null, refusalId,
        ...(original ? { retryRequestId: original.requestId } : {}),
      });
      if (!result) throw new Error(useStore.getState().error?.message ?? t("The continuation could not be prepared. Your original conversation is still available."));
    };
    return (
      <section aria-label={t("Continue after a usage limit")} className="banner quota-recovery quota-choice-list">
        <strong>{heading}</strong>
        {IS_REMOTE ? <p className="small">{t("Choose what to do on the computer.")}</p> : (
          <>
            {waitControls}
            {resetAt === null && <p className="small">{t("Reset time unknown")}</p>}
            <p className="small">{original
              ? t("The provider refused the message before it did any work. Switching accounts will send that message in a new session.")
              : t("Switching accounts prepares a draft in a new session for you to review and send.")}</p>
            {openJobs && <p className="small">{t("Wait for this session and its workers to finish before preparing a continuation.")}</p>}
            {active && <p className="small">{t("Wait for the running turn to finish.")}</p>}
            <QuotaTargetPicker
              blocked={active || openJobs || refusalId === undefined}
              key={refusalId}
              loadTargets={loadTargets}
              resolve={applyChoice}
              switchLabel={original ? t("Switch and resend") : t("Prepare continuation")}
            />
          </>
        )}
      </section>
    );
  }
  const targets: Array<{ key: string; provider: Provider; accountId?: string; label: string; disabled: boolean }> = [];
  for (const provider of ACCOUNT_PROVIDERS) {
    const info = providers?.find((entry) => entry.provider === provider);
    const installed = Boolean(info?.resolved);
    const list = accounts[provider];
    if (list?.length) {
      for (const account of list) {
        if (provider === source && (session.snapshot.accountId ? account.id === session.snapshot.accountId : account.active)) continue;
        targets.push({
          key: JSON.stringify([provider, account.id]), provider, accountId: account.id,
          label: `${PROVIDER_LABELS[provider]} · ${accountName(account)}${account.auth?.account ? ` · ${account.auth.account}` : ""}`,
          disabled: !installed || account.auth?.loggedIn !== true || Boolean(account.auth.setupRequired),
        });
      }
    } else if (provider !== source) {
      targets.push({ key: provider, provider, label: PROVIDER_LABELS[provider], disabled: !installed || info?.auth?.loggedIn !== true || Boolean(info?.auth?.setupRequired) });
    }
  }
  const handoff = session.projection.quotaHandoff;
  const handoffKey = handoff && JSON.stringify([handoff.provider, handoff.accountId]);
  const selection = selected || handoffKey || "";
  const target = targets.find((candidate) => candidate.key === selection && !candidate.disabled);
  const choose = async () => {
    if (!target || locked.current || active) return;
    locked.current = true;
    setWorking(true);
    setProblem(null);
    try {
      const key = await prepare(sessionId, { provider: target.provider, ...(target.accountId ? { accountId: target.accountId } : {}) });
      if (!key) setProblem(useStore.getState().error?.message ?? t("The continuation could not be prepared. Your original conversation is still available."));
    } catch {
      setProblem(t("The continuation could not be prepared. Your original conversation is still available."));
    } finally {
      locked.current = false;
      setWorking(false);
    }
  };
  return (
    <section aria-label={t("Continue after a usage limit")} className="banner quota-recovery">
      <strong>{heading}</strong>
      <p className="small">{t("You can wait for the limit to reset, or prepare a continuation with another signed-in account or provider.")}</p>
      {waitControls}
      <button aria-expanded={open} className="button button-small" disabled={working} onClick={() => setOpen(!open)} type="button">
        {t("Continue with another account or provider")}
      </button>
      {open && (
        <div className="quota-recovery-options">
          <label className="field">
            {t("Continue with")}
            <select aria-label={t("Continue with")} className="select" disabled={working} onChange={(event) => setSelected(event.target.value)} value={selection}>
              <option value="">{t("Choose an account or provider")}</option>
              {targets.map((entry) => <option disabled={entry.disabled} key={entry.key} value={entry.key}>{entry.label}{entry.disabled ? ` · ${t("not available")}` : ""}</option>)}
            </select>
          </label>
          {!targets.some((entry) => !entry.disabled) && <p className="small">{t("Sign in to another account in Providers to continue here.")}</p>}
          <p className="small muted">{autoContinuity ? t("The new session receives a recent excerpt and can consult the private archive of the earlier conversation. Your draft stays editable; nothing is sent until you send it.") : t("The new session receives a limited summary of the conversation. Your draft stays editable; nothing is sent until you send it.")}</p>
          {active && <p className="small">{t("Wait for the running turn to finish.")}</p>}
          <button className="button button-primary button-small" disabled={!target || working || active} onClick={() => void choose()} type="button">
            {working ? t("Preparing continuation…") : t("Prepare continuation")}
          </button>
          {problem && <p className="small" role="alert"><ErrorText message={problem} /></p>}
        </div>
      )}
    </section>
  );
}
