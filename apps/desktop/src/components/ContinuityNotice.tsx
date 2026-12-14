import { useRef, useState } from "react";
import { t } from "../i18n";
import { IS_REMOTE } from "../remote/mode";
import { sessionContinuation, useStore } from "../store";

export function ContinuityNotice({ sessionId }: { sessionId: string }) {
  // A closed notice stays closed for this continuation; a later one shows again.
  const archive = useStore((s) => {
    const entry = sessionContinuation(s.sessions[sessionId], s.continuations);
    return entry?.noticeClosed ? undefined : entry?.archive;
  });
  const exportContinuity = useStore((s) => s.exportContinuity);
  const closeNotice = useStore((s) => s.closeContinuityNotice);
  const [busy, setBusy] = useState(false);
  const locked = useRef(false);
  if (!archive) return null;
  const save = async () => {
    if (locked.current) return;
    locked.current = true;
    setBusy(true);
    try { await exportContinuity(sessionId); } catch { /* The store reports errors. */ } finally { locked.current = false; setBusy(false); }
  };
  return (
    <section aria-label={t("Continuity archive")} className="banner continuity-notice">
      {/* Closing hides only this notice: the leader keeps the archive, and
          Export continuity stays in the session's menu and in Settings. */}
      <button aria-label={t("Close")} className="icon-button icon-button-xs continuity-notice-close" onClick={() => void closeNotice(sessionId).catch(() => undefined)} title={t("Hide this notice. The new leader can still read the archive.")} type="button">×</button>
      <strong>{t("Private continuity archive available")}</strong>
      <p className="small">{t("The new leader can consult the earlier visible conversation a page at a time. Hidden reasoning, binary files and unsent drafts are not in it.")}</p>
      {/* A path on the computer, and the export, mean nothing on a phone. */}
      {!IS_REMOTE && <details><summary>{t("Archive location")}</summary><span className="small mono">{archive.path}</span></details>}
      {!IS_REMOTE && <button className="button button-small" disabled={busy} onClick={() => void save()} type="button">{busy ? t("Exporting…") : t("Export continuity…")}</button>}
    </section>
  );
}
