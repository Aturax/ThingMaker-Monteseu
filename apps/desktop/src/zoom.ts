/**
 * The window's zoom, the way a browser does it: ⌘ on macOS (Ctrl on Windows)
 * with + to zoom in, − to zoom out and 0 to go back to 100%. It is the
 * webview's own page zoom, so the whole interface lays itself out again at the
 * new size, and the level is kept on this computer for the next start.
 *
 * The phone's screens never zoom this way: Android has its own text size.
 */
import { useSyncExternalStore } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { IS_REMOTE } from "./remote/mode";

/** The levels ⌘+ and ⌘− step through, as in Chrome and Safari. */
export const ZOOM_STEPS = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2] as const;
const MIN_ZOOM = 0.5;
const MAX_ZOOM = 2;

const KEY = "thingmaker.zoom";

function readZoom(): number {
  try {
    const value = Number(localStorage.getItem(KEY));
    return (ZOOM_STEPS as readonly number[]).includes(value) ? value : 1;
  } catch {
    return 1;
  }
}

/** The level, and how many times it was changed here: each change shows the indicator again, even one that hits a limit. */
export interface ZoomState {
  level: number;
  changes: number;
}

let state: ZoomState = { level: readZoom(), changes: 0 };
const listeners = new Set<() => void>();

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Only the main window of the desktop app has a webview to zoom. */
function zoomable(): boolean {
  return !IS_REMOTE && typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

function apply(level: number): void {
  if (!zoomable()) return;
  try {
    void getCurrentWebview().setZoom(level).catch(() => undefined);
  } catch {
    // No webview to zoom (a test, or a page outside the app).
  }
}

export function zoomLevel(): number {
  return state.level;
}

export function subscribeZoom(listener: () => void): () => void {
  return subscribe(listener);
}

export function useZoom(): ZoomState {
  return useSyncExternalStore(subscribe, () => state);
}

export function setZoom(level: number): void {
  const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, level));
  if (next !== state.level) apply(next);
  state = { level: next, changes: state.changes + 1 };
  try {
    if (next === 1) localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, String(next));
  } catch {
    // Remembering the level is a convenience.
  }
  listeners.forEach((listener) => listener());
}

/** The next level up (1) or down (−1) from `level`, which may sit between two steps. */
export function nextZoom(level: number, direction: 1 | -1): number {
  if (direction > 0) return ZOOM_STEPS.find((step) => step > level + 0.001) ?? MAX_ZOOM;
  return [...ZOOM_STEPS].reverse().find((step) => step < level - 0.001) ?? MIN_ZOOM;
}

export function stepZoom(direction: 1 | -1): void {
  setZoom(nextZoom(state.level, direction));
}

export function resetZoom(): void {
  setZoom(1);
}

/** Puts back the level kept from the last time. */
export function restoreZoom(): void {
  if (state.level !== 1) apply(state.level);
}

/**
 * What a key press asks of the zoom: 1 in, −1 out, 0 back to 100%, or null.
 * The key is read by the character it types, so it works on any layout
 * (Spanish has + on its own key); the numeric keypad counts too.
 */
export function zoomKey(event: Pick<KeyboardEvent, "key" | "code" | "metaKey" | "ctrlKey" | "altKey">, mac: boolean): 1 | -1 | 0 | null {
  const mod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!mod || event.altKey) return null;
  if (event.key === "+" || event.key === "=" || event.code === "NumpadAdd") return 1;
  if (event.key === "-" || event.key === "_" || event.code === "NumpadSubtract") return -1;
  if (event.key === "0" || event.code === "Numpad0") return 0;
  return null;
}

export const IS_MAC = typeof navigator !== "undefined" && /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);
