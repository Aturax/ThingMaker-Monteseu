import type { Projection } from "../projection";
import { t } from "../i18n";
import { ErrorText } from "./ErrorText";

/**
 * The line under the prompt about prompts that went wrong: the latest
 * submission, while it is the one that was refused or left uncertain (one
 * accepted after it means the problem has passed), and the latest steer.
 */
export function SubmissionStatus({ projection }: { projection: Pick<Projection, "submissions" | "steers"> }) {
  const last = [...projection.submissions.entries()].at(-1);
  const failed = last && (last[1].state === "rejected" || last[1].state === "outcome_unknown") ? last : undefined;
  const steer = [...projection.steers.entries()].at(-1);
  if (!failed && !steer) return null;
  return (
    <>
      {failed && (() => {
        const head = t("last submission {id}: {state}", { id: String(failed[0]).slice(0, 8), state: String(failed[1].state).replace("_", " ") });
        return failed[1].message
          ? <ErrorText className="small muted" format={(short) => `${head} · ${short}`} message={failed[1].message} />
          : <span className="small muted">{head}</span>;
      })()}
      {steer && (
        <span className="small muted" key={steer[0]}>
          {t("steer {id}: {state}", { id: steer[0], state: steer[1].replace("_", " ") })}
        </span>
      )}
    </>
  );
}
