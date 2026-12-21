import { useStore } from "../store";
import { t } from "../i18n";
import { IconRocket, IconRocketLit } from "./icons";

/**
 * Autopilot for usage limits, beside the context ring: while it is on, the
 * session continues by itself after each usage limit resets, and so do its
 * helpers (autopilot.ts). Not on the phone, which cannot run the waits.
 */
export function AutopilotButton({ sessionId }: { sessionId: string }) {
  const agent = useStore((s) => s.sessions[sessionId]?.snapshot.agentSessionId);
  const on = useStore((s) => Boolean(agent && s.autopilot[agent]));
  const setAutopilot = useStore((s) => s.setAutopilot);
  const label = t("Autopilot: continue after usage limits reset");
  return (
    <button
      aria-label={label}
      aria-pressed={on}
      className={`icon-button autopilot-button${on ? " autopilot-on" : ""}`}
      disabled={!agent}
      onClick={() => setAutopilot(sessionId, !on)}
      title={label}
      type="button"
    >
      {on ? <IconRocketLit /> : <IconRocket />}
    </button>
  );
}
