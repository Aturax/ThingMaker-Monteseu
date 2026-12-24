/**
 * An error as a line a person can read.
 *
 * Providers append their structured payload to what they refuse with:
 * Claude's usage limit arrives as `The agent rejected the request: Internal
 * error: You've hit your 5-hour limit · resets 3:10pm (Europe/Madrid):
 * {"poolId":"plan",…}`, a kilobyte of JSON. Wherever an error is shown
 * (the line under the prompt, the error banner, a paused queue, the outbox)
 * the short line is what is shown and the whole text is one click away.
 */
import { t } from "./i18n";
import { limitWords } from "./projection";
import { isQuotaExhaustion } from "./quotaRecovery";
import { startReason } from "./startReason";
import { formatResetClock } from "./usageReset";

export type ErrorDescription = {
  /** One line, without the payload. */
  short: string;
  /** The text as received, when it says more than `short`. */
  full: string | null;
};

/** The reset a limit refusal names in its payload, in Unix ms. */
export function resetInMessage(message: string): number | null {
  const iso = /"resetsAt"\s*:\s*"([^"]+)"/.exec(message)?.[1];
  const parsed = iso ? Date.parse(iso) : Number.NaN;
  if (Number.isFinite(parsed)) return parsed;
  const epoch = /"resetsAt"\s*:\s*(\d{9,13})\b/.exec(message)?.[1];
  if (!epoch) return null;
  const value = Number(epoch);
  return value > 100_000_000_000 ? value : value * 1000;
}

/** Where a provider's structured payload starts, or -1. */
function payloadStart(text: string): number {
  return text.search(/:?\s*[{[]\s*"/);
}

export function describeError(message: string, now: number = Date.now()): ErrorDescription {
  const text = message.trim();
  if (isQuotaExhaustion(text)) {
    const reset = resetInMessage(text);
    if (reset !== null) return { short: t("Usage limit reached · resets {clock}", { clock: formatResetClock(reset, now) }), full: text };
    const from = text.search(/The agent rejected the request:/i);
    const words = limitWords(from >= 0 ? text.slice(from) : text);
    return { short: words ? t("Usage limit reached: {reason}", { reason: words }) : t("Usage limit reached"), full: text };
  }
  const start = payloadStart(text);
  if (start > 0) return { short: `${text.slice(0, start).trim().replace(/[:\s]+$/, "")} …`, full: text };
  return { short: startReason(text), full: null };
}
