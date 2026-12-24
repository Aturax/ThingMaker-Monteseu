import { useState } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { LOCAL_IMAGES_CONNECTION, type MemberResourceCatalog, type MemberResourceEntry, type WorkerSlot } from "@thingmaker/contracts";

vi.mock("./ipc", () => ({ api: { memberResources: vi.fn(), importedSkillsSetup: vi.fn() } }));
import { api } from "./ipc";
import { MemberResources } from "./components/MemberResources";
import { useStore } from "./store";

const catalog: MemberResourceCatalog = { problem: null, notes: [], entries: [
  { id: "skill:user:art", name: "art", kind: "skill", description: "Draw", group: "user", available: true, problem: null },
  { id: "skill:qa@market:check", name: "qa:check", kind: "skill", description: "Check", group: "plugin:qa@market", available: true, problem: null },
  { id: "mcp:user:paint", name: "paint", kind: "mcp", description: "MCP server", group: "user", available: true, problem: null },
] };
const initial: WorkerSlot = { name: "Artist", provider: "claude", capabilities: ["image"] };
let latest: WorkerSlot;
function Editor({ worker = initial }: { worker?: WorkerSlot }) {
  const [value, setValue] = useState(worker);
  latest = value;
  return <MemberResources worker={value} onChange={setValue} />;
}
beforeEach(() => {
  vi.mocked(api.memberResources).mockReset().mockResolvedValue(catalog);
  useStore.setState({ workspaces: [{ id: "project", displayPath: "My project", canonicalRoot: "/project" }], providerModels: {} } as never);
});

it("keeps Local images on when an agent's selection becomes custom, once pictures can be made here", async () => {
  const flux = { id: "@image/flux2-klein-4b", name: "FLUX.2 [klein] 4B", description: "Image · 4.6 GB · Apache 2.0", needsCredits: false, efforts: [], inputImage: true, isDefault: false };
  useStore.setState({ providerModels: { local: [flux] } } as never);
  render(<Editor />);
  expect(screen.getByText(/Includes Local images/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
  expect(latest.resources).toEqual({ skills: [], mcps: [LOCAL_IMAGES_CONNECTION] });
  cleanup();
  // A local agent's own model fills the memory: it is ticked only by hand.
  render(<Editor worker={{ ...initial, provider: "local", model: "@agent/gemma" }} />);
  expect(screen.queryByText(/Includes Local images/)).toBeNull();
  fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
  expect(latest.resources).toEqual({ skills: [], mcps: [] });
});
afterEach(cleanup);

it("starts custom mode empty and keeps skill and MCP selections independent", async () => {
  render(<Editor />);
  expect(api.memberResources).not.toHaveBeenCalled();
  fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
  await screen.findByRole("checkbox", { name: "art" });
  expect(latest.resources).toEqual({ skills: [], mcps: [] });
  fireEvent.click(screen.getByRole("checkbox", { name: "art" }));
  fireEvent.click(screen.getByRole("button", { name: /MCPs/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: "paint" }));
  expect(latest.resources).toEqual({ skills: ["skill:user:art"], mcps: ["mcp:user:paint"] });
  fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "inherit" } });
  expect(latest.resources).toBeUndefined();
});

it("selects a snapshot of a group and reports missing imported references", async () => {
  render(<Editor worker={{ ...initial, resources: { skills: ["skill:project:missing"], mcps: [] } }} />);
  await screen.findByText(/Some selected resources are missing/);
  fireEvent.change(screen.getByRole("textbox", { name: "Search resources" }), { target: { value: "qa:" } });
  fireEvent.click(screen.getByRole("button", { name: "Select group" }));
  expect(latest.resources?.skills).toEqual(["skill:project:missing", "skill:qa@market:check"]);
  expect(latest.resources?.skills).not.toContain("skill:user:art");
  fireEvent.change(screen.getByLabelText("Preview project"), { target: { value: "project" } });
  await waitFor(() => expect(api.memberResources).toHaveBeenLastCalledWith("project", "claude"));
});

it.each([["@agent/gemma", "claude"], ["@agent/@codex/gemma", "codex"]])("loads the selected local harness catalog for %s", async (model, harness) => {
  render(<Editor worker={{ ...initial, provider: "local", model, resources: { skills: [], mcps: [] } }} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "art" }));
  expect(api.memberResources).toHaveBeenCalledWith(null, harness, true);
  expect(latest.resources?.skills).toEqual(["skill:user:art"]);
});

it("changes a local agent's harness without losing its model or selected resources", async () => {
  useStore.setState({ providerModels: { local: [{ id: "@agent/library/gemma:12b" }, { id: "@agent/@codex/library/gemma:12b" }] } } as never);
  render(<Editor worker={{ ...initial, provider: "local", model: "@agent/library/gemma:12b", resources: { skills: ["skill:user:art"], mcps: [] } }} />);
  await screen.findByRole("checkbox", { name: "art" });
  fireEvent.change(screen.getByLabelText("Harness"), { target: { value: "codex" } });
  await waitFor(() => expect(api.memberResources).toHaveBeenLastCalledWith(null, "codex", true));
  expect(latest.model).toBe("@agent/@codex/library/gemma:12b");
  expect(latest.resources?.skills).toEqual(["skill:user:art"]);
  fireEvent.change(screen.getByLabelText("Harness"), { target: { value: "claude" } });
  expect(latest.model).toBe("@agent/library/gemma:12b");
});

it("offers Gemini the same selector and says why it cannot start, without touching the selection", async () => {
  const resources = { skills: ["skill:user:art"], mcps: [] };
  const system = { ...catalog.entries[0]!, id: "skill:codex-system:imagegen", name: "imagegen", available: false, problem: "Works only in Codex" };
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [...catalog.entries, system] });
  render(<Editor worker={{ ...initial, provider: "gemini", resources }} />);
  expect(((await screen.findByRole("checkbox", { name: "art" })) as HTMLInputElement).checked).toBe(true);
  expect(api.memberResources).toHaveBeenCalledWith(null, "gemini");
  expect(screen.queryByRole("alert")).toBeNull();
  expect((screen.getByRole("checkbox", { name: "imagegen" }) as HTMLInputElement).disabled).toBe(true);
  expect(screen.getByText("Works only in Codex")).toBeTruthy();
  cleanup();
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, problem: "Gemini can use custom member resources only on Windows for now." });
  render(<Editor worker={{ ...initial, provider: "gemini", resources }} />);
  expect((await screen.findByRole("alert")).textContent).toContain("only on Windows for now. Your selection is kept");
  cleanup();
  render(<Editor worker={{ ...initial, provider: "gemini", accountId: "work", resources }} />);
  expect((await screen.findByRole("alert")).textContent).toContain("only on the default Antigravity account");
  expect(latest.resources).toEqual(resources);
});

it("does not tick Local images for a Gemini member, which has none when it inherits", async () => {
  useStore.setState({ providerModels: { local: [{ id: "@image/flux2-klein-4b" }] } } as never);
  render(<Editor worker={{ ...initial, provider: "gemini" }} />);
  expect(screen.queryByText(/Includes Local images/)).toBeNull();
  fireEvent.change(screen.getByLabelText("Resource mode"), { target: { value: "custom" } });
  await waitFor(() => expect(latest.resources).toEqual({ skills: [], mcps: [] }));
});

it("preserves a policy when switching to another provider until explicitly restored", () => {
  render(<Editor worker={{ ...initial, provider: "local", model: "gemma", resources: { skills: [], mcps: [] } }} />);
  expect(screen.getByRole("alert").textContent).toContain("requires Claude Code, Codex or Gemini");
  expect(api.memberResources).not.toHaveBeenCalled();
  expect(latest.resources).toEqual({ skills: [], mcps: [] });
});

it("uses the same selector for Codex and lets the person search by skill source", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [{ ...catalog.entries[0]!, id: "skill:agents-user:art", source: ".agents/skills" }] });
  render(<Editor worker={{ ...initial, provider: "codex", resources: { skills: [], mcps: [] } }} />);
  await screen.findByRole("checkbox", { name: "art" });
  expect(api.memberResources).toHaveBeenCalledWith(null, "codex");
  fireEvent.change(screen.getByRole("textbox", { name: "Search resources" }), { target: { value: ".agents" } });
  fireEvent.click(screen.getByRole("checkbox", { name: "art" }));
  expect(latest.resources?.skills).toEqual(["skill:agents-user:art"]);
});

it.each(["claude", "codex"] as const)("detects selected-skill connections and explicitly activates them for %s", async (provider) => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    { ...catalog.entries[0]!, mcpDependencies: [{ name: "paint", evidence: "declared", required: true, mcpIds: ["mcp:user:paint"] }] },
    catalog.entries[2]!,
  ] });
  render(<Editor worker={{ ...initial, provider, resources: { skills: [], mcps: [] } }} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "art" }));
  const dependencies = screen.getByRole("region", { name: "Connections for selected skills" });
  expect(within(dependencies).getByText("Required connection not selected")).toBeTruthy();
  expect(latest.resources?.mcps, "selecting a skill does not activate any server").toEqual([]);
  fireEvent.click(within(dependencies).getByRole("button", { name: "Activate unambiguous connections" }));
  expect(latest.resources).toEqual({ skills: ["skill:user:art"], mcps: ["mcp:user:paint"] });
  expect(within(dependencies).getByText("Connection active")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: /MCPs/ }));
  fireEvent.click(screen.getByRole("checkbox", { name: "paint" }));
  expect(within(dependencies).getByText("Required connection not selected")).toBeTruthy();
  expect(latest.resources?.skills).toEqual(["skill:user:art"]);
});

it("requires a choice between origins, reports missing connections and preserves MCPs when a skill is removed", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    { ...catalog.entries[0]!, mcpDependencies: [
      { name: "paint", evidence: "reference", required: false, mcpIds: ["mcp:user:paint", "mcp:project:paint"] },
      { name: "missing", evidence: "declared", required: true, mcpIds: [] },
    ] },
    catalog.entries[2]!, { ...catalog.entries[2]!, id: "mcp:project:paint", group: "project" },
  ] });
  render(<Editor worker={{ ...initial, resources: { skills: [], mcps: [] } }} />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "art" }));
  const dependencies = screen.getByRole("region", { name: "Connections for selected skills" });
  expect(within(dependencies).getByText(/No configured MCP matches/)).toBeTruthy();
  expect(within(dependencies).getByText(/Several connections match/)).toBeTruthy();
  expect(within(dependencies).queryByRole("button", { name: "Activate unambiguous connections" })).toBeNull();
  fireEvent.click(within(dependencies).getByRole("checkbox", { name: /Activate paint · project/ }));
  expect(latest.resources?.mcps).toEqual(["mcp:project:paint"]);
  fireEvent.click(within(dependencies).getByRole("checkbox", { name: /Activate paint · user/ }));
  expect(latest.resources?.mcps, "explicit origin choice replaces the conflicting runtime name").toEqual(["mcp:user:paint"]);
  fireEvent.click(screen.getByRole("checkbox", { name: "art" }));
  expect(latest.resources?.mcps).toEqual(["mcp:user:paint"]);
  expect(screen.queryByRole("region", { name: "Connections for selected skills" })).toBeNull();
});

it("shows disabled dependencies without offering to enable them", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    { ...catalog.entries[0]!, mcpDependencies: [{ name: "paint", evidence: "declared", required: true, mcpIds: ["mcp:user:paint"] }] },
    { ...catalog.entries[2]!, available: false, problem: "Unsupported transport" },
  ] });
  render(<Editor worker={{ ...initial, resources: { skills: ["skill:user:art"], mcps: [] } }} />);
  const dependencies = await screen.findByRole("region", { name: "Connections for selected skills" });
  expect((within(dependencies).getByRole("checkbox") as HTMLInputElement).disabled).toBe(true);
  expect(within(dependencies).getByText("Unsupported transport")).toBeTruthy();
  expect(latest.resources?.mcps).toEqual([]);
});

it("never switches on an unapproved project server and shows what each server runs", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    { ...catalog.entries[0]!, mcpDependencies: [{ name: "paint", evidence: "declared", required: true, mcpIds: ["mcp:project:paint", "mcp:user:paint"] }] },
    { ...catalog.entries[2]!, target: "paint.example.test" },
    { ...catalog.entries[2]!, id: "mcp:project:paint", group: "project", target: "paint-cli", available: false, problem: "Project server not approved in Claude Code. Approve it there, then refresh." },
  ] });
  render(<Editor worker={{ ...initial, resources: { skills: ["skill:user:art"], mcps: [] } }} />);
  const dependencies = await screen.findByRole("region", { name: "Connections for selected skills" });
  expect(within(dependencies).getByText(/paint-cli/)).toBeTruthy();
  fireEvent.click(within(dependencies).getByRole("button", { name: "Activate unambiguous connections" }));
  expect(latest.resources?.mcps, "only the approved definition is a candidate").toEqual(["mcp:user:paint"]);
  fireEvent.click(screen.getByRole("button", { name: /MCPs/ }));
  expect(screen.getByText("paint.example.test")).toBeTruthy();
  expect((screen.getAllByRole("checkbox", { name: "paint" }).find((box) => !(box as HTMLInputElement).checked) as HTMLInputElement).disabled).toBe(true);
});

it("points a missing connection to Settings › Integrations", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    { ...catalog.entries[0]!, mcpDependencies: [{ name: "missing", evidence: "declared", required: true, mcpIds: [] }] },
  ] });
  render(<Editor worker={{ ...initial, resources: { skills: ["skill:user:art"], mcps: [] } }} />);
  const dependencies = await screen.findByRole("region", { name: "Connections for selected skills" });
  fireEvent.click(within(dependencies).getByRole("button", { name: "Open integration configuration" }));
  expect(useStore.getState().view).toEqual({ kind: "settings", tab: "integrations" });
});

const skill = (name: string, skillDependencies: string[] = [], available = true): MemberResourceEntry =>
  ({ id: `skill:user:${name}`, name, kind: "skill", description: name, group: "user", available, problem: null, skillDependencies });
const box = (name: string) => screen.getByRole("checkbox", { name }) as HTMLInputElement;

it("loads what the ticked skills refer to only when asked, says why, and lets each one be left out", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    skill("plan", ["skill:user:write", "skill:user:off"]), skill("write", ["skill:user:spell"]), skill("spell"), skill("off", [], false),
  ] });
  const saved = { skills: ["skill:user:plan"], mcps: [] };
  render(<Editor worker={{ ...initial, resources: saved }} />);
  await screen.findByRole("checkbox", { name: "plan" });
  // A team saved before references existed: they are shown, and nothing is added.
  expect(screen.getByText("Uses write, off")).toBeTruthy();
  expect(box("write").checked || box("spell").checked).toBe(false);
  expect(screen.getByRole("button", { name: /Skills · 1/ })).toBeTruthy();
  const ask = screen.getByRole("checkbox", { name: /Also load the skills that the selected ones refer to/ }) as HTMLInputElement;
  expect(ask.checked).toBe(false);
  expect(latest.resources).toEqual(saved);

  fireEvent.click(ask);
  expect(latest.resources).toEqual({ ...saved, referencedSkills: true });
  expect(box("write").checked && !box("write").disabled).toBe(true);
  expect(box("spell").checked, "followed through").toBe(true);
  expect(screen.getAllByText(/^Included by plan/)).toHaveLength(2);
  expect(box("off").checked, "an unavailable skill is not included").toBe(false);
  expect(screen.getByRole("button", { name: /Skills · 3/ })).toBeTruthy();

  // Left out: neither it nor what only it led to, and the list still says who refers to it.
  fireEvent.click(box("write"));
  expect(latest.resources).toEqual({ ...saved, referencedSkills: true, excludedSkills: ["skill:user:write"] });
  expect(box("write").checked || box("spell").checked).toBe(false);
  expect(screen.getByText(/^Left out\. plan refers to it\./)).toBeTruthy();
  expect(screen.getByRole("button", { name: /Skills · 1/ })).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Include again" }));
  expect(latest.resources).toEqual({ ...saved, referencedSkills: true });
  fireEvent.click(screen.getAllByRole("button", { name: "Leave out" })[0]!);
  expect(latest.resources?.excludedSkills).toHaveLength(1);
  // Ticking a left-out skill makes it the person's own pick.
  fireEvent.click(screen.getByRole("button", { name: "Include again" }));
  fireEvent.click(box("spell"));
  expect(latest.resources).toEqual({ ...saved, referencedSkills: true, excludedSkills: ["skill:user:spell"] });
  fireEvent.click(box("spell"));
  expect(latest.resources).toEqual({ skills: ["skill:user:plan", "skill:user:spell"], mcps: [], referencedSkills: true });

  // Turned off again, the selection is stored without a trace of it.
  fireEvent.click(box("spell"));
  fireEvent.click(ask);
  expect(latest.resources).toEqual(saved);
});

it("drops dependencies with their explicit skill unless another pick still needs them", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, entries: [
    skill("plan", ["skill:user:write", "skill:user:spell"]), skill("review", ["skill:user:spell"]), skill("write"), skill("spell"),
  ] });
  render(<Editor worker={{ ...initial, resources: { skills: ["skill:user:plan", "skill:user:review"], mcps: [], referencedSkills: true } }} />);
  await screen.findByRole("checkbox", { name: "plan" });
  expect(screen.getByText(/^Included by plan, review/)).toBeTruthy();
  fireEvent.click(box("plan"));
  expect(latest.resources?.skills).toEqual(["skill:user:review"]);
  expect(box("write").checked || box("write").disabled).toBe(false);
  expect(box("spell").checked, "still needed by review").toBe(true);
  expect(screen.getByText(/^Included by review/)).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Keep selected" }));
  expect(latest.resources?.skills).toEqual(["skill:user:review", "skill:user:spell"]);
  fireEvent.click(box("review"));
  expect(box("spell").checked && !box("spell").disabled, "a skill the person ticked survives").toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Select group" }));
  expect(latest.resources?.skills).toEqual(["skill:user:spell", "skill:user:plan", "skill:user:review", "skill:user:write"]);
  fireEvent.click(screen.getByRole("button", { name: "Deselect group" }));
  expect(latest.resources?.skills).toEqual([]);
});

it("sets up a provider's imported skills and reloads the catalog", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, imports: [
    { provider: "claude", imported: false, skills: 0, outdated: 0, syncedAt: null, problem: null },
    { provider: "codex", imported: true, skills: 4, outdated: 2, syncedAt: 1_700_000_000_000, problem: "2 skills could not be copied" },
  ] });
  vi.mocked(api.importedSkillsSetup).mockReset().mockResolvedValue({ provider: "claude", imported: true, skills: 3, outdated: 0, syncedAt: 1_700_000_000_000, problem: null });
  render(<Editor worker={{ ...initial, resources: { skills: [], mcps: [] } }} />);
  const claude = await screen.findByRole("group", { name: "Claude Code" });
  const codex = screen.getByRole("group", { name: "Codex" });
  expect(within(claude).getByText("Not set up")).toBeTruthy();
  expect(within(codex).getByText(/4 skills imported/)).toBeTruthy();
  expect(within(codex).getByText("2 changed since then"), "listing never copies: it says what an import would bring").toBeTruthy();
  expect(within(codex).getByRole("alert").textContent).toBe("2 skills could not be copied");
  expect(within(screen.getByRole("group", { name: "Gemini" })).getByRole("button", { name: "Set up" })).toBeTruthy();
  expect(api.memberResources).toHaveBeenCalledTimes(1);
  fireEvent.click(within(claude).getByRole("button", { name: "Set up" }));
  expect(api.importedSkillsSetup).toHaveBeenCalledWith("claude", null);
  await waitFor(() => expect(api.memberResources).toHaveBeenCalledTimes(2));
  expect(within(await screen.findByRole("group", { name: "Codex" })).getByRole("button", { name: "Import again" })).toBeTruthy();
});

it("reports a failed import on its provider", async () => {
  vi.mocked(api.memberResources).mockResolvedValue({ ...catalog, imports: [] });
  vi.mocked(api.importedSkillsSetup).mockReset().mockRejectedValue({ message: "Gemini is not installed" });
  render(<Editor worker={{ ...initial, resources: { skills: [], mcps: [] } }} />);
  const gemini = await screen.findByRole("group", { name: "Gemini" });
  fireEvent.click(within(gemini).getByRole("button", { name: "Set up" }));
  expect((await within(gemini).findByRole("alert")).textContent).toBe("Gemini is not installed");
  expect(api.memberResources).toHaveBeenCalledTimes(1);
});
