/**
 * The sidebar's footer: each provider's usage under its logo, and a dot on
 * the Providers button that is news only until that page has been opened.
 */
import { act, cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => { throw new Error("no invoke in tests"); }), Channel: class {} }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined }) }));

import { Sidebar } from "./components/Sidebar";
import { useStore } from "./store";

const codexUpdate = (latest: string) => ({ codex: { provider: "codex", installed: "1.0.0", latest, updateAvailable: true } });

beforeEach(() => {
  localStorage.clear();
  useStore.setState({
    workspaces: [], records: {}, sessions: {}, sessionOrder: [], expandedArchives: {},
    view: { kind: "home" },
    accounts: {}, accountUsage: {},
    usage: { codex: { primary: { usedPercent: 4, windowSeconds: 18_000 }, secondary: { usedPercent: 8, windowSeconds: 604_800 } } },
    providerVersions: codexUpdate("1.1.0"),
  } as never);
});
afterEach(cleanup);

describe("the sidebar footer", () => {
  it("names each provider's usage by its logo", () => {
    const { container } = render(<Sidebar />);
    expect(screen.getByAltText("Codex logo")).toBeTruthy();
    expect(container.querySelector(".sidebar-meter-name")?.textContent).toBe("");
  });

  it("shows inactive accounts and labels the last known quota of a signed-out profile", () => {
    const auth = { provider: "codex" as const, loggedIn: true };
    const sample = (usedPercent: number) => ({ fetchedAtUnixMs: 1, primary: { usedPercent, windowSeconds: 18_000 } });
    useStore.setState({
      accounts: { codex: [
        { id: "default", provider: "codex", label: "", isDefault: true, active: true, auth },
        { id: "side", provider: "codex", label: "Side", isDefault: false, active: false, auth },
        { id: "away", provider: "codex", label: "Away", isDefault: false, active: false, auth: { ...auth, loggedIn: false } },
      ] },
      accountUsage: { codex: { default: sample(20), side: sample(65), away: sample(25) } },
    } as never);
    render(<Sidebar />);
    expect(within(screen.getByRole("region", { name: /Codex.*Main account/ })).getByText("80%")).toBeTruthy();
    expect(within(screen.getByRole("region", { name: /Codex.*Side/ })).getByText("35%")).toBeTruthy();
    const away = within(screen.getByRole("region", { name: /Codex.*Away/ }));
    expect(away.getByText(/Not signed in.*Last reading/)).toBeTruthy();
    expect(away.getByText("75%")).toBeTruthy();
  });

  it("drops the update dot once Providers has been opened, until a newer release", () => {
    const { container, rerender } = render(<Sidebar />);
    expect(container.querySelector(".badge-dot")).toBeTruthy();
    act(() => useStore.setState({ view: { kind: "signin" } } as never));
    rerender(<Sidebar />);
    act(() => useStore.setState({ view: { kind: "home" } } as never));
    rerender(<Sidebar />);
    expect(container.querySelector(".badge-dot")).toBeNull();
    act(() => useStore.setState({ providerVersions: codexUpdate("1.2.0") } as never));
    rerender(<Sidebar />);
    expect(container.querySelector(".badge-dot")).toBeTruthy();
  });
});
