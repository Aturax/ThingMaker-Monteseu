import { useStore } from "../store";
import { t } from "../i18n";
import { ErrorText } from "./ErrorText";

/** What an error says about trying again, in words. */
function retryLabel(retry: string): string {
  switch (retry) {
    case "never":
      return t("trying again will not help");
    case "read_only":
      return t("safe to try again");
    case "after_reconcile":
      return t("try again once reconnected");
    case "user_action":
      return t("check before trying again");
    default:
      return retry;
  }
}

/** The app's last error, over the conversation: a refused send, steer or queue among them. */
export function ErrorBanner() {
  const error = useStore((s) => s.error);
  const clearError = useStore((s) => s.clearError);
  if (!error) return null;
  return (
    <div className="banner banner-error" role="alert">
      <strong>{error.code}</strong> <ErrorText message={error.message} />
      <span className="muted"> ({retryLabel(error.retry)})</span>{" "}
      <button className="link" onClick={clearError} type="button">
        {t("dismiss")}
      </button>
    </div>
  );
}
