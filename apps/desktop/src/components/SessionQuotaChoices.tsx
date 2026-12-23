import { useCallback, useState } from "react";
import { PROVIDER_LABELS, type JobView, type PendingQuotaChoice, type QuotaChoice, type SessionHandle } from "@thingmaker/contracts";
import { t } from "../i18n";
import { api } from "../ipc";
import { IS_REMOTE } from "../remote/mode";
import { useStore } from "../store";
import { accountName } from "./ProviderAccounts";
import { QuotaChoicePicker, quotaResetLabel } from "./QuotaChoicePicker";

type PausedJob = JobView & { pendingQuotaChoice: PendingQuotaChoice };

function JobChoice({ job, handle, account, group }: { job: PausedJob; handle: SessionHandle; account: string; group: string }) {
  const { id: jobId, pendingQuotaChoice: pending } = job;
  const choiceId = pending.id;
  const [opened, setOpened] = useState(false);
  const loadTargets = useCallback(() => api.delegationJobQuotaTargets({ handle, jobId, choiceId }), [handle, jobId, choiceId]);
  const resolve = async (choice: QuotaChoice) => {
    const current = () => useStore.getState().jobs[handle.id]?.find((entry) => entry.id === jobId)?.pendingQuotaChoice?.id;
    if (current() !== choiceId) return;
    const updated = await api.delegationJobQuotaResolve({ handle, jobId, choiceId, choice });
    if (current() === choiceId && updated.pendingQuotaChoice?.id !== choiceId) useStore.getState().noteJob(updated);
  };
  return (
    <details name={group} onToggle={(event) => { if (event.currentTarget.open) setOpened(true); }}>
      <summary>{job.worker} · {job.task.split("\n")[0]} · {quotaResetLabel(pending.resetsAtUnixMs)}</summary>
      {opened && <QuotaChoicePicker account={account} loadTargets={loadTargets} pending={pending} resolve={resolve} worker={job.worker} />}
    </details>
  );
}

export function SessionQuotaChoices({ sessionId }: { sessionId: string }) {
  const handle = useStore((s) => s.sessions[sessionId]?.handle);
  const jobs = useStore((s) => s.jobs[sessionId]);
  const accounts = useStore((s) => s.accounts);
  if (!handle || !jobs) return null;

  const groups = new Map<string, PausedJob[]>();
  for (const job of jobs) {
    const pending = job.pendingQuotaChoice;
    if (job.status !== "waiting" || !pending) continue;
    const key = JSON.stringify([pending.provider, pending.accountId]);
    const entry = { ...job, pendingQuotaChoice: pending };
    const group = groups.get(key);
    if (group) group.push(entry);
    else groups.set(key, [entry]);
  }
  if (groups.size === 0) return null;

  return (
    <section aria-label={t("Waiting for your choice")} className="banner quota-choice-list">
      <strong role="status">{t("Waiting for your choice")}</strong>
      {IS_REMOTE ? <p className="small">{t("Choose what to do on the computer.")}</p> : [...groups].map(([key, group]) => {
        const source = group[0]!.pendingQuotaChoice;
        const knownAccount = accounts[source.provider]?.find((entry) => entry.id === source.accountId);
        const account = knownAccount ? accountName(knownAccount) : source.accountId === "default" ? t("Main account") : source.accountId;
        const label = `${PROVIDER_LABELS[source.provider]} · ${account}`;
        return (
          <details key={key} open={group.length === 1 ? true : undefined}>
            <summary>{label}{group.length > 1 ? ` · ${t("{count} tasks waiting", { count: group.length })}` : ""}</summary>
            {group.map((job) => <JobChoice account={account} group={`quota-${sessionId}-${key}`} handle={handle} job={job} key={job.pendingQuotaChoice.id} />)}
          </details>
        );
      })}
    </section>
  );
}
