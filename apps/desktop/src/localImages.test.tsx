/**
 * Local Image Generation on screen: the Providers card installs the image
 * engine, downloads models and makes a test picture; an image model is its
 * own kind among Local Models; and a team gets a Local Artist helper, never
 * an image model as its lead.
 */
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { parseLocalModel, type Combo, type LocalImageModel, type LocalImagesStatus, type OrchestratorChoice, type ProviderModel } from "@thingmaker/contracts";

const calls = vi.hoisted(() => ({ api: {} as Record<string, ReturnType<typeof vi.fn>> }));
vi.mock("./ipc", () => ({
  api: new Proxy(calls.api, { get: (target, key: string) => (target[key] ??= vi.fn(async () => undefined)) }),
}));
import { api } from "./ipc";
import { switchesSession, useStore } from "./store";
import { emptyProjection } from "./projection";
import { LOCAL_ARTIST_NOTE, isLocalModelId, localFacts, localKindLabel, localKindNote } from "./localModels";
import { localArtistWorker, onModel } from "./teamRoles";
import { LocalImagesCard } from "./components/LocalImagesCard";
import { ConfigPickers } from "./components/ConfigPickers";
import { TeamChart } from "./components/TeamChart";

const klein: LocalImageModel = { id: "flux2-klein-4b", name: "FLUX.2 [klein] 4B", purpose: "Fast, good all round", sizeBytes: 4_600_000_000, license: "Apache 2.0", commercial: true, references: true, fit: "fits", installed: false, partialBytes: 0, downloading: false };
const zimage: LocalImageModel = { id: "z-image-turbo", name: "Z-Image Turbo", purpose: "Photos and text in pictures", sizeBytes: 6_200_000_000, license: "FLUX Non-Commercial", commercial: false, references: false, fit: "tight", installed: false, partialBytes: 0, downloading: false };

const status = (extra: Partial<LocalImagesStatus> = {}, models: LocalImageModel[] = [klein, zimage]): LocalImagesStatus => ({
  supported: true,
  engine: { installed: true, version: "0.11.1", installing: false },
  models,
  memoryBytes: 17_179_869_184,
  freeBytes: 120_000_000_000,
  outputDir: "output/imagegen",
  ...extra,
});

const model = (id: string, name: string, description: string, efforts: string[] = []): ProviderModel => ({ id, name, description, needsCredits: false, efforts, inputImage: false, isDefault: false });
const imageModel = model("@image/flux2-klein-4b", "FLUX.2 [klein] 4B", "Image · 4.6 GB · Apache 2.0");
const localCatalog = [model("@chat/qwen3:8b", "qwen3:8b", "Chat · 8B"), model("@agent/qwen3:8b", "qwen3:8b", "Agent · 8B"), imageModel];

let loadProviderModels: ReturnType<typeof vi.fn>;
let setView: ReturnType<typeof vi.fn>;

beforeEach(() => {
  for (const key of Object.keys(calls.api)) delete calls.api[key];
  loadProviderModels = vi.fn(async () => []);
  setView = vi.fn();
  useStore.setState({
    providerModels: { local: localCatalog },
    providers: [{ provider: "local", label: "Local Models", resolved: { program: "ollama" }, auth: { loggedIn: true } }],
    quotas: {},
    helperPresets: [],
    loadHelperPresets: vi.fn(async () => undefined),
    loadProviderModels,
    loadProviders: vi.fn(async () => undefined),
    setView,
  } as never);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/** Renders the card and opens it once its status is in. */
async function openCard() {
  const view = render(<LocalImagesCard />);
  await waitFor(() => expect(api.localImagesStatus).toHaveBeenCalled());
  fireEvent.click(view.container.querySelector("summary")!);
  return view;
}
const row = (name: string) => screen.getByText(name, { selector: "strong" }).closest(".local-get") as HTMLElement;

describe("local image model ids and words", () => {
  it("are a third kind of local model, with its own words", () => {
    expect(parseLocalModel("@image/flux2-klein-4b")).toEqual({ kind: "image", name: "flux2-klein-4b" });
    expect(isLocalModelId("@image/flux2-klein-4b")).toBe(true);
    expect(isLocalModelId("flux2-klein-4b")).toBe(false);
    expect(localKindLabel("image")).toBe("Image");
    expect(localKindNote("image")).toBe("Makes pictures on this computer from a description. Free and private.");
    expect(localFacts("Image · 4.6 GB · Apache 2.0")).toBe("4.6 GB · Apache 2.0");
    expect(localFacts("Agent · 8B")).toBe("8B");
  });

  it("make a helper a Local Artist on an image model, and an Artist again off it", () => {
    expect(localArtistWorker("@image/flux2-klein-4b", ["Local Artist"], "Local Artist")).toEqual({ name: "Local Artist-2", provider: "local", model: "@image/flux2-klein-4b", capabilities: ["image"], note: LOCAL_ARTIST_NOTE });
    const coder = { name: "Coder", provider: "claude" as const, model: "sonnet", effort: "high", capabilities: ["code"], note: "Implementation tasks" };
    const artist = onModel(coder, "local", imageModel);
    expect(artist).toEqual({ name: "Coder", provider: "local", model: "@image/flux2-klein-4b", capabilities: ["image"], note: LOCAL_ARTIST_NOTE });
    expect(onModel({ ...coder, note: "Every icon" }, "local", imageModel).note).toBe("Every icon");
    expect(onModel(artist, "codex", model("gpt-6-astra", "GPT-6 Astra", "", ["low", "high"]))).toMatchObject({ provider: "codex", model: "gpt-6-astra", capabilities: ["image", "ui"], note: "Images, icons and UI art" });
  });
});

describe("the Local Image Generation card", () => {
  it("says why when this computer cannot run image models, and offers nothing else", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValue(status({ supported: false, problem: "Image models need a Mac with Apple silicon.", engine: { installed: false, installing: false } }));
    await openCard();
    expect(await screen.findByText("Image models need a Mac with Apple silicon.")).toBeTruthy();
    expect(screen.getByText("Not available here")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Install" })).toBeNull();
    expect(screen.queryByText("FLUX.2 [klein] 4B")).toBeNull();
  });

  it("installs the image engine step by step, and lists the models once it is in", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValueOnce(status({ engine: { installed: false, installing: false } })).mockResolvedValue(status());
    let send: ((event: unknown) => void) | undefined;
    vi.mocked(api.localImagesInstall).mockImplementation(async (onEvent: (event: never) => void) => {
      send = onEvent as never;
    });
    await openCard();
    expect(await screen.findByText("Install the image engine")).toBeTruthy();
    expect(screen.getByText(/MFLUX, in its own Python environment/)).toBeTruthy();
    expect((within(row("FLUX.2 [klein] 4B")).getByRole("button", { name: "Download" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Install" }));
    await waitFor(() => expect(api.localImagesInstall).toHaveBeenCalled());
    act(() => send?.({ kind: "step", step: "engine", message: "Installing MFLUX…" }));
    act(() => send?.({ kind: "log", line: "Resolved 64 packages in 1.2s" }));
    expect(screen.getByText("Installing MFLUX…")).toBeTruthy();
    expect(screen.getByText("Resolved 64 packages in 1.2s")).toBeTruthy();
    expect(screen.getByText("Installing…")).toBeTruthy();
    fireEvent.click(within(row("Install the image engine")).getByRole("button", { name: "Cancel" }));
    expect(api.localImagesInstallCancel).toHaveBeenCalled();
    act(() => send?.({ kind: "done", version: "0.11.1" }));
    expect(await screen.findByText("The image engine is ready · MFLUX 0.11.1")).toBeTruthy();
    expect(loadProviderModels).toHaveBeenCalledWith("local", true);
    expect((within(row("FLUX.2 [klein] 4B")).getByRole("button", { name: "Download" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("offers to try again when the install fails, and starts no second install while one runs", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValueOnce(status({ engine: { installed: false, installing: true } })).mockResolvedValue(status({ engine: { installed: false, installing: false } }));
    vi.mocked(api.localImagesInstall).mockImplementation(async (onEvent: (event: never) => void) => {
      (onEvent as (event: unknown) => void)({ kind: "failed", message: "Python could not be downloaded." });
    });
    await openCard();
    expect(await screen.findByText("Installing…", { selector: ".provider-status" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Install" })).toBeNull();
    cleanup();
    await openCard();
    fireEvent.click(await screen.findByRole("button", { name: "Install" }));
    expect(await screen.findByText("Python could not be downloaded.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("downloads a model with progress, says what each one is, and reloads the pickers when it is done", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValueOnce(status({}, [klein, { ...zimage, partialBytes: 1_000_000_000 }])).mockResolvedValue(status({}, [{ ...klein, installed: true }, zimage]));
    let send: ((event: unknown) => void) | undefined;
    vi.mocked(api.localImagesPull).mockImplementation(async (_id: string, onEvent: (event: never) => void) => {
      send = onEvent as never;
    });
    await openCard();
    expect(await screen.findByText("Image models · 120.0 GB free here")).toBeTruthy();
    const z = row("Z-Image Turbo");
    expect(within(z).getByText("Non-commercial")).toBeTruthy();
    expect(within(z).getByRole("button", { name: "Resume" })).toBeTruthy();
    expect(within(z).getByText("Tight")).toBeTruthy();
    const flux = row("FLUX.2 [klein] 4B");
    expect(within(flux).getByText("Takes reference images")).toBeTruthy();
    expect(within(flux).queryByText("Non-commercial")).toBeNull();
    expect(within(flux).getByText(/about 4\.6 GB · Apache 2\.0/)).toBeTruthy();
    fireEvent.click(within(flux).getByRole("button", { name: "Download" }));
    await waitFor(() => expect(api.localImagesPull).toHaveBeenCalledWith("flux2-klein-4b", expect.any(Function)));
    act(() => send?.({ kind: "progress", completed: 2_300_000_000, total: 4_600_000_000 }));
    fireEvent.click(await within(flux).findByRole("button", { name: "50% · Cancel" }));
    expect(api.localImagesPullCancel).toHaveBeenCalledWith("flux2-klein-4b");
    act(() => send?.({ kind: "done" }));
    expect(await within(row("FLUX.2 [klein] 4B")).findByRole("button", { name: "Try it" })).toBeTruthy();
    expect(loadProviderModels).toHaveBeenCalledWith("local", true);
  });

  it("follows a download an earlier view started until it ends", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    vi.mocked(api.localImagesStatus)
      .mockResolvedValueOnce(status({}, [{ ...klein, downloading: true, partialBytes: 1_150_000_000 }]))
      .mockResolvedValueOnce(status({}, [{ ...klein, downloading: true, partialBytes: 3_450_000_000 }]))
      .mockResolvedValue(status({}, [{ ...klein, installed: true }]));
    await openCard();
    expect(await screen.findByRole("button", { name: "25% · Cancel" })).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(await screen.findByRole("button", { name: "75% · Cancel" })).toBeTruthy();
    await act(() => vi.advanceTimersByTimeAsync(2000));
    expect(await screen.findByRole("button", { name: "Try it" })).toBeTruthy();
    await waitFor(() => expect(loadProviderModels).toHaveBeenCalledWith("local", true));
    const asked = vi.mocked(api.localImagesStatus).mock.calls.length;
    await act(() => vi.advanceTimersByTimeAsync(4000));
    expect(vi.mocked(api.localImagesStatus).mock.calls.length).toBe(asked);
  });

  it("makes a test picture with an installed model and shows it", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValue(status({}, [{ ...klein, installed: true }]));
    let finish: ((value: unknown) => void) | undefined;
    let progress: ((value: unknown) => void) | undefined;
    vi.mocked(api.localImagesTry).mockImplementation(((_id: string, _prompt: string, onProgress: (value: unknown) => void) => {
      progress = onProgress;
      return new Promise((resolve) => (finish = resolve));
    }) as never);
    vi.mocked(api.localImage).mockResolvedValue({ relative: "", absolutePath: "/data/imagegen/try-1.png", mime: "image/png", width: 1024, height: 768, bytes: 900_000, dataBase64: "iVBORw0KGgo=" });
    await openCard();
    fireEvent.click(await screen.findByRole("button", { name: "Try it" }));
    const prompt = screen.getByRole("textbox", { name: "What to draw with FLUX.2 [klein] 4B" }) as HTMLInputElement;
    expect(prompt.value).toBe("A lighthouse on a cliff at sunset, watercolor");
    fireEvent.change(prompt, { target: { value: "A red fox in the snow" } });
    fireEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(api.localImagesTry).toHaveBeenCalledWith("flux2-klein-4b", "A red fox in the snow", expect.any(Function));
    expect(await screen.findByText("Making the picture… (this takes about a minute)")).toBeTruthy();
    // The model's steps fill the bar as they come.
    await act(async () => progress?.({ stage: "drawing", picture: 1, pictures: 1, step: 2, steps: 4, secondsLeft: 6, seconds: 14 }));
    expect(screen.getByRole("progressbar", { name: "Step 3 of 4 · about 6 s left" }).getAttribute("aria-valuenow")).toBe("50");
    await act(async () => finish?.({ path: "/data/imagegen/try-1.png", seconds: 41.6, width: 1024, height: 768, seed: 7 }));
    expect(await screen.findByText("42 s · 1024×768")).toBeTruthy();
    expect(((await screen.findByRole("img", { name: "A red fox in the snow" })) as HTMLImageElement).src).toContain("data:image/png;base64,");
    expect(api.localImage).toHaveBeenCalledWith("/data/imagegen/try-1.png");
    expect(screen.queryByText("Making the picture… (this takes about a minute)")).toBeNull();
  });

  it("deletes an installed model after asking, and points to the Local Artist in Teams", async () => {
    vi.mocked(api.localImagesStatus).mockResolvedValueOnce(status({}, [{ ...klein, installed: true }])).mockResolvedValue(status({}, [klein]));
    vi.mocked(api.confirmDialog).mockResolvedValue(true);
    await openCard();
    expect(await screen.findByText("Add a Local Artist to a team: Teams → Add a helper → Local Artist.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open Teams" }));
    expect(setView).toHaveBeenCalledWith({ kind: "teams" });
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(api.localImagesDelete).toHaveBeenCalledWith("flux2-klein-4b"));
    expect(vi.mocked(api.confirmDialog).mock.calls[0]?.[0]).toMatchObject({ title: "Delete FLUX.2 [klein] 4B?" });
    expect(await within(row("FLUX.2 [klein] 4B")).findByRole("button", { name: "Download" })).toBeTruthy();
    expect(screen.queryByText(/Add a Local Artist/)).toBeNull();
    expect(loadProviderModels).toHaveBeenCalledWith("local", true);
  });
});

describe("the model menu", () => {
  it("offers local image models as their own kind", () => {
    const options = [{ id: "model", name: "Model", category: "model", type: "select", currentValue: "@chat/qwen3:8b", options: localCatalog.map((entry) => ({ value: entry.id, name: entry.name, description: entry.description })) }];
    render(<ConfigPickers configOptions={options} disabled={false} sessionId="s1" />);
    fireEvent.click(screen.getByRole("button", { name: /qwen3:8b/ }));
    const list = screen.getByRole("listbox", { name: "Model" });
    expect(within(list).getAllByRole("option").map((option) => option.textContent)).toEqual(["qwen3:8b8B"]);
    fireEvent.click(screen.getByRole("button", { name: "Image" }));
    expect(within(list).getAllByRole("option").map((option) => option.textContent)).toEqual(["FLUX.2 [klein] 4B4.6 GB · Apache 2.0"]);
    expect(screen.getByText("Makes pictures on this computer from a description. Free and private.")).toBeTruthy();
  });

  it("names an image session's model as an image", () => {
    const options = [{ id: "model", name: "Model", category: "model", type: "select", currentValue: "@image/flux2-klein-4b", options: [{ value: "@image/flux2-klein-4b", name: "FLUX.2 [klein] 4B" }] }];
    render(<ConfigPickers configOptions={options} disabled={false} sessionId="s1" />);
    const chip = screen.getByRole("button", { name: /FLUX/ });
    expect(chip.textContent).toContain("Image");
    expect(chip.textContent).not.toContain("Chat");
  });

  it("names a running image session's model as an image, as its own agent lists it", () => {
    useStore.setState({ sessions: { s1: { snapshot: { provider: "local", capabilities: { agentName: "thingmaker-local-chat" } }, localSetup: { model: "@image/flux2-klein-4b" }, projection: emptyProjection() } }, pendingProvider: {} } as never);
    const options = [{ id: "model", name: "Model", category: "model", type: "select", currentValue: "flux2-klein-4b", options: [{ value: "flux2-klein-4b", name: "flux2-klein-4b" }] }];
    render(<ConfigPickers configOptions={options} disabled={false} sessionId="s1" />);
    expect(screen.getByRole("button", { name: /flux2-klein-4b/ }).textContent).toContain("Image");
  });

  it("moves an image session to a new session for any other model", () => {
    const session = { snapshot: { provider: "local" as const, capabilities: { agentName: "thingmaker-local-chat" } }, localSetup: { model: "@image/flux2-klein-4b" } };
    expect(switchesSession(session, { provider: "local", model: "@image/flux2-klein-4b" })).toBe(false);
    expect(switchesSession(session, { provider: "local", model: "@image/z-image-turbo" })).toBe(true);
    expect(switchesSession(session, { provider: "local", model: "@chat/qwen3:8b" })).toBe(true);
    const chat = { snapshot: session.snapshot, localSetup: { model: "@chat/qwen3:8b" } };
    expect(switchesSession(chat, { provider: "local", model: "@image/flux2-klein-4b" })).toBe(true);
    expect(switchesSession(chat, { provider: "local", model: "@chat/llama3.1:8b" })).toBe(false);
  });
});

describe("a team with a Local Artist", () => {
  let orchestrator: OrchestratorChoice;
  let combo: Combo;
  const onChange = vi.fn((next: OrchestratorChoice, nextCombo: Combo) => {
    orchestrator = next;
    combo = nextCombo;
  });
  const draw = () => render(<TeamChart combo={combo} onChange={onChange} orchestrator={orchestrator} />);

  beforeEach(() => {
    orchestrator = { provider: "claude", model: "opus" };
    combo = { workers: [], nativeSubagents: false };
    useStore.setState({
      providerModels: { claude: [model("opus", "Opus 5.5", "", ["low", "high"])], local: localCatalog },
      providers: [
        { provider: "claude", resolved: {}, auth: { loggedIn: true } },
        // Ollama is stopped: local agents are off, image models are not.
        { provider: "local", resolved: {}, auth: { loggedIn: false } },
      ],
    } as never);
  });

  it("adds a Local Artist in one click, under a unique name", () => {
    combo = { workers: [{ name: "Local Artist", provider: "codex", capabilities: ["image", "ui"] }], nativeSubagents: false };
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
    const presets = within(screen.getByRole("region", { name: "Add a helper" })).getByRole("group", { name: "Helper presets" });
    fireEvent.click(within(presets).getByRole("button", { name: /^Local Artist · FLUX.2 \[klein\] 4B/ }));
    expect(combo.workers[1]).toEqual({ name: "Local Artist-2", provider: "local", model: "@image/flux2-klein-4b", capabilities: ["image"], note: LOCAL_ARTIST_NOTE });
  });

  it("offers no Local Artist without an image model", () => {
    useStore.setState({ providerModels: { claude: [model("opus", "Opus 5.5", "", ["low", "high"])], local: localCatalog.filter((entry) => !entry.id.startsWith("@image/")) } } as never);
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
    expect(screen.queryByRole("button", { name: /Local Artist/ })).toBeNull();
  });

  it("lists image models for helpers, ready without Ollama, but never for the lead", () => {
    draw();
    fireEvent.click(screen.getByRole("button", { name: /Add a helper/ }));
    const picker = screen.getByRole("region", { name: "Add a helper" });
    const column = within(picker).getByText("Local Models").closest(".chart-picker-col") as HTMLElement;
    expect(within(column).getByRole("button", { name: /qwen3:8b/ }).getAttribute("aria-disabled")).toBe("true");
    const flux = within(column).getByRole("button", { name: /FLUX.2 \[klein\] 4B/ });
    expect(flux.getAttribute("aria-disabled")).toBe("false");
    expect(flux.textContent).toContain("Image · 4.6 GB · Apache 2.0");
    fireEvent.click(flux);
    expect(combo.workers[0]).toMatchObject({ name: "Local Artist", provider: "local", model: "@image/flux2-klein-4b", capabilities: ["image"], note: LOCAL_ARTIST_NOTE });
    cleanup();

    draw();
    fireEvent.click(screen.getByRole("button", { name: /Leads/ }));
    fireEvent.click(screen.getByRole("button", { name: /Opus 5.5 · Claude Code/ }));
    const lead = screen.getByRole("region", { name: "Who leads this team" });
    expect(within(lead).queryByRole("button", { name: /FLUX/ })).toBeNull();
  });

  it("shows a Local Artist as an image helper, with no effort and no other role", () => {
    combo = { workers: [localArtistWorker("@image/flux2-klein-4b", [], "Local Artist")], nativeSubagents: false };
    draw();
    const node = screen.getByRole("button", { name: /Local Artist/ });
    expect(within(node).getByText("Image")).toBeTruthy();
    expect(node.querySelector(".chart-effort")).toBeNull();
    expect(node.querySelector(".chart-hint")).toBeNull();
    expect(screen.getByText(/makes pictures/)).toBeTruthy();
    fireEvent.click(node);
    const editor = screen.getByRole("region", { name: "Local Artist" });
    expect(within(editor).getByText("Makes pictures on this computer from a description. Free and private.")).toBeTruthy();
    expect(within(editor).queryByRole("button", { name: /Coder/ })).toBeNull();
    expect(within(editor).queryByText("Effort")).toBeNull();
  });

  it("says when a Local Artist's image model is not downloaded here", () => {
    combo = { workers: [localArtistWorker("@image/qwen-image", [], "Local Artist")], nativeSubagents: false };
    draw();
    expect(screen.getByText("This image model is not downloaded. Get it in Providers.")).toBeTruthy();
  });
});
