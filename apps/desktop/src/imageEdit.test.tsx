/**
 * In an image session, a reply's picture has a pencil: it attaches the
 * picture to the next message, which the model then edits. A model that can
 * only make new pictures shows the pencil disabled, with why.
 */
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

vi.mock("./ipc", () => ({ api: { workspaceImage: vi.fn(), attachmentAddPaths: vi.fn(), attachmentAddBytes: vi.fn(), providerModels: vi.fn(async () => []) } }));
import { api } from "./ipc";
import { useStore } from "./store";
import { InlineImage } from "./components/InlineImage";

const flux = { id: "@image/flux2-klein-4b", name: "FLUX.2 [klein] 4B", description: "Image", needsCredits: false, efforts: [], inputImage: true, isDefault: false };
const zimage = { id: "@image/z-image-turbo", name: "Z-Image Turbo", description: "Image", needsCredits: false, efforts: [], inputImage: false, isDefault: false };
const picture = { relative: "output/imagegen/fox.png", absolutePath: "/w/output/imagegen/fox.png", mime: "image/png", width: 1024, height: 1024, bytes: 900_000, dataBase64: "iVBORw0KGgo=" };
const addAttachments = vi.fn();
const focusComposer = vi.fn();

function session(model: string, current?: string) {
  const configOptions = current ? [{ id: "model", name: "Model", category: "model", type: "select", currentValue: current, options: [] }] : [];
  useStore.setState({
    sessions: { s1: { localSetup: { model }, projection: { configOptions }, snapshot: { provider: "local", configOptions } } },
    providerModels: { local: [flux, zimage] },
    addAttachments,
    focusComposer,
  } as never);
}

beforeEach(() => {
  vi.mocked(api.workspaceImage).mockResolvedValue(picture as never);
  vi.mocked(api.attachmentAddPaths).mockResolvedValue([{ id: "a1", name: "fox.png" }] as never);
  addAttachments.mockReset();
  focusComposer.mockReset();
});
afterEach(cleanup);

it("attaches the picture to the next message on a model that edits", async () => {
  session("@image/flux2-klein-4b");
  render(<InlineImage editIn="s1" relative="output/imagegen/fox.png" workspaceId="w-edit-1" />);
  const pencil = await screen.findByRole("button", { name: "Edit output/imagegen/fox.png" });
  expect((pencil as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(pencil);
  await waitFor(() => expect(addAttachments).toHaveBeenCalledWith("s1", [{ id: "a1", name: "fox.png" }]));
  expect(api.attachmentAddPaths).toHaveBeenCalledWith(["/w/output/imagegen/fox.png"]);
  expect(focusComposer).toHaveBeenCalled();
});

it("is disabled, saying why, on a model that only makes new pictures — the session's current one counts", async () => {
  session("@image/flux2-klein-4b", "z-image-turbo");
  render(<InlineImage editIn="s1" relative="output/imagegen/fox.png" workspaceId="w-edit-2" />);
  const pencil = (await screen.findByRole("button", { name: "Edit output/imagegen/fox.png" })) as HTMLButtonElement;
  expect(pencil.disabled).toBe(true);
  expect(pencil.title).toBe("Z-Image Turbo can only make new pictures. To edit this one, switch the session to FLUX.2 [klein].");
});

it("has no pencil outside an image session", async () => {
  session("@agent/qwen3:8b");
  render(<InlineImage editIn="s1" relative="output/imagegen/fox.png" workspaceId="w-edit-3" />);
  await screen.findByRole("img");
  expect(screen.queryByRole("button", { name: /^Edit / })).toBeNull();
});

it("keeps a picture's details behind its (?) button", async () => {
  session("@agent/qwen3:8b");
  render(<InlineImage relative="output/imagegen/fox.png" workspaceId="w-edit-4" />);
  const about = await screen.findByRole("button", { name: "About output/imagegen/fox.png" });
  expect(screen.queryByText(/1024×1024 · 879 KiB/)).toBeNull();
  fireEvent.click(about);
  expect(screen.getByText(/1024×1024 · 879 KiB/)).toBeTruthy();
  expect(about.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(about);
  expect(screen.queryByText(/1024×1024 · 879 KiB/)).toBeNull();
});

it("paints the part to change and attaches the original, then the painted copy", async () => {
  session("@image/flux2-klein-4b");
  // jsdom draws nothing: a canvas that records nothing and exports a fixed picture.
  const context = { clearRect: vi.fn(), drawImage: vi.fn(), beginPath: vi.fn(), moveTo: vi.fn(), lineTo: vi.fn(), stroke: vi.fn(), arc: vi.fn(), fill: vi.fn() };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(context as never);
  vi.spyOn(HTMLCanvasElement.prototype, "toDataURL").mockReturnValue("data:image/png;base64,UEFJTlRFRA==");
  vi.mocked(api.attachmentAddBytes).mockResolvedValue({ id: "a2", name: "fox-painted.png" } as never);
  render(<InlineImage editIn="s1" relative="output/imagegen/fox.png" workspaceId="w-edit-5" />);
  fireEvent.click(await screen.findByRole("button", { name: "Paint on output/imagegen/fox.png" }));
  const use = screen.getByRole("button", { name: "Use the painted area" }) as HTMLButtonElement;
  expect(use.disabled, "nothing painted yet").toBe(true);
  const canvas = screen.getByLabelText("Picture to paint on");
  fireEvent.pointerDown(canvas, { clientX: 10, clientY: 10, pointerId: 1 });
  fireEvent.pointerMove(canvas, { clientX: 20, clientY: 20, pointerId: 1 });
  fireEvent.pointerUp(canvas, { pointerId: 1 });
  // A second stroke used to read a cleared event and break the view.
  fireEvent.pointerDown(canvas, { clientX: 40, clientY: 40, pointerId: 1 });
  fireEvent.pointerMove(canvas, { clientX: 50, clientY: 45, pointerId: 1 });
  fireEvent.pointerUp(canvas, { pointerId: 1 });
  expect(document.querySelector(".paint-cursor"), "the brush circle follows the pointer").not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(use.disabled, "one stroke left after undoing the second").toBe(false);
  fireEvent.pointerLeave(canvas);
  expect(document.querySelector(".paint-cursor")).toBeNull();
  fireEvent.click(use);
  await waitFor(() => expect(addAttachments).toHaveBeenCalledWith("s1", [{ id: "a1", name: "fox.png" }, { id: "a2", name: "fox-painted.png" }]));
  expect(api.attachmentAddBytes).toHaveBeenCalledWith("fox-painted.png", "UEFJTlRFRA==");
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("has the brush off where the model only makes new pictures", async () => {
  session("@image/z-image-turbo");
  render(<InlineImage editIn="s1" relative="output/imagegen/fox.png" workspaceId="w-edit-6" />);
  expect(((await screen.findByRole("button", { name: "Paint on output/imagegen/fox.png" })) as HTMLButtonElement).disabled).toBe(true);
});

