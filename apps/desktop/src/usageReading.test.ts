/** The sidebar's account usage: a session's bare "allowed" must not erase a measured reading. */
import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => null), Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));

import { useStore } from "./store";
import { api } from "./ipc";

const measured = { provider: "claude" as const, status: "allowed" as const, observedAtUnixMs: 1, windows: [{ kind: "five_hour", usedPercent: 38, windowMinutes: 300 }] };
const bare = { provider: "claude" as const, status: "allowed" as const, observedAtUnixMs: 2, windows: [] };

describe("account usage readings", () => {
  it("keeps a measured reading when a session reports only that it is allowed", () => {
    useStore.setState({ usage: {} });
    useStore.getState().noteQuota(measured);
    useStore.getState().noteQuota(bare);
    expect(useStore.getState().usage.claude?.primary?.usedPercent).toBe(38);
  });

  it("keeps the 5h window when a later reading reports only the 7d one", () => {
    const future = Math.floor(Date.now() / 1000) + 3600;
    useStore.setState({ usage: {}, quotas: {} });
    useStore.getState().noteQuota({ ...measured, observedAtUnixMs: Date.now() - 1000, windows: [{ kind: "five_hour", usedPercent: 38, windowMinutes: 300, resetsAt: future }] });
    useStore.getState().noteQuota({ ...measured, observedAtUnixMs: Date.now(), windows: [{ kind: "seven_day", usedPercent: 60, windowMinutes: 10080 }] });
    const usage = useStore.getState().usage.claude;
    expect(usage?.primary).toMatchObject({ usedPercent: 38, windowSeconds: 18000 });
    expect(usage?.secondary).toMatchObject({ usedPercent: 60, windowSeconds: 604800 });
  });

  it("drops a carried 5h window once its reset time has passed", () => {
    const past = Math.floor(Date.now() / 1000) - 60;
    useStore.setState({ usage: {}, quotas: {} });
    useStore.getState().noteQuota({ ...measured, observedAtUnixMs: Date.now() - 1000, windows: [{ kind: "five_hour", usedPercent: 38, windowMinutes: 300, resetsAt: past }] });
    useStore.getState().noteQuota({ ...measured, observedAtUnixMs: Date.now(), windows: [{ kind: "seven_day", usedPercent: 60, windowMinutes: 10080 }] });
    const usage = useStore.getState().usage.claude;
    expect(usage?.primary).toMatchObject({ windowSeconds: 604800 });
    expect(usage?.secondary).toBeUndefined();
  });

  it("clears a refusal once a turn is allowed again", () => {
    useStore.setState({ usage: {}, quotas: {} });
    useStore.getState().noteQuota({ ...bare, status: "rejected", windows: [{ kind: "five_hour", resetsAt: 9 }] });
    expect(useStore.getState().usage.claude?.limitReached).toBe(true);
    useStore.getState().noteQuota(bare);
    expect(useStore.getState().usage.claude).toBeNull();
  });
});

it("keeps every Antigravity model bucket with its own label and reset", () => {
  useStore.setState({ usage: {} });
  useStore.getState().noteQuota({ provider: "gemini", status: "warning", observedAtUnixMs: 10, windows: [
    { kind: "gemini-five-hour", usedPercent: 20, windowMinutes: 300, resetsAt: 100 },
    { kind: "gemini-weekly", usedPercent: 40, windowMinutes: 10080, resetsAt: 200 },
    { kind: "3p-weekly", usedPercent: 100, windowMinutes: 10080, resetsAt: 300 },
  ] });
  const usage = useStore.getState().usage.gemini!;
  expect(usage.windows?.map(w => w.label)).toEqual(["Gemini · 5h", "Gemini · 7d", "Claude/GPT · 7d"]);
  expect(usage.windows?.[2]?.resetAtUnix).toBe(300);
  expect(usage.limitReached).toBe(false);
});

it("does not put an unlabelled active reading on the main profile before loading accounts", () => {
  useStore.setState({ accounts: {}, usage: {}, quotas: {}, accountUsage: {} });
  useStore.getState().noteQuota(measured);
  expect(useStore.getState().usage.claude?.primary?.usedPercent).toBe(38);
  expect(useStore.getState().accountUsage.claude).toBeUndefined();
});

it("samples signed-in profiles independently, without changing the active account", async () => {
  const auth = { provider: "claude" as const, loggedIn: true };
  useStore.setState({ usage: {}, quotas: {}, accountUsage: {}, accounts: { claude: [
    { id: "default", provider: "claude", label: "", active: true, isDefault: true, auth },
    { id: "work", provider: "claude", label: "Work", active: false, isDefault: false, auth },
    { id: "away", provider: "claude", label: "Away", active: false, isDefault: false, auth: { ...auth, loggedIn: false } },
  ] } });
  const probe = vi.spyOn(api, "providerAccountQuota").mockImplementation(async (_provider, account) => ({
    ...measured, windows: [{ ...measured.windows[0]!, usedPercent: account === "work" ? 75 : 12 }],
  }));
  try {
    await useStore.getState().refreshAccountQuotas("claude");
    expect(probe.mock.calls).toEqual([["claude", "default"], ["claude", "work"]]);
    const { accountUsage, usage, accounts } = useStore.getState();
    expect(accountUsage.claude?.work?.primary?.usedPercent).toBe(75);
    expect(accountUsage.claude?.default?.primary?.usedPercent).toBe(12);
    expect(usage.claude?.primary?.usedPercent).toBe(12);
    expect(accounts.claude?.find((account) => account.active)?.id).toBe("default");
    useStore.getState().noteQuota({ ...bare, status: "rejected" }, "work");
    expect(useStore.getState().accountUsage.claude?.work?.limitReached).toBe(true);
    expect(useStore.getState().usage.claude?.limitReached).toBe(false);
  } finally {
    probe.mockRestore();
  }
});
