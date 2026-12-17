import { describeError } from "../errorText";
import { t } from "../i18n";

/** Longest error shown as it is; anything longer is clamped with "Details". */
const PLAIN_LIMIT = 160;

/**
 * An error as one or two lines: the short form (a usage limit reads "Usage
 * limit reached · resets 3:10 PM"), with the text as received behind
 * "Details" when there is more to it. Never a wall of payload.
 */
export function ErrorText({ message, format, className = "" }: { message: string; format?: (short: string) => string; className?: string }) {
  const { short, full } = describeError(message);
  const line = format ? format(short) : short;
  if (!full && line.length <= PLAIN_LIMIT) return <span className={`error-text ${className}`}>{line}</span>;
  return (
    <details className={`error-text error-text-details ${className}`}>
      <summary>
        <span className="error-text-line" title={line}>{line}</span>
        <span className="error-text-more">{t("Details")}</span>
      </summary>
      <pre className="error-text-full">{full ?? message}</pre>
    </details>
  );
}
