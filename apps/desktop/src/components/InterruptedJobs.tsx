import { useState } from "react";
import { PROVIDER_LABELS, type InterruptedJob } from "@thingmaker/contracts";
import { t } from "../i18n";
import { IS_REMOTE } from "../remote/mode";
import { asError, useStore } from "../store";

/** The team jobs of this session that were cut short, to relaunch or discard. */
export function SessionInterruptedJobs({ sessionId }: { sessionId: string }) {
  const agentSessionId = useStore((s) => s.sessions[sessionId]?.snapshot.agentSessionId);
  const all = useStore((s) => s.interruptedJobs);
  const relaunch = useStore((s) => s.relaunchInterrupted);
  const discard = useStore((s) => s.discardInterrupted);
  const [busy, setBusy] = useState(false);
  const [problems, setProblems] = useState<string[]>([]);
  const jobs = agentSessionId ? all.filter((job) => job.agentSessionId === agentSessionId) : [];
  if (IS_REMOTE || (jobs.length === 0 && problems.length === 0)) return null;

  const run = async (work: () => Promise<string[] | void>) => {
    setBusy(true);
    try {
      setProblems((await work()) ?? []);
    } catch (error) {
      setProblems([asError(error).message]);
    } finally {
      setBusy(false);
    }
  };
  const actions = (ids: string[], all: boolean) => (
    <>
      <button className="button button-small" disabled={busy} onClick={() => void run(() => relaunch(sessionId, ids))} type="button">
        {all ? t("Relaunch all") : t("Relaunch")}
      </button>
      <button className="button button-small" disabled={busy} onClick={() => void run(() => discard(ids))} type="button">
        {all ? t("Discard all") : t("Discard")}
      </button>
    </>
  );

  return (
    <section aria-label={t("Unfinished team tasks")} className="banner interrupted-jobs-list">
      {jobs.length > 0 && (
        <>
          <strong role="status">{t("Unfinished team tasks")}</strong>
          <p className="small">{t("They were cut short when ThingMaker or this session closed. A relaunched task goes to a new worker, which first checks what is already done.")}</p>
          {jobs.map((job) => (
            <div className="row wrap" key={job.id}>
              <details>
                <summary>{job.worker} · {PROVIDER_LABELS[job.provider]} · {job.task.trim().split("\n")[0]}</summary>
                <p className="small interrupted-task">{job.task}</p>
              </details>
              {actions([job.id], false)}
            </div>
          ))}
          {jobs.length > 1 && <div className="row wrap">{actions(jobs.map((job) => job.id), true)}</div>}
        </>
      )}
      {problems.length > 0 && (
        <div className="row wrap" role="alert">
          <span className="small">{problems.join(" ")}</span>
          <button className="button button-small" onClick={() => setProblems([])} type="button">{t("Close")}</button>
        </div>
      )}
    </section>
  );
}

/** Which other conversations have interrupted jobs, so none is forgotten. */
export function InterruptedJobsBanner() {
  const jobs = useStore((s) => s.interruptedJobs);
  const sessions = useStore((s) => s.sessions);
  const view = useStore((s) => s.view);
  const workspaces = useStore((s) => s.workspaces);
  const selectSession = useStore((s) => s.selectSession);
  const openSession = useStore((s) => s.openSession);
  if (IS_REMOTE) return null;
  const viewed = view.kind === "session" ? sessions[view.sessionId]?.snapshot.agentSessionId : undefined;
  const groups = new Map<string, InterruptedJob[]>();
  for (const job of jobs) {
    if (job.agentSessionId !== viewed) groups.set(job.agentSessionId, [...(groups.get(job.agentSessionId) ?? []), job]);
  }
  if (groups.size === 0) return null;
  const open = (job: InterruptedJob) => {
    const live = Object.values(sessions).find((session) => session.snapshot.agentSessionId === job.agentSessionId);
    if (live) selectSession(live.handle.id);
    else void openSession(job.workspaceId, { mode: "resume", session_id: job.agentSessionId });
  };
  return (
    <div className="banner banner-attention" role="status">
      <strong>{t("Unfinished team tasks in")}:</strong>{" "}
      {[...groups].map(([id, [job, ...rest]]) => {
        const folder = workspaces.find((workspace) => workspace.id === job!.workspaceId)?.displayPath.split(/[\\/]/).filter(Boolean).pop();
        return (
          <button className="link" key={id} onClick={() => open(job!)} type="button">
            {job!.title ?? t("Untitled session")}{folder ? ` · ${folder}` : ""} ({rest.length + 1})
          </button>
        );
      })}
    </div>
  );
}
