import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { AttachmentSnapshot, Snapshot } from "@thingmaker/contracts";

const mocks = vi.hoisted(() => ({ api: {} as Record<string, ReturnType<typeof vi.fn>> }));
vi.mock("./ipc", () => ({ api: new Proxy(mocks.api, { get: (target, key: string) => target[key] ??= vi.fn(async () => undefined) }) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("@tauri-apps/api/webview", () => ({ getCurrentWebview: () => ({ onDragDropEvent: async () => () => undefined, setZoom: async () => undefined }) }));

import { api } from "./ipc";
import { useStore, EMPTY_SESSION_USAGE, type LiveSession } from "./store";
import { emptyProjection } from "./projection";
import { SessionPanel } from "./components/SessionPanel";
import { AttachmentChips } from "./components/AttachmentChips";

globalThis.ResizeObserver ??= class { observe() {} unobserve() {} disconnect() {} } as unknown as typeof ResizeObserver;
const initial = useStore.getState();
const picture: AttachmentSnapshot = { id: "pic", name: "screen.png", mime: "image/png", kind: "image", bytes: 2048, blobPath: "pic", width: 1200, height: 800 };
const notes: AttachmentSnapshot = { id: "doc", name: "notes.md", mime: "text/markdown", kind: "document", bytes: 12, blobPath: "doc", document: { text: "# notes", warnings: [] } };
const handle = { id: "s", attachmentGeneration: "1" };

beforeEach(() => {
  for (const key of Object.keys(mocks.api)) delete mocks.api[key];
  useStore.setState({ ...initial, sessions: {}, attachments: {}, mentions: {}, drafts: {}, starting: null, settings: null, error: null });
  vi.mocked(api.attachmentPreview).mockResolvedValue({ id: "pic", mime: "image/png", dataBase64: "iVBORw0KGgo=" });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("shows a picture as a square tile that opens whole, and a document as a chip", async () => {
  const onRemove = vi.fn();
  render(<AttachmentChips files={[picture, notes]} onRemove={onRemove} />);

  const open = await screen.findByRole("button", { name: "Preview screen.png" });
  expect(open.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo=");
  expect(open.closest(".attachment-tile")?.getAttribute("title")).toBe("screen.png · 2 KiB · 1200×800");
  // The picture's name is not written out beside it; the document's is.
  expect(screen.queryByText("screen.png")).toBeNull();
  expect(screen.getByText("notes.md")).toBeTruthy();

  fireEvent.click(open);
  const dialog = screen.getByRole("dialog", { name: "screen.png" });
  expect(dialog.textContent).toContain("2 KiB · 1200×800");
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("dialog")).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "remove attachment screen.png" }));
  expect(onRemove).toHaveBeenCalledWith("pic");
});

it("shows the file's name in the tile when the picture cannot be read", async () => {
  vi.mocked(api.attachmentPreview).mockRejectedValue(new Error("attachment is too large to preview"));
  render(<AttachmentChips files={[picture]} onRemove={() => undefined} />);
  await waitFor(() => expect(api.attachmentPreview).toHaveBeenCalled());
  expect(screen.getByText("screen.png")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Preview screen.png" })).toBeNull();
  expect(screen.getByRole("button", { name: "remove attachment screen.png" })).toBeTruthy();
});

it("uses tiles in a session's composer and marks a picture the agent may not see", async () => {
  const projection = emptyProjection();
  projection.process = "ready";
  projection.attachment = "attached";
  const live: LiveSession = { handle, workspaceId: "w", snapshot: { handle, provider: "codex" } as Snapshot, projection, inFlightRequestId: null, steerInFlight: false, attention: "none", openedAt: 0, turnStartedAt: null, lastEventAt: null, usage: EMPTY_SESSION_USAGE };
  useStore.setState({ sessions: { s: live }, attachments: { s: [picture] }, view: { kind: "session", sessionId: "s" }, sessionTab: "transcript" });
  render(<SessionPanel sessionId="s" />);

  expect(await screen.findByRole("button", { name: "Preview screen.png" })).toBeTruthy();
  expect(screen.getByRole("img", { name: "runtime did not advertise image prompts" })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "remove attachment screen.png" }));
  await waitFor(() => expect(useStore.getState().attachments.s ?? []).toHaveLength(0));
});
