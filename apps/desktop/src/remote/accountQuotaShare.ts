/**
 * The per-account quota the computer measures, shown on the phone too.
 *
 * The phone may not list accounts or probe them (the computer does that, and
 * only while its window is in front), so the computer publishes what it has
 * read — each account's name and last reading, nothing that can act on an
 * account — as a preference, and the phone reads it from there.
 */

import { useEffect, useState } from "react";
import type { AccountView, Provider, UsageSnapshot } from "@thingmaker/contracts";
import { api } from "../ipc";
import { useStore } from "../store";
import { IS_REMOTE } from "./mode";

const KEY = "accountQuotas";

export type SharedAccountQuotas = {
  accounts: Partial<Record<Provider, AccountView[]>>;
  accountUsage: Partial<Record<Provider, Record<string, UsageSnapshot | null>>>;
};

/** On the computer: publishes the accounts and their readings when they change. */
export function usePublishAccountQuotas() {
  useEffect(() => {
    if (IS_REMOTE) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let last = "";
    const publish = () => {
      const { accounts, accountUsage } = useStore.getState();
      const body: SharedAccountQuotas = {
        accounts: Object.fromEntries(Object.entries(accounts).map(([provider, list]) => [provider, list?.map(({ conflicts: _conflicts, ...account }) => account)])),
        accountUsage,
      };
      const text = JSON.stringify(body);
      if (text === last) return;
      last = text;
      void api.prefSet(KEY, body).catch(() => undefined);
    };
    const stop = useStore.subscribe((state, previous) => {
      if (state.accounts === previous.accounts && state.accountUsage === previous.accountUsage) return;
      clearTimeout(timer);
      timer = setTimeout(publish, 1500);
    });
    publish();
    return () => {
      stop();
      clearTimeout(timer);
    };
  }, []);
}

/** On the phone: what the computer last published, refreshed every few seconds. */
export function useSharedAccountQuotas(): SharedAccountQuotas | null {
  const [shared, setShared] = useState<SharedAccountQuotas | null>(null);
  useEffect(() => {
    if (!IS_REMOTE) return;
    let stopped = false;
    const read = async () => {
      const value = await api.prefGet<SharedAccountQuotas>(KEY).catch(() => null);
      if (!stopped && value && typeof value === "object" && value.accounts) setShared((current) => (JSON.stringify(current) === JSON.stringify(value) ? current : value));
    };
    void read();
    const timer = setInterval(() => void read(), 8000);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, []);
  return shared;
}
