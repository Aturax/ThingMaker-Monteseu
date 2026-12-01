import { expect, it, vi } from "vitest";

vi.mock("./ipc", () => ({ api: new Proxy({}, { get: () => vi.fn(async () => undefined) }) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined, setZoom: async () => undefined }) }));

import { fitComposer } from "./components/SessionPanel";

function composer(scrollHeight: number) {
  const element = document.createElement("textarea");
  element.style.maxHeight = "152px";
  Object.defineProperty(element, "scrollHeight", { configurable: true, get: () => scrollHeight });
  return element;
}

it("does not scroll a line that measures a pixel over at 110% or 125%", () => {
  const element = composer(33);
  fitComposer(element);
  expect(element.style.height).toBe("33px");
  expect(element.style.overflowY).toBe("hidden");
});

it("scrolls once the text is past its seven lines", () => {
  const element = composer(240);
  fitComposer(element);
  expect(element.style.overflowY).toBe("auto");
});
