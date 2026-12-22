/**
 * When a spent subscription can work again: the latest refill among its
 * used-up windows (with the 5h and the 7d both spent, usage is back only when
 * the later one refills). Shown on the active account, in the warning color,
 * only while a limit is hit.
 */
import { useEffect, useState } from "react";
import type { Provider } from "@thingmaker/contracts";
import { useStore } from "../store";
import { t } from "../i18n";
import { resetTime, untilText } from "./UsageMeter";

/** The Unix ms usage is back at, or null when no window is used up. */
export function useUsageBackAt(provider: Provider): number | null {
  const usage = useStore((s) => s.usage[provider]);
  const [now, setNow] = useState(() => Date.now());
  const windows = usage ? (usage.windows ?? [usage.primary, usage.secondary]).filter((window): window is NonNullable<typeof window> => !!window) : [];
  const back = windows
    .filter((window) => Math.round(window.usedPercent) >= 100)
    .map((window) => resetTime(window, usage?.fetchedAtUnixMs ?? 0))
    .filter((at): at is number => at !== null && at > now)
    .reduce<number | null>((latest, at) => (latest === null || at > latest ? at : latest), null);
  // Keep the countdown current while it is shown.
  useEffect(() => {
    if (back === null) return;
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, [back]);
  return back;
}

/** "Usage back in 2h 44m, at 20:20" (with the weekday when over a day away). */
export function usageBackText(at: number, now = Date.now()): string {
  const time = new Date(at).toLocaleString(undefined, { weekday: at - now > 86_400_000 ? "short" : undefined, hour: "2-digit", minute: "2-digit" });
  return t("Usage back in {when}, at {time}", { when: untilText(at - now), time });
}

export function UsageBack({ provider, className = "small" }: { provider: Provider; className?: string }) {
  const at = useUsageBackAt(provider);
  if (at === null) return null;
  return <span className={`${className} chip-warn-text usage-back`}>{usageBackText(at)}</span>;
}
