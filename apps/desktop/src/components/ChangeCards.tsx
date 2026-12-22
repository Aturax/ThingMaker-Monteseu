/**
 * Transcript cards that summarise work the session did (CTX/GIT surfaces).
 *
 * Each reports facts from a source named on the card itself: the edited
 * files come from the tool calls, and the tests card reads the tool call's
 * own shell result. Neither is derived from the model's prose, and a count is
 * only shown when a runner printed one (with the matched line available on
 * hover), so nothing here can claim a result that did not happen.
 *
 * What a session changed on disk is not a transcript card: the diff is in the
 * Changes view, reached from the session header and the Views menu.
 */
import { useState } from "react";
import { t } from "../i18n";
import type { EditedFile, TestRun } from "../toolSummary";
import { IconAlertCircle, IconCheckCircle } from "./icons";

const KIND_MARK: Record<string, string> = { added: "A", modified: "M", deleted: "D", renamed: "R", mode_changed: "T" };

/** A file change's kind, in words. */
function kindWord(kind: string): string {
  switch (kind) {
    case "added":
      return t("added");
    case "modified":
      return t("modified");
    case "edited":
      return t("edited");
    case "deleted":
      return t("deleted");
    case "renamed":
      return t("renamed");
    case "mode_changed":
      return t("mode changed");
    default:
      return kind.replace("_", " ");
  }
}

/**
 * A path with the directory truncating and the file name kept whole: the file
 * name is what identifies the row, so it must not be the part that is elided.
 */
function FilePath({ path, title }: { path: string; title?: string }) {
  const cut = path.lastIndexOf("/");
  const directory = cut < 0 ? "" : path.slice(0, cut + 1);
  const name = cut < 0 ? path : path.slice(cut + 1);
  return (
    <span className="file-path" title={title ?? path}>
      {directory && <span className="file-dir">{directory}</span>}
      <span className="file-name">{name}</span>
    </span>
  );
}

/**
 * A test run, from the shell result of the tool call that ran it. The exit
 * code decides pass or fail; a printed count is shown next to it when the
 * runner stated one.
 */
export function TestsCard({ run, millis }: { run: TestRun; millis: number | null }) {
  const [showOutput, setShowOutput] = useState(false);
  const counts = run.counts;
  const total = counts ? (counts.total ?? counts.passed + counts.failed) : null;

  return (
    <section className={`card work-card ${run.ok ? "work-ok" : "work-fail"}`}>
      <header className="work-head">
        <span className={`work-glyph ${run.ok ? "glyph-ok" : "glyph-fail"}`}>{run.ok ? <IconCheckCircle size={14} /> : <IconAlertCircle size={14} />}</span>
        <span className="work-title">{t("Tests")}</span>
        <span className="work-meta">
          {counts ? (
            <span title={t("read from the runner output: {evidence}", { evidence: counts.evidence })}>
              {t("{passed}/{total} passed", { passed: counts.passed, total: total ?? "?" })}
              {counts.failed > 0 ? `, ${t("{n} failed", { n: counts.failed })}` : ""}
            </span>
          ) : (
            <span title={t("exit code {code}; the runner printed no count", { code: String(run.exitCode) })}>{run.ok ? t("passed") : t("failed")}</span>
          )}
        </span>
        {millis !== null && <span className="work-counts muted">{millis >= 1000 ? `${(millis / 1000).toFixed(millis >= 10_000 ? 0 : 1)}s` : `${millis}ms`}</span>}
        {run.output && (
          <button className="button button-small" onClick={() => setShowOutput(!showOutput)} type="button">
            {showOutput ? t("Hide output") : t("View output")}
          </button>
        )}
      </header>
      {run.command && (
        <p className="work-command mono small" title={t("the command this tool call ran")}>
          {run.command}
        </p>
      )}
      {!run.ok && !counts && <p className="small muted">{t("Exit code {code}. The runner printed no summary line, so no count is shown.", { code: String(run.exitCode) })}</p>}
      {showOutput && <pre className="text work-output">{run.output}</pre>}
    </section>
  );
}

/** Files a tool call reported writing, as returned by Kit's `edit` tool. */
export function EditedFilesList({ files }: { files: EditedFile[] }) {
  return (
    <ul className="work-files work-files-inline">
      {files.map((file) => (
        <li key={`${file.status}-${file.path}`}>
          <span className={`file-kind kind-${file.status === "edited" ? "modified" : file.status}`} title={kindWord(file.status)}>
            {KIND_MARK[file.status === "edited" ? "modified" : file.status] ?? "?"}
          </span>
          <FilePath path={file.path} />
          <span className="work-counts muted">{kindWord(file.status)}</span>
        </li>
      ))}
    </ul>
  );
}
