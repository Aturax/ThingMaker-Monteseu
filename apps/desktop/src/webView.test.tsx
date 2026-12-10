/** The Web tab shows the page first; everything else waits under a closed Options line. */
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WebAction, WebFrame } from "@thingmaker/contracts";

const frame: WebFrame = {
  storeUrl: "https://chromewebstore.google.com/detail/browse/x", enabled: true, activity: "", revision: 1, navigation: 1,
  url: "https://example.com/", image: "AAAA", choices: [], width: 1200, height: 600,
  scroll: { top: 0, height: 1800, view: 600 },
};
const signIns = { available: true, sources: [{ id: "arc:Default", label: "Arc" }, { id: "firefox:abc.default", label: "Firefox · default" }], sites: 2 };
const webControl = vi.fn(async (_handle: unknown, action: WebAction): Promise<WebFrame> => {
  if (action.kind === "signIns" || action.kind === "forgetSignIns") return { ...frame, signIns: { ...signIns, sites: action.kind === "forgetSignIns" ? 0 : 2 } };
  if (action.kind === "importSignIns") return { ...frame, signIns: { ...signIns, sites: 3, imported: 14 } };
  if (action.kind === "scroll") await new Promise((resolve) => setTimeout(resolve, 20));
  return frame;
});
vi.mock("./ipc", () => ({ api: { webControl: (handle: unknown, action: WebAction) => webControl(handle, action), openExternal: vi.fn() } }));

import { WebView } from "./components/WebView";

afterEach(() => { cleanup(); webControl.mockClear(); });

const handle = { id: "s1", attachmentGeneration: "1" } as never;
const sent = (kind: WebAction["kind"]) => webControl.mock.calls.map(([, action]) => action).filter((action) => action.kind === kind);

describe("the Web tab", () => {
  it("keeps every option closed under Options, below the page", async () => {
    const { container } = render(<WebView handle={handle} />);
    const page = await screen.findByAltText("Shared browser page");
    // The address bar shows where the page is; clicks map onto the page's own size.
    expect((screen.getByRole("textbox", { name: "Search or enter a URL" }) as HTMLInputElement).value).toBe("https://example.com/");
    expect(page.getAttribute("style")).toContain("1200 / 600");
    const options = container.querySelector("details.web-options") as HTMLDetailsElement;
    expect(options.open).toBe(false);
    expect(page.compareDocumentPosition(options) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    for (const name of ["Add to Chrome", "Pair OpenCode Browse", "Show lent tabs"]) expect(options.contains(screen.getByRole("button", { name, hidden: true }))).toBe(true);
    expect(sent("signIns")).toEqual([]);
  });

  it("imports sign-ins from a chosen browser for chosen sites, and forgets them after asking", async () => {
    const { container } = render(<WebView handle={handle} />);
    await screen.findByAltText("Shared browser page");
    const options = container.querySelector("details.web-options") as HTMLDetailsElement;
    act(() => {
      options.open = true;
      options.dispatchEvent(new Event("toggle"));
    });
    expect(await screen.findByText(/Saved for 2 sites/)).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Import sign-ins from"), { target: { value: "firefox:abc.default" } });
    fireEvent.change(screen.getByLabelText("Only these sites"), { target: { value: "github.com" } });
    fireEvent.click(screen.getByRole("button", { name: "Import sign-ins" }));
    expect(await screen.findByText("Imported 14 cookies.")).toBeTruthy();
    expect(sent("importSignIns")).toEqual([{ kind: "importSignIns", source: "firefox:abc.default", sites: "github.com" }]);

    fireEvent.click(screen.getByRole("button", { name: "Forget saved sign-ins" }));
    expect(sent("forgetSignIns")).toEqual([]);
    fireEvent.click(screen.getByRole("button", { name: "Forget" }));
    await waitFor(() => expect(sent("forgetSignIns")).toHaveLength(1));
    expect(await screen.findByText(/Sign in to a site here once/)).toBeTruthy();
  });

  it("adds up quick wheel ticks into one scroll, and scrolls from its own scrollbar", async () => {
    render(<WebView handle={handle} />);
    const page = await screen.findByAltText("Shared browser page");
    await waitFor(() => expect(sent("frame").length).toBeGreaterThan(0));
    for (const dy of [40, 40, 40]) fireEvent.wheel(page, { deltaY: dy });
    await waitFor(() => expect(sent("scroll").map((action) => (action as { dy: number }).dy)).toEqual([40, 80]));

    const bar = screen.getByRole("scrollbar", { name: "Scroll the page" });
    expect(bar.getAttribute("aria-valuenow")).toBe("0");
    bar.getBoundingClientRect = () => ({ top: 0, height: 300, left: 0, width: 10, right: 10, bottom: 300, x: 0, y: 0, toJSON: () => ({}) });
    fireEvent.pointerDown(bar, { clientY: 300, pointerId: 1 });
    await waitFor(() => expect(sent("scrollTo")).toEqual([{ kind: "scrollTo", navigation: 1, fraction: 1 }]));
  });
});
