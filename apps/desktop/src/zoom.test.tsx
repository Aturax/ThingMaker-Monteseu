import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ setZoom: vi.fn(async (_level: number) => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ setZoom: mocks.setZoom }) }));
vi.mock("./ipc", () => ({ api: new Proxy({}, { get: () => vi.fn(async () => undefined) }) }));

import { IS_MAC, nextZoom, resetZoom, setZoom, stepZoom, zoomKey, zoomLevel } from "./zoom";
import { ZOOM_INDICATOR_MS, ZoomIndicator } from "./components/ZoomIndicator";
import { useKeyboardShortcuts } from "./shortcuts";
import { windowBounds } from "./artifactView";

const mod = IS_MAC ? { metaKey: true } : { ctrlKey: true };

beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__: object }).__TAURI_INTERNALS__ = {};
  resetZoom();
  mocks.setZoom.mockClear();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  delete (window as unknown as { __TAURI_INTERNALS__?: object }).__TAURI_INTERNALS__;
});

it("reads ⌘ on macOS and Ctrl elsewhere, by the character the key types", () => {
  const key = (key: string, extra: Partial<KeyboardEvent> = {}) => ({ key, code: "", metaKey: false, ctrlKey: false, altKey: false, ...extra });
  expect(zoomKey(key("+", { metaKey: true }), true)).toBe(1);
  expect(zoomKey(key("=", { metaKey: true }), true)).toBe(1);
  expect(zoomKey(key("-", { metaKey: true }), true)).toBe(-1);
  expect(zoomKey(key("0", { metaKey: true }), true)).toBe(0);
  // Ctrl on a Mac is the terminal's, not the zoom's.
  expect(zoomKey(key("-", { ctrlKey: true }), true)).toBeNull();
  expect(zoomKey(key("+", { ctrlKey: true }), false)).toBe(1);
  expect(zoomKey(key("-", { metaKey: true }), false)).toBeNull();
  expect(zoomKey({ ...key("Unidentified", { ctrlKey: true }), code: "NumpadSubtract" }, false)).toBe(-1);
  expect(zoomKey(key("+", { metaKey: true, altKey: true }), true)).toBeNull();
  expect(zoomKey(key("k", { metaKey: true }), true)).toBeNull();
});

it("steps through the browser's levels and stops at the ends", () => {
  expect(nextZoom(1, 1)).toBe(1.1);
  expect(nextZoom(1, -1)).toBe(0.9);
  expect(nextZoom(1.3, -1)).toBe(1.25);
  expect(nextZoom(2, 1)).toBe(2);
  expect(nextZoom(0.5, -1)).toBe(0.5);
});

it("zooms the webview and keeps the level for the next start", () => {
  stepZoom(1);
  stepZoom(1);
  expect(zoomLevel()).toBe(1.25);
  expect(mocks.setZoom).toHaveBeenLastCalledWith(1.25);
  expect(localStorage.getItem("thingmaker.zoom")).toBe("1.25");
  resetZoom();
  expect(mocks.setZoom).toHaveBeenLastCalledWith(1);
  expect(localStorage.getItem("thingmaker.zoom")).toBeNull();
  setZoom(7);
  expect(zoomLevel()).toBe(2);
});

function Shortcuts() {
  useKeyboardShortcuts();
  return <ZoomIndicator />;
}

it("zooms from the keyboard and shows the level with a reset for a few seconds", () => {
  vi.useFakeTimers();
  render(<Shortcuts />);
  act(() => {
    fireEvent.keyDown(window, { key: "+", ...mod });
  });
  expect(zoomLevel()).toBe(1.1);
  expect(screen.getByRole("status").textContent).toBe("110%");
  expect(document.querySelector(".zoom-indicator-on")).not.toBeNull();

  act(() => {
    fireEvent.keyDown(window, { key: "-", ...mod });
    fireEvent.keyDown(window, { key: "-", ...mod });
  });
  expect(screen.getByRole("status").textContent).toBe("90%");

  fireEvent.click(screen.getByRole("button", { name: "Reset" }));
  expect(zoomLevel()).toBe(1);
  expect(screen.getByRole("status").textContent).toBe("100%");
  expect(screen.queryByRole("button", { name: "Reset" })).toBeNull();

  act(() => {
    vi.advanceTimersByTime(ZOOM_INDICATOR_MS.shown + 10);
  });
  expect(document.querySelector(".zoom-indicator-on")).toBeNull();
});

it("stays up while the pointer is on it", () => {
  vi.useFakeTimers();
  render(<ZoomIndicator />);
  act(() => stepZoom(1));
  const pill = document.querySelector(".zoom-indicator") as HTMLElement;
  fireEvent.mouseEnter(pill);
  act(() => {
    vi.advanceTimersByTime(ZOOM_INDICATOR_MS.shown * 3);
  });
  expect(pill.classList.contains("zoom-indicator-on")).toBe(true);
  fireEvent.mouseLeave(pill);
  act(() => {
    vi.advanceTimersByTime(ZOOM_INDICATOR_MS.afterHover + 10);
  });
  expect(pill.classList.contains("zoom-indicator-on")).toBe(false);
});

it("places the artifact view in window points at the zoom", () => {
  expect(windowBounds({ x: 100, y: 52, width: 400, height: 600 }, 1.25)).toEqual({ x: 125, y: 65, width: 500, height: 750, zoom: 1.25 });
});
