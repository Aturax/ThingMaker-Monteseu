/**
 * Keeps the crew digest current outside the main window, and rings the chime.
 *
 * The main window holds every session, so it is the one that works the digest
 * out: at most once a second, and only published when what it says changed.
 * The host passes it to the desktop widget and to a paired phone. The chime
 * rings when a session moves into "needs you", "stopped" or "your turn".
 */
import { useEffect } from "react";
import type { CrewState } from "@thingmaker/contracts";
import { api } from "./ipc";
import { chime } from "./chime";
import { crewCards, crewDigest, digestKey, needsChime } from "./crewOverview";
import { isWorkerIn, sessionTitle, useStore, windowFocused } from "./store";

const THROTTLE_MS = 1000;

export function useCrewPublisher(enabled: boolean) {
  useEffect(() => {
    if (!enabled) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let lastKey = "";
    let lastStates: Map<string, CrewState> | null = null;

    const publish = () => {
      timer = null;
      const state = useStore.getState();
      const cards = crewCards({
        sessions: state.sessions,
        records: state.records,
        workspaces: state.workspaces,
        repoInfo: state.repoInfo,
        jobs: state.jobs,
        teams: state.teams,
        notes: state.crewNotes,
        quickWorkspaceIds: new Set(state.quickChats.map((chat) => chat.workspaceId)),
        isWorker: (id, session) => isWorkerIn(state, id, session),
        title: (session) => sessionTitle(session, state.records[session.workspaceId]),
      });
      const states = new Map(cards.map((card) => [card.id, card.state] as const));
      // The first pass only learns where everything stands: a restart does not ring.
      if (lastStates) {
        const viewing = state.view.kind === "session" && windowFocused() ? state.view.sessionId : null;
        const rang = cards.some((card) => card.id !== viewing && needsChime(lastStates!.get(card.id), card.state));
        if (rang) chime(state.settings);
      }
      lastStates = states;
      const digest = crewDigest(cards, Date.now());
      const key = digestKey(digest);
      if (key === lastKey) return;
      lastKey = key;
      void api.crewPublish(digest).catch(() => undefined);
    };

    const schedule = () => {
      if (!timer) timer = setTimeout(publish, THROTTLE_MS);
    };
    schedule();
    const unsubscribe = useStore.subscribe(schedule);
    return () => {
      unsubscribe();
      if (timer) clearTimeout(timer);
    };
  }, [enabled]);
}
