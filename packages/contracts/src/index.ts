/**
 * ThingMaker desktop API contracts (spec section 20.1).
 *
 * These types mirror the serde output of `crates/thingmaker-supervisor` and the
 * Tauri command layer. They describe OUR desktop API, not the ACP wire: the
 * native side decodes ACP and every provider's own protocol into these.
 *
 * 64-bit counters are decimal strings so they survive JavaScript's safe
 * integer range.
 */

export const DESKTOP_API_VERSION = 1 as const;

/** Decimal string of a u64 (attachment generations, event sequences). */
export type DecimalId = string;

export type SessionHandle = {
  id: string;
  attachmentGeneration: DecimalId;
};

export type ErrorCode =
  | "NOT_READY"
  | "LOCKED"
  | "UNSUPPORTED"
  | "CONFLICT"
  | "UNTRUSTED"
  | "IO"
  | "AUTH_REQUIRED"
  | "OUTCOME_UNKNOWN"
  | "RATE_LIMIT"
  | "PROTOCOL"
  | "LIMIT_EXCEEDED"
  | "CANCELLED";

export type RetryPolicy = "never" | "read_only" | "after_reconcile" | "user_action";

export type RateLimit = { resetAtUnixMs?: number };

export type DesktopError = {
  code: ErrorCode;
  /** Safe for user display; never a raw secret-bearing payload. */
  message: string;
  retry: RetryPolicy;
  diagnosticId?: string;
  rateLimit?: RateLimit;
};

export function isDesktopError(value: unknown): value is DesktopError {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return typeof candidate.code === "string" && typeof candidate.message === "string" && typeof candidate.retry === "string";
}

// ---------------------------------------------------------------------------
// State machines (spec section 8.4)
// ---------------------------------------------------------------------------

export type ProcessState = "stopped" | "starting" | "negotiating" | "ready" | "degraded" | "closing" | "exited";
export type AttachmentState = "new" | "replaying" | "attached" | "locked" | "recovering" | "detached";
export type SubmissionState = "draft" | "validated" | "queued" | "writing" | "accepted" | "outcome_unknown" | "rejected";
export type TurnPhase = "idle" | "running" | "awaiting_user" | "cancelling" | "succeeded" | "failed" | "cancelled" | "unknown";
export type DetachedCallState = "active" | "cancellation_requested" | "completed" | "failed" | "unknown";
export type TurnKind = "foreground" | "autonomous";
export type SteerState = "pending" | "delivered" | "rejected" | "outcome_unknown";

export type TurnEffect =
  | { effect: "started"; kind: TurnKind; turnId?: number }
  | { effect: "cancelling"; kind: TurnKind }
  | { effect: "settled"; kind: TurnKind; turnId?: number; phase: TurnPhase; stopReason?: string; error?: string; rateLimit?: RateLimit }
  | { effect: "ignored"; reason: string };

// ---------------------------------------------------------------------------
// Decoded ACP content (the native ACP client's output)
// ---------------------------------------------------------------------------

export type ContentBlock =
  | { type: "text"; text: string }
  | { type: "image"; data?: string; mimeType?: string; uri?: string }
  | { type: "audio"; data?: string; mimeType?: string }
  | { type: "resource_link"; uri: string; name?: string; mimeType?: string }
  | { type: "resource"; uri?: string; mimeType?: string; text?: string; blob?: string }
  | { type: "unknown"; originalType: string; raw: unknown };

export type MessageUpdate = {
  messageId: string;
  content: ContentBlock[];
  /** True for full messages, false for chunks. */
  replace: boolean;
  /** False only when a full message omitted `content` entirely. */
  hasContent: boolean;
};

export type ToolPatch = {
  toolCallId: string | null;
  title: string | null;
  status: string | null;
  /** The wire `kind` field, renamed so it cannot collide with the update discriminator. */
  toolKind: string | null;
  content: unknown;
  rawInput: unknown;
  rawOutput: unknown;
  name: string | null;
  locations: unknown;
  meta: unknown;
  present: string[];
  cleared: string[];
};

export type PlanEntry = { content: string; status?: string; priority?: string };

export type PlanContent =
  | { planType: "items"; id: string; entries: PlanEntry[] }
  | { planType: "file"; id: string; uri: string }
  | { planType: "markdown"; id: string; content: string }
  | { planType: "unknown"; id: string; originalType: string; raw: unknown };

export type TokenUsage = {
  totalTokens: number | null;
  inputTokens: number | null;
  outputTokens: number | null;
  thoughtTokens: number | null;
  cachedReadTokens: number | null;
  cachedWriteTokens: number | null;
};

export type SessionUpdate =
  | ({ kind: "user_message" } & MessageUpdate)
  | ({ kind: "agent_message" } & MessageUpdate)
  | ({ kind: "agent_thought" } & MessageUpdate)
  | ({ kind: "tool_call" } & ToolPatch)
  | ({ kind: "tool_call_update" } & ToolPatch)
  | { kind: "tool_call_content"; toolCallId: string; content: unknown }
  | ({ kind: "plan" } & PlanContent)
  | { kind: "plan_removed"; id: string }
  | { kind: "usage"; used: number | null; size: number | null; meta?: unknown }
  | { kind: "config_options"; configOptions: unknown }
  | { kind: "session_info"; title: string | null; updatedAt: string | null; titlePresent: boolean; updatedAtPresent: boolean }
  | { kind: "available_commands"; commands: { name: string; description?: string }[] }
  | { kind: "current_mode"; raw: unknown }
  | { kind: "notice"; severity: string | null; title: string; description?: string }
  | { kind: "compaction"; compactionId: string; status: string; summary?: ContentBlock[]; error?: string }
  | { kind: "compaction_chunk"; compactionId: string; content: ContentBlock }
  | { kind: "state"; state: string; stopReason?: string; usage?: TokenUsage }
  | { kind: "unknown"; raw: unknown; truncated: boolean; [key: string]: unknown };

export type RuntimeEvent =
  | {
      event: "subagent_state_changed";
      id: string;
      name: string;
      status: "starting" | "working" | "idle" | "removed";
      outcome: "success" | "failed" | null;
      generation: number;
      task: string;
      parent_id: string | null;
      parent_name: string | null;
      harness: string;
      model: string | null;
      created_at_unix_ms: number;
      generation_started_at_unix_ms: number;
      generation_finished_at_unix_ms: number | null;
    }
  | { event: "subagent_descendants_removed"; ancestor_id: string };

export type ExitInfo = { status: number | null; signal: number | null; forced: boolean };

/** The subscriptions the desktop drives. Each runs its own official program:
 *  `claude` is Claude Code (through claude-agent-acp), `codex` is Codex
 *  (through its app-server). */
export type Provider = "claude" | "codex" | "gemini" | "local";
export const PROVIDERS: readonly Provider[] = ["claude", "codex", "gemini", "local"] as const;
export const PROVIDER_LABELS: Record<Provider, string> = { claude: "Claude Code", codex: "Codex", gemini: "Gemini", local: "Local Models" };
/** Two letters for a tag, so the provider is visible without a second line. */
export const PROVIDER_SHORT: Record<Provider, string> = { claude: "CC", codex: "CX", gemini: "GM", local: "LM" };
/**
 * Providers that can lead a team. An orchestrator has to take the session's
 * own `team` MCP server. Gemini team sessions use native `agy acp` to receive
 * session-local servers without changing the user's shared configuration.
 */
export const ORCHESTRATOR_PROVIDERS: readonly Provider[] = ["claude", "codex", "gemini", "local"] as const;

/**
 * Local Models: models in Ollama on this computer, free and private. A model
 * id carries how it runs: `@chat/<name>` talks and has no tools; `@agent/<name>`
 * is Claude Code's agent with the local model as its brain, sandboxed so it
 * reaches only this computer. A bare name is a chat.
 */
/**
 * One of a provider's accounts (Claude Code, Codex, Gemini). The default is the
 * person's own folder; an added one has a folder of its own that shares
 * everything but the sign-in. The active one is used by new sessions.
 */
export type AccountView = { id: string; provider: Provider; label: string; isDefault: boolean; active: boolean; conflicts?: string[]; auth?: ProviderAuthStatus };
export const ACCOUNT_PROVIDERS: readonly Provider[] = ["claude", "codex", "gemini"] as const;

/** `image` is a local image model (`@image/<id>`): it makes pictures, it does not talk or use tools. */
export type LocalKind = "chat" | "agent" | "image";

/**
 * Older generations kept out of the pickers: Anthropic's 4.x models (from
 * Claude Code, or as Antigravity lists them) and OpenAI's 5.x. A session or
 * seat already on one still shows it.
 */
export function isRetiredModel(provider: Provider, model: { id: string; name: string }): boolean {
  const id = model.id.toLowerCase();
  const name = model.name.toLowerCase();
  const claude4 = /^claude-(opus|sonnet|haiku|fable)-4(?:[-.@[]|$)/.test(id) || /(?:^|claude\s+)(opus|sonnet|haiku|fable)\s+4(?:\.\d+)?\b/.test(name);
  if (provider === "claude" || provider === "gemini") return claude4;
  if (provider === "codex") return /^gpt-5(?:[.-]|$)/.test(id) || /^gpt-5(?:[.\s-]|$)/.test(name);
  return false;
}
export function parseLocalModel(id: string | undefined): { kind: LocalKind; name: string } {
  if (!id) return { kind: "chat", name: "" };
  if (id.startsWith("@image/")) return { kind: "image", name: id.slice("@image/".length) };
  if (id.startsWith("@agent/@codex/")) return { kind: "agent", name: id.slice("@agent/@codex/".length) };
  if (id.startsWith("@agent/")) return { kind: "agent", name: id.slice("@agent/".length) };
  return { kind: "chat", name: id.startsWith("@chat/") ? id.slice("@chat/".length) : id };
}
export function localAgentHarness(id?: string): "claude" | "codex" | undefined {
  if (id?.startsWith("@agent/")) return id.startsWith("@agent/@codex/") ? "codex" : "claude";
  return undefined;
}

export function localModelId(kind: LocalKind, name: string, harness: "claude" | "codex" = "claude"): string {
  if (kind === "agent" && harness === "codex") return `@agent/@codex/${name}`;
  return `@${kind}/${name}`;
}
export type LocalFit = "fits" | "tight" | "too_big";
export type LocalWindowOption = { tokens: number; max: boolean; fit?: LocalFit | null };
export type LocalModelInfo = {
  name: string;
  family: string;
  parameterSize: string;
  quantization: string;
  sizeBytes: number;
  contextLength?: number | null;
  capabilities: string[];
  /** Whether it fits this computer with its window. */
  fit?: LocalFit | null;
  /** The context window it runs with: chosen, else the largest that fits. */
  window: number;
  /** 16k, 32k and 64k below the model's maximum, then the maximum, even when it cannot run here. */
  windowOptions: LocalWindowOption[];
};
export type LocalLoadedModel = { name: string; sizeBytes: number; contextLength?: number | null };
export type LocalRecommended = { name: string; purpose: string; sizeBytes: number; agent: boolean; installed: boolean; fit?: LocalFit | null };
export type LocalStatus = {
  installed: boolean;
  running: boolean;
  version?: string;
  problem?: string;
  models: LocalModelInfo[];
  loaded: LocalLoadedModel[];
  recommended: LocalRecommended[];
  memoryBytes?: number;
  /** How a local agent is kept to this computer: macOS's sandbox, Windows' AppContainer, or not at all (agents then do not start). */
  privateMode: "sandbox" | "app_container" | "unavailable";
  /** Windows: whether the AppContainer may reach Ollama yet (a one-time administrator approval). */
  loopbackAllowed?: boolean;
  /** Whether Claude Code's adapter is installed, which local agents run on. */
  agentsAvailable: boolean;
};
export type LocalPullEvent =
  | { kind: "progress"; status: string; completed?: number | null; total?: number | null }
  | { kind: "done" }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };

/**
 * Local Image Generation: image models that run on this computer through
 * MFLUX (Macs with Apple silicon). Apart from Ollama: neither needs the
 * other. A session or helper on one has the model id `@image/<id>`; each
 * prompt is one picture to make, saved in the workspace.
 */
export const LOCAL_IMAGE_PREFIX = "@image/";
/**
 * The built-in Local images connection in Skills and connections: a
 * `generate_image` tool on the local image models. Every Claude Code and
 * Codex session that inherits its setup has it once image generation is set
 * up; a custom selection has it when ticked.
 */
export const LOCAL_IMAGES_CONNECTION = "mcp:builtin:local-images";
export function isLocalImageModel(id: string | undefined | null): boolean {
  return !!id && id.startsWith(LOCAL_IMAGE_PREFIX);
}
/** One model of the built-in list (never fetched), with its state on this computer. */
export type LocalImageModel = {
  /** `flux2-klein-4b`; the model id is `@image/flux2-klein-4b`. */
  id: string;
  /** "FLUX.2 [klein] 4B". */
  name: string;
  /** What it is good at, one line. */
  purpose: string;
  /** Download size. */
  sizeBytes: number;
  /** "Apache 2.0", "FLUX Non-Commercial". */
  license: string;
  /** Whether its license allows commercial use of the pictures. */
  commercial: boolean;
  /** Whether it can start from reference images (edits). */
  references: boolean;
  /** Whether it fits this computer's memory; absent when memory is unknown. */
  fit?: LocalFit | null;
  installed: boolean;
  /** Bytes already on disk from an unfinished download. */
  partialBytes: number;
  /** Whether a download of it is running now. */
  downloading: boolean;
};
export type LocalImagesStatus = {
  /** Whether this computer can run image models at all (macOS on Apple silicon). */
  supported: boolean;
  /** Why not, when unsupported. */
  problem?: string;
  /** The image engine (MFLUX in its own Python environment, kept in ThingMaker's data folder). */
  engine: {
    installed: boolean;
    /** MFLUX's version, when installed. */
    version?: string;
    /** Whether an engine install is running now. */
    installing: boolean;
  };
  models: LocalImageModel[];
  memoryBytes?: number;
  /** Free space where the models are kept. */
  freeBytes?: number;
  /** Where pictures are saved, relative to the session's workspace. */
  outputDir: string;
};
export type LocalImagesInstallEvent =
  | { kind: "step"; step: "uv" | "python" | "engine" | "check"; message: string }
  | { kind: "log"; line: string }
  | { kind: "done"; version: string }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };
export type LocalImagesPullEvent =
  | { kind: "progress"; completed: number; total: number }
  | { kind: "done" }
  | { kind: "cancelled" }
  | { kind: "failed"; message: string };
/**
 * How far a picture has come: waiting for the computer, loading the model,
 * drawing (the model's steps, with its estimate of the time left), saving,
 * then done or failed. An image session's tool call carries it in `_meta`
 * under {@link LOCAL_IMAGE_PROGRESS_META}, with the model and size; the
 * Providers card's test picture streams it.
 */
export type LocalImageStage = "waiting" | "loading" | "drawing" | "saving" | "done" | "failed";
export type LocalImageProgress = {
  stage: LocalImageStage;
  /** From 1. */
  picture: number;
  pictures: number;
  step: number;
  /** 0 until the model says how many steps it takes. */
  steps: number;
  secondsLeft?: number | null;
  /** Since the request started. */
  seconds: number;
  model?: string;
  width?: number;
  height?: number;
  /** Once done: each picture's seed, to make it again. */
  seeds?: number[];
};
export const LOCAL_IMAGE_PROGRESS_META = "thingmaker/imageProgress";
/** The share done, 0 to 1, across the pictures; null while it cannot be measured (waiting, loading the first model). Mirrors the supervisor's `Progress::fraction`. */
export function imageProgressFraction(progress: LocalImageProgress): number | null {
  const before = Math.max(0, progress.picture - 1);
  const pictures = Math.max(1, progress.pictures);
  switch (progress.stage) {
    case "waiting":
    case "failed":
      return null;
    case "loading":
      return progress.picture <= 1 ? null : before / pictures;
    case "drawing":
      return progress.steps > 0 ? (before + progress.step / progress.steps) / pictures : before / pictures;
    case "saving":
      return (before + 1) / pictures;
    case "done":
      return 1;
  }
}
/** A test picture made from the Providers card, kept in ThingMaker's data folder (absolute path). */
export type LocalImagesTry = { path: string; seconds: number; width: number; height: number; seed: number };

export type QuotaStatus = "allowed" | "warning" | "rejected";
/** One usage window, as the provider names it (`five_hour`, `seven_day_opus`, `primary`, …). */
export type QuotaWindow = { kind: string; usedPercent?: number; windowMinutes?: number; resetsAt?: number };
/** An account's quota as its provider last reported it. */
export type QuotaSnapshot = { provider: Provider; status: QuotaStatus; windows: QuotaWindow[]; plan?: string; observedAtUnixMs: number };

export type AuthMethodSummary = { kind: string; methodId?: string; name?: string; description?: string };

export type CapabilitySnapshot = {
  protocolVersion: number;
  agentName: string;
  agentVersion: string;
  agentTitle?: string;
  promptImage: boolean;
  promptAudio: boolean;
  promptEmbeddedContext: boolean;
  supportsSteering: boolean;
  supportsLoad: boolean;
  supportsFork: boolean;
  supportsAdditionalDirectories: boolean;
  supportsMcp: boolean;
  authMethods: AuthMethodSummary[];
  raw: unknown;
};

export type QuotaHop = {
  requestId: string;
  fromProvider: Provider;
  fromAccount: string;
  fromAgentSessionId: string;
  toProvider: Provider;
  toAccount: string;
  toAgentSessionId: string;
  reason: string;
  degraded: boolean;
  archive?: ContinuityArchive;
};

export type SessionEvent =
  | { type: "process"; state: ProcessState; pid?: number }
  | { type: "attachment"; state: AttachmentState; agentSessionId?: string }
  | ({ type: "capabilities" } & CapabilitySnapshot)
  | ({ type: "update" } & SessionUpdate)
  | ({ type: "runtime_event" } & RuntimeEvent)
  | ({ type: "quota" } & QuotaSnapshot)
  | ({ type: "quota_hop" } & QuotaHop)
  | { type: "quota_handoff"; provider: Provider; accountId: string }
  | { type: "quota_retry_safe"; requestId: string }
  | { type: "diagnostic"; text: string }
  /** The agent program's own log output; not shown in the transcript. */
  | { type: "agent_output"; text: string }
  | ({ type: "turn" } & TurnEffect)
  | { type: "submission"; requestId: string; state: SubmissionState; message?: string; rateLimit?: RateLimit }
  | { type: "steer"; messageId: string; state: SteerState }
  /** The prompts waiting for the running turn, whole, after any change. */
  | ({ type: "queue" } & QueueView)
  | { type: "detached_call"; callId: string; state: DetachedCallState }
  /** A command the agent left running in the background, whole, when it
   *  starts and when it ends. */
  | ({ type: "background_task" } & BackgroundTask)
  /** What the workspace's trust state answered
   *  (docs/plans/odyssey-second-orchestrator.md §2.2). */
  | { type: "permission_request"; requestId: string; title: string | null; decision: "cancelled" | "allowed" }
  | ({ type: "exited" } & ExitInfo)
  | { type: "overflow"; stream: "stdout" | "stderr"; bytes: number; limit: number; fatal: boolean }
  | { type: "snapshot_needed"; reason: string; skipped?: number };

export type BackgroundTaskState = "running" | "completed" | "failed" | "stopped";

/** A command the agent left running in the background (Claude Code's Bash
 *  with `run_in_background`), followed through its output file. */
export type BackgroundTask = {
  taskId: string;
  /** The tool call that started it. */
  toolCallId: string;
  command?: string;
  description?: string;
  outputPath?: string;
  canStop?: boolean;
  state: BackgroundTaskState;
  exitCode?: number;
  /** How it ended, in the words of its output's last line. */
  ending?: string;
  startedAtUnixMs: number;
  endedAtUnixMs?: number;
};

/** The end of a background command's output, and the whole file's length. */
export type BackgroundOutput = { text: string; bytes: number };

export type EventEnvelope = {
  apiVersion: typeof DESKTOP_API_VERSION;
  session: SessionHandle;
  /** App-local stream cursor, never an ACP replay cursor. */
  sequence: DecimalId;
  payload: SessionEvent;
};

export type Snapshot = {
  webAvailable?: boolean;
  handle: SessionHandle;
  /** The provider this attachment runs on, and so which account it spends. */
  quotaContinuation?: { fromAgentSessionId: string; fromProvider: Provider; archive?: ContinuityArchive };
  provider: Provider;
  /** Account fixed when this attachment opened; independent of the global picker. */
  accountId?: string | null;
  /**
   * Whether this attachment has the tools to lead a team. One without them
   * (a Gemini session opened without a team, a local chat) cannot be given a
   * team while it runs, and cannot read a continuity archive. Absent on an
   * older host: assume it has.
   */
  leadsTeam?: boolean;
  historyStart: DecimalId;
  historyDropped: number;
  /** The agent's own id for the session, once `session/new` has answered. */
  agentSessionId: string | null;
  process: ProcessState;
  attachment: AttachmentState;
  capabilities: CapabilitySnapshot | null;
  foreground: TurnPhase;
  autonomousTurns: number[];
  detachedCalls: Record<string, DetachedCallState>;
  toolCalls: Record<string, ToolPatch>;
  /** Commands the agent left running in the background, oldest first. */
  backgroundTasks?: BackgroundTask[];
  configOptions: unknown;
  availableCommands: { name: string; description?: string }[];
  pendingSteers: string[];
  queue: QueueView;
  lastSequence: DecimalId;
  exit: ExitInfo | null;
};

/** An agent's session config option (ACP `SessionConfigOption`, select type). Options may be flat or grouped. */
export type ConfigOptionChoice = { value: string; name: string; description?: string };
export type ConfigOptionGroup = { groupId: string; name: string; options: ConfigOptionChoice[] };
export type SessionConfigOption = {
  configId: string;
  name: string;
  description?: string;
  category?: string;
  type?: string;
  currentValue?: unknown;
  options?: (ConfigOptionChoice | ConfigOptionGroup)[];
};

export function isConfigOptionGroup(entry: ConfigOptionChoice | ConfigOptionGroup): entry is ConfigOptionGroup {
  return typeof (entry as ConfigOptionGroup).groupId === "string" && Array.isArray((entry as ConfigOptionGroup).options);
}

/**
 * An agent's config options, normalised. ACP v1 names an option `id` and a
 * group `group`; Kit's v2 dialect said `configId` and `groupId`. Both are read,
 * and everything downstream sees the `configId`/`groupId` shape.
 */
export function asConfigOptions(value: unknown): SessionConfigOption[] {
  if (!Array.isArray(value)) return [];
  const out: SessionConfigOption[] = [];
  for (const raw of value) {
    if (typeof raw !== "object" || raw === null) continue;
    const entry = raw as Record<string, unknown>;
    const configId = typeof entry.configId === "string" ? entry.configId : typeof entry.id === "string" ? entry.id : null;
    if (!configId) continue;
    const options = Array.isArray(entry.options)
      ? entry.options.flatMap((choice): (ConfigOptionChoice | ConfigOptionGroup)[] => {
          if (typeof choice !== "object" || choice === null) return [];
          const item = choice as Record<string, unknown>;
          const groupId = typeof item.groupId === "string" ? item.groupId : typeof item.group === "string" ? item.group : null;
          if (groupId && Array.isArray(item.options)) {
            return [{ groupId, name: typeof item.name === "string" ? item.name : groupId, options: item.options as ConfigOptionChoice[] }];
          }
          return typeof item.value === "string" ? [item as unknown as ConfigOptionChoice] : [];
        })
      : undefined;
    out.push({ ...(entry as unknown as SessionConfigOption), configId, ...(options ? { options } : {}) });
  }
  return out;
}

/** Whether a config option is the reasoning effort, by the provider's advertised id. */
export function isEffortOption(configId: string): boolean {
  return configId === "effort" || configId === "reasoning_effort" || configId === "thought_level";
}

export type SubmissionOutcome =
  | { outcome: "accepted" }
  | { outcome: "rejected"; error: DesktopError }
  | { outcome: "outcome_unknown"; error: DesktopError };

export type SteerOutcome =
  | { outcome: "accepted"; messageId: string }
  | { outcome: "rejected"; error: DesktopError }
  | { outcome: "outcome_unknown"; error: DesktopError };

/** A prompt waiting for the running turn. `restore` is the composer state
 *  the client queued it with, handed back when it is taken out to edit. */
export type QueuedPromptView = { id: string; text: string; extras: number; restore?: QueueRestore };
export type QueueRestore = { attachments?: AttachmentSnapshot[]; mentions?: Mention[] };
export type QueueView = {
  items: QueuedPromptView[];
  /** Why the queue stopped sending by itself; null while it flows. */
  paused: string | null;
  /** The queued prompt on its way to the agent now. */
  sending: string | null;
};
export type QueueOp =
  | { op: "remove"; id: string }
  | { op: "move"; id: string; index: number }
  | { op: "send_now"; id: string }
  | { op: "resume" }
  | { op: "clear" };
export type QueueReply = { removed?: QueuedPromptView; queue: QueueView };
export type EnqueueOutcome = { outcome: "queued"; position: number } | { outcome: "sent" };

// ---------------------------------------------------------------------------
// Workspace, trust and runtime
// ---------------------------------------------------------------------------

export type TrustState = "untrusted" | "inspect_only" | "trusted_local";

/** A conversation that belongs to no project: a workspace in an empty
 *  folder ThingMaker made for it. A temporary one is deleted when ThingMaker
 *  quits; `deleting` marks one left by the last run, waiting to go. */
export type QuickChat = { workspaceId: string; temporary: boolean; createdAt: number; temporarySince?: number; deleting?: boolean };

export type WorkspaceRecord = {
  id: string;
  environmentId: string;
  canonicalRoot: string;
  displayPath: string;
  workspaceHash: string;
  trustState: TrustState;
  trustDigest?: string;
  trustedAt?: number;
  createdAt: number;
};

export type WorkspaceIdentity = { canonicalRoot: string; displayPath: string; workspaceHash: string };

export type ConfigSource = {
  path: string;
  kind: "mcp" | "instructions" | "claude-settings" | "codex-config";
  present: boolean;
  bytes: number;
  summary: string[];
  executable: boolean;
};

export type WorkspaceInspection = {
  identity: WorkspaceIdentity;
  record: WorkspaceRecord;
  sources: ConfigSource[];
  trustDigest: string;
  trustStale: boolean;
  isGitRepository: boolean;
  isUnityProject: boolean;
};

export type ExecutionProfile = "inspect_only" | "trusted_local" | "restricted_environment" | "remote_managed";

export type ProfileInfo = { profile: ExecutionProfile; label: string; explanation: string; available: boolean };

export type SessionRecord = {
  id: string;
  workspaceId: string;
  /** The agent's own id for the session. */
  agentSessionId: string;
  titleOverlay?: string;
  /** The title the session had, kept after it closes: the provider's own
   *  (Claude Code's ai-title, Codex's thread name) or its first prompt. ""
   *  means it was looked for and there is none. A rename wins over it. */
  autoTitle?: string;
  origin: "desktop" | "cli" | "unknown" | "side" | "fork";
  archiveState: "active" | "archived" | "unavailable";
  pinned: boolean;
  lastSeen?: number;
  /** The provider this session runs on. */
  provider: Provider;
  /** The row it is listed under: the orchestrator, for a worker session a
   *  `delegate` opened; the session it was copied from, for a fork. */
  parentSessionId?: string;
  createdAt: number;
};

// ---------------------------------------------------------------------------
// Teams and delegation (docs/research/multi-provider-viability.md §2.2)
// ---------------------------------------------------------------------------

/** Capabilities the team picker offers; free text is accepted too. */
export const WORKER_CAPABILITIES = ["code", "image", "fast", "review", "research", "ui"] as const;

/** One worker an orchestrator may delegate to. */
export type WorkerSlot = {
  accountId?: string;
  /** Unique within the team; what the orchestrator names it by. */
  name: string;
  provider: Provider;
  /** The provider's own model id; absent is the account default. */
  model?: string;
  effort?: string;
  capabilities: string[];
  /** A line for the orchestrator: when to use this worker. */
  note?: string;
  /** The user's own standing instructions for this worker, sent with every new task it gets. */
  prompt?: string;
  /** Absent inherits; present with empty arrays enables no optional resources. */
  resources?: MemberResourceSelection;
  /** Skills and MCP servers, by name, that a team installed from a catalog
   *  asked for and this computer did not have. Each joins `resources` once
   *  one of that name appears. Kept by the interface; the host ignores it. */
  wanted?: WantedResources;
};

/** Resources named by a catalog team, missing when it was installed. */
export type WantedResources = { skills: string[]; mcps: string[] };

/** `skills` and `mcps` are what the person ticked. `referencedSkills` also
 *  loads the skills those refer to (a catalog entry's `skillDependencies`,
 *  followed through), except the `excludedSkills` the person took out again.
 *  Both are left out when unused, so a selection saved before they existed is
 *  stored, compared and launched exactly as it was. */
export type MemberResourceSelection = { skills: string[]; mcps: string[]; referencedSkills?: boolean; excludedSkills?: string[] };
export type MemberMcpDependency = { name: string; evidence: "declared" | "reference"; required: boolean; mcpIds: string[] };
/** A provider whose skills can be copied into `~/.thingmaker/imported-skills/<provider>`. */
export type ImportedSkillsProvider = "claude" | "codex" | "gemini";
/** One provider's import. Once `imported`, the catalog lists the copies in
 *  place of the provider's own skills, as the last import left them: `outdated`
 *  of them have a source that changed since. Only `importedSkillsSetup` copies;
 *  listing the catalog never does. `syncedAt` is unix ms. */
export type ImportedSkillsStatus = { provider: ImportedSkillsProvider; imported: boolean; skills: number; outdated: number; syncedAt: number | null; problem: string | null };
/** `skillDependencies` holds the ids of the skills this one refers to (direct
 *  only). `provider` is whose skill or server it is. `duplicateOf` is the
 *  ThingMaker skill this one is a word-for-word copy of; both stay selectable. */
export type MemberResourceEntry = { id: string; kind: "skill" | "mcp"; name: string; description: string; group: string; source?: string; target?: string; available: boolean; problem: string | null; mcpDependencies?: MemberMcpDependency[]; dependencyNotes?: string[]; skillDependencies?: string[]; provider?: ImportedSkillsProvider | "thingmaker" | null; duplicateOf?: string };
export type MemberResourceCatalog = { entries: MemberResourceEntry[]; notes: string[]; problem: string | null; imports?: ImportedSkillsStatus[] };

/**
 * Who on a team may message the others directly: nobody, its members on
 * cloud providers, or everyone. A local model runs sandboxed and offline, and
 * a message to a cloud member is a way out of that, so it is left out unless
 * the team says `all`.
 */
export type AgentChat = "off" | "cloud" | "all";
export const DEFAULT_AGENT_CHAT: AgentChat = "cloud";

/** The team behind one orchestrator session. */
export type Combo = {
  workers: WorkerSlot[];
  /** Whether the orchestrator may also start its own provider's subagents. Read at session start. */
  nativeSubagents: boolean;
  /** Who may use the team chat; absent is the default, cloud members only. */
  agentChat?: AgentChat;
};

/** A team with its chat setting changed; the default is left out, as the host stores it. */
export function withAgentChat(combo: Combo, agentChat: AgentChat): Combo {
  const { agentChat: _previous, ...rest } = combo;
  return agentChat === DEFAULT_AGENT_CHAT ? rest : { ...rest, agentChat };
}

export const EMPTY_COMBO: Combo = { workers: [], nativeSubagents: false };

/** Who leads a team: a provider, and optionally its model and effort. */
export type OrchestratorChoice = { accountId?: string; resources?: MemberResourceSelection; provider: Provider; model?: string; effort?: string; wanted?: WantedResources };

/** A saved team: an orchestrator and its workers, ready to start a session with or apply to one. */
export type TeamPreset = {
  id: string;
  name: string;
  orchestrator: OrchestratorChoice;
  combo: Combo;
  updatedAt: number;
  /** Where a team installed from a catalog came from. */
  source?: TeamSource;
};

/** A catalog team as it was installed: what to compare a newer version with,
 *  and how to tell the person changed it since (`contentHash` is of the team
 *  as installed, in the form `teamContentHash` computes). */
export type TeamSource = { catalogId: string; catalogName: string; entryId: string; version: string; contentHash: string };

// ---------------------------------------------------------------------------
// Team catalogs: git repositories of teams, helpers and skills
// ---------------------------------------------------------------------------

/** The catalog every ThingMaker starts with; the person may remove it. */
export const DEFAULT_CATALOG_LOCATION = "Monteseu/thingmaker-teams";
export const DEFAULT_CATALOG_ID = "default";

/**
 * A catalog the person added: any git repository, fetched with the git on
 * this computer, so a private one works for whoever can clone it.
 * `location` is as typed: `owner/name` (GitHub), an https URL, or an SSH one
 * (`git@host:path` or `ssh://`). A token, when the person stored one for a
 * server their git cannot sign in to, stays in the system keychain: only
 * `hasToken` says it exists.
 */
export type CatalogSource = { id: string; location: string; branch?: string; isDefault: boolean; hasToken: boolean };

/** Why a catalog could not be read. `detail` is git's own words, when it said any. */
export type CatalogProblem = {
  kind: "noAccess" | "notFound" | "gitMissing" | "network" | "invalid" | "other";
  message: string;
  detail: string | null;
};

/** A catalog as it was last fetched. `name`, `description`, `maintainer` and
 *  `allowsSkills` come from its `thingmaker-catalog.json`. `refreshedAt` is unix ms. */
export type CatalogStatus = {
  source: CatalogSource;
  name: string | null;
  description: string | null;
  maintainer: string | null;
  allowsSkills: boolean;
  refreshedAt: number | null;
  counts: { teams: number; helpers: number; skills: number };
  problem: CatalogProblem | null;
};

/** A skill a catalog carries: its folder under `skills/`, and its SKILL.md front matter. */
export type CatalogSkill = { name: string; description: string; files: number; bytes: number };

/**
 * One thing a catalog offers. A team or helper file is passed on as `text`
 * (its JSON, read and checked by the interface's team-file reader, the same
 * one Import uses); a skill as `skill`. `path` is relative to the catalog's
 * root, such as `teams/unity-crew.team.json` or `skills/unity-scene-tools`.
 */
export type CatalogItem = { catalogId: string; kind: "team" | "helper" | "skill"; path: string; text?: string; skill?: CatalogSkill };

/** What `catalogSkillRead` shows before a skill is installed: its SKILL.md and the files beside it. */
export type CatalogSkillPreview = { name: string; skillMd: string; files: string[] };

export type JobStatus = "starting" | "running" | "waiting" | "succeeded" | "failed" | "cancelled";

/** What a job does after a temporary limit (an image limit, an account window, an overloaded server). */
export type JobRetryPolicy = {
  enabled: boolean;
  firstDelaySecs: number;
  stepSecs: number;
  maxDelaySecs: number;
  maxAttempts: number;
  maxWaitSecs: number;
};

/** A task an orchestrator handed to a worker. */
export type JobView = {
  id: string;
  /** The orchestrator's attachment handle. */
  orchestrator: string;
  worker: string;
  provider: Provider;
  model?: string;
  effort?: string;
  task: string;
  status: JobStatus;
  result?: string;
  error?: string;
  /** The worker asked for, when another took the task, and why. */
  reroutedFrom?: string;
  fallback?: { fromAccount: string; toAccount: string; reason: string };
  /** The job this one follows up, in the same worker session. */
  continues?: string;
  /** The worker's attachment handle, once it is open. */
  workerSession?: string;
  agentSessionId?: string;
  toolCalls: number;
  /** Retries after a temporary limit, so far. */
  attempts: number;
  /** What the job is waiting out, while it waits. */
  waitingReason?: string;
  pendingQuotaChoice?: PendingQuotaChoice;
  retryAtUnixMs?: number;
  startedAtUnixMs: number;
  finishedAtUnixMs?: number;
  /** The worker's session was closed: idle too long, or its orchestrator ended. */
  workerClosed?: boolean;
  /** Taken by a worker that had already done an earlier job, keeping its context. */
  warm?: boolean;
  /** Started by a message from another agent, not by the orchestrator's `delegate`. */
  chat?: boolean;
};

/** Emitted by the host on every job change. */
/** A session's kept title changed (titles.rs). */
export const SESSION_TITLE_EVENT = "thingmaker://session-title";
export type SessionTitleChange = { agentSessionId: string; title: string };

export const JOB_EVENT = "thingmaker://job";
/** The list of jobs cut short by a restart or a closed session changed. */
export const INTERRUPTED_JOBS_EVENT = "thingmaker://interrupted-jobs";

// ---------------------------------------------------------------------------
// Providers: programs, sign-in and model catalogs
// ---------------------------------------------------------------------------

/** What a provider reported about its own sign-in. */
export type ProviderAuthStatus = {
  provider: Provider;
  loggedIn?: boolean;
  setupRequired?: boolean;
  method?: string;
  account?: string;
  plan?: string;
  problem?: string;
};

/** A provider's program, resolved. */
export type ResolvedProvider = { provider: Provider; program: string; prefixArgs: string[]; source: "settings" | "environment" | "discovered" };

export type ProviderInfo = { provider: Provider; label: string; resolved?: ResolvedProvider; problem?: string; auth?: ProviderAuthStatus };

/** Where a provider's program is, as chosen in Settings. `script` is Claude's adapter entry point. */
export type ProviderLocation = { program: string; script?: string };

/** One model a provider says this account can select. */
export type ProviderModel = {
  id: string;
  name: string;
  description?: string;
  /** The provider's own description says it costs beyond the subscription. */
  needsCredits: boolean;
  efforts: string[];
  defaultEffort?: string;
  inputImage: boolean;
  isDefault: boolean;
};

// ---------------------------------------------------------------------------
// Files and review (FS, REV)
// ---------------------------------------------------------------------------

export type EntryKind = "file" | "dir" | "symlink" | "other";

export type DirEntry = {
  name: string;
  relativePath: string;
  kind: EntryKind;
  bytes: number;
  ignored: boolean;
  hidden: boolean;
  modifiedUnixMs: number | null;
};

export type FileRead = {
  relativePath: string;
  content: string;
  contentHash: string;
  bytes: number;
  totalLines: number;
  offsetLine: number;
  returnedLines: number;
  truncated: boolean;
  binary: boolean;
  editable: boolean;
  crlf: boolean;
  modifiedUnixMs: number | null;
};

export type WriteOutcome = { relativePath: string; contentHash: string; bytes: number };

export type BaselineRecord = {
  id: string;
  workspaceId: string;
  sessionId?: string;
  scope: string;
  baseRef?: string;
  manifestHash: string;
  fileCount: number;
  omittedCount: number;
  createdAt: number;
};

export type ChangeKind = "added" | "modified" | "deleted" | "renamed" | "mode_changed";

export type FileChange = {
  path: string;
  kind: ChangeKind;
  renamedFrom?: string;
  beforeHash?: string;
  afterHash?: string;
  beforeBytes: number;
  afterBytes: number;
  beforeMode?: number;
  afterMode?: number;
  binary: boolean;
  unified?: string;
  omitted?: string;
  additions: number;
  deletions: number;
};

export type DiffReport = {
  scope: string;
  label: string;
  baseRef: string;
  files: FileChange[];
  truncated: boolean;
  computedAtUnixMs: number;
};

export type DiffScope = "baseline" | "working_tree" | "staged" | "turn";

export type RepositoryInfo = {
  head: string;
  detached: boolean;
  remotes: string[];
  upstream?: string;
  ahead: number;
  behind: number;
  branches: string[];
  root: string;
};

export type CommitOutcome = { commit: string; summary: string };

export type FileVersions = {
  path: string;
  before: string | null;
  after: string | null;
  beforeLabel: string;
  afterLabel: string;
  afterHash: string | null;
};

export type WorktreeEntry = {
  path: string;
  head?: string;
  branch?: string;
  bare: boolean;
  detached: boolean;
  locked: boolean;
  prunable: boolean;
  isMain: boolean;
};

export type WorktreeRecord = {
  id: string;
  workspaceId: string;
  path: string;
  branch: string;
  baseRef: string;
  pinned: boolean;
  createdAt: number;
  removedAt?: number;
};

export type WorktreeView = { git: WorktreeEntry[]; managed: WorktreeRecord[]; managedRoot: string };

export type WorktreeCreated = { record: WorktreeRecord; workspace: WorkspaceRecord; carriedPatchBytes: number; carriedUntracked: number };

export type WorktreeRemovePreview = {
  path: string;
  branch: string;
  liveSessions: string[];
  dirtyFiles: string[];
  untrackedFiles: string[];
  pinned: boolean;
};

// ---------------------------------------------------------------------------
// Big Thing: long-horizon goals (docs/plans/odyssey.md)
// ---------------------------------------------------------------------------

export type OdysseyState = "draft" | "running" | "waiting_usage" | "paused" | "blocked" | "complete" | "abandoned";
export type StopCondition = "goal_complete" | "milestone_complete" | "manual";
export type OnUsageReset = "continue_automatically" | "notify_only" | "stop";
/** What the runner does with a milestone the agent claims is done but nothing
 *  has checked. `continue` never means verified — the milestone stays
 *  `reported` and the verified count still only counts real evidence. */
export type OnReport = "wait" | "continue";
/** A plan change the agent proposes waits for the user, or lands at once with the diff shown after. */
export type OnPlanChange = "tasks_auto" | "review" | "auto";
/** Which orchestrator a goal runs on. `either` starts where it is and moves
 *  when the account it is on is spent; the other two pin it. */
/** Who runs a Big Thing goal. Separate from ordinary saved-team leadership. */
export type Orchestrator = "claude" | "codex" | "either";

/** What the Claude account said about itself when it was last asked.
 *  There is no usage endpoint on that side: this is the adapter's own answer
 *  to a catalog probe, or the rate-limit error a refused prompt returned. */
export type ClaudeAccountStatus = {
  available: boolean;
  resetAtUnix?: number;
  message?: string;
  /** Why it could not be asked. An unaskable account is treated as available. */
  problem?: string;
};
export type PlanChangeState = "proposed" | "applied" | "rejected";
export type QuestionState = "open" | "answered" | "dismissed";

/** A plan change the agent proposed (docs/plans/odyssey.md §11.9). */
export type PlanChangeRecord = {
  id: string;
  odysseyId: string;
  at: number;
  /** The operations, JSON as the renderer wrote them. */
  ops: string;
  /** The diff, one line per operation. */
  summary: string;
  reason?: string;
  state: PlanChangeState;
  decidedAt?: number;
  decisionNote?: string;
};

/** A decision the agent handed to the user (docs/plans/odyssey.md §11.10). */
export type QuestionRecord = {
  id: string;
  odysseyId: string;
  at: number;
  kind: string;
  question: string;
  options: string[];
  /** What the agent does until it hears back. */
  fallback?: string;
  state: QuestionState;
  answer?: string;
  answeredAt?: number;
  /** The task it stands for: an approval step (`kind: "approval"`), or a loop at its limit (`kind: "loop_limit"`). */
  stepId?: string;
};
export type NewQuestion = { odysseyId: string; kind: string; question: string; options: string[]; fallback?: string };
export type MilestoneState = "planned" | "active" | "reported" | "verified" | "failed" | "skipped";
/** How a milestone's completion is decided. `manual` means only the user can. */
export type CheckKind = "manual" | "command" | "files_exist" | "tests_pass";
/** Which lane produced a check's evidence; they are not equally strong. */
export type CheckSource = "desktop" | "agent_tool_result" | "user";
export type StepState = "pending" | "in_progress" | "done" | "blocked";
export type JournalKind = "continuation" | "briefing" | "report" | "checkpoint" | "check" | "wait" | "resume" | "guard" | "state" | "plan";

export type OdysseyRecord = {
  id: string;
  workspaceId: string;
  sessionId?: string;
  title: string;
  brief: string;
  state: OdysseyState;
  stopCondition: StopCondition;
  onUsageReset: OnUsageReset;
  onReport: OnReport;
  /** Minutes of no events at all before a running turn is cancelled as dead.
   *  0 never cancels. */
  deadTurnMinutes: number;
  maxContinuations: number;
  continuationsUsed: number;
  tokenBudget?: number;
  tokensUsed: number;
  /** The document this goal's plan was read from, when one was given. The text
   *  itself is not in the view; `odysseyPlanDocument` reads it on demand. */
  planSource?: string;
  planDocumentBytes?: number;
  /** Workspace-relative path to the document, when the agent can open it. */
  planPath?: string;
  /** The project's test command: what the planner is told to use as each
   *  milestone's check when the document names nothing better. */
  defaultCheck?: string;
  onPlanChange: OnPlanChange;
  /** Which orchestrator this goal runs on, and whether it may move accounts. */
  orchestrator: Orchestrator;
  /** Who hands the plan's tasks to workers: the orchestrator, or the runner. */
  dispatch?: Dispatch;
  /** With runner dispatch, a finished task is reviewed on another provider. */
  reviewTasks?: boolean;
  /** Whether the run gets its own branch and worktree when it starts. */
  isolate?: boolean;
  /** The checkout the run's worktree branched from, once it has one. */
  sourceWorkspaceId?: string;
  worktreePath?: string;
  branch?: string;
  baseRef?: string;
  /** Stay on one account until it is spent, or spread across them. */
  accountPolicy?: AccountPolicy;
  coordinatorAccounts?: CoordinatorAccounts;
  /** The team the run started with, from a preset. */
  team?: GoalTeam;
  createdAt: number;
  updatedAt: number;
};

export type Dispatch = "agent" | "runner";
export type AccountPolicy = "drain" | "spread";
/** The orchestrator and workers a goal runs with. */
export type CoordinatorAccount = { provider: Provider; id: string };
export type CoordinatorAccounts = { primary: CoordinatorAccount | null; backups: CoordinatorAccount[] };
export type GoalTeam = { orchestrator?: { provider?: Provider; accountId?: string; model?: string; effort?: string }; combo?: Combo; coordinatorAccounts?: CoordinatorAccounts };

export type OdysseyStep = {
  id: string;
  milestoneId: string;
  position: number;
  title: string;
  state: StepState;
  note: string;
  detail: string;
  /** The subagent named for this task, by the agent or matched by the desktop. */
  agentName?: string;
  /** What the desktop saw that subagent running on: evidence, not the agent's word. */
  harness?: string;
  model?: string;
  /** Step ids this task waits for. */
  dependsOn: string[];
  startedAt?: number;
  updatedAt?: number;
  finishedAt?: number;
  /** What the task needs from a worker (`image`, `review`). */
  capability?: string;
  /** The job the runner handed the task to. */
  jobId?: string;
  /** A cross-provider review of the result. */
  review?: string;
  /** Work for a worker, or the user's own approval. Absent on older rows: work. */
  kind?: StepKind;
  /** Tasks whose results this one is given. */
  uses?: string[];
  /** The task's result, bounded, once it has one. */
  result?: string;
  /** The task to go back to when this one asks for changes. */
  loopTo?: string;
  /** Rounds before the loop stops; absent is no limit. */
  loopLimit?: number;
  loopAtLimit?: LoopAtLimit;
  /** Which attempt the task is on, from 1. */
  round?: number;
  /** What the last loop back asked of this task. */
  feedback?: string;
};

/** A task is work for a worker, or the user's own approval: the run stops there and asks. */
export type StepKind = "work" | "approval";
/** What happens when a loop has used its rounds: ask the user, stop the run, or carry on with the work as it is. */
export type LoopAtLimit = "ask" | "stop" | "continue";
/** The user's decision at an approval, or at a loop's limit. */
export type ApprovalDecision = "approve" | "send_back" | "stop";

/** `loopTo: ""` clears the loop; `loopLimit: 0` is no limit. */
export type StepEdit = { title?: string; detail?: string; dependsOn?: string[]; kind?: StepKind; uses?: string[]; loopTo?: string; loopLimit?: number; loopAtLimit?: LoopAtLimit };

export type MilestoneRecord = {
  id: string;
  odysseyId: string;
  position: number;
  title: string;
  detail: string;
  state: MilestoneState;
  checkKind: CheckKind;
  checkSpec?: string;
  checkRanAt?: number;
  checkPassed?: boolean;
  checkOutput?: string;
  checkSource?: CheckSource;
  verifiedAt?: number;
  /** The model's own last claim about this milestone, kept as a claim. */
  reportedNote?: string;
  /** Where in the plan document this came from: a heading or a line range. */
  section?: string;
  steps: OdysseyStep[];
};

/** How far an amendment has got: queued, carried to the model, acted on. */
export type AmendmentState = "pending" | "told" | "applied" | "discarded";

/** A workspace-relative file or folder the agent can open for itself. */
export type AmendmentRef = { path: string; kind: string; detail: string };

/** Something the user wants folded into a goal that is already running. */
export type AmendmentRecord = {
  id: string;
  odysseyId: string;
  at: number;
  note: string;
  /** Only for a document outside the workspace, which is inlined in the prompt. */
  documentSource?: string;
  documentBytes?: number;
  refs: AmendmentRef[];
  state: AmendmentState;
  /** How many prompts have carried it; repeating is bounded. */
  tellCount: number;
  /** The goal's `continuationsUsed` when it was last carried. */
  toldAtContinuation?: number;
  toldAt?: number;
  settledAt?: number;
  /** `change` expects a plan change back and is re-told until one comes;
   *  `note` is an instruction, carried once and closed as delivered. Absent
   *  on rows from before the distinction: a change. */
  kind?: "change" | "note";
};

export type NewAmendment = {
  odysseyId: string;
  note: string;
  document?: string;
  documentSource?: string;
  refs: AmendmentRef[];
  kind?: "change" | "note";
};

/** What a desktop-run check reported (`odyssey_run_check`). */
export type CheckOutcome = {
  passed: boolean;
  exitCode?: number;
  /** One line for the badge: what ran and how it ended. */
  summary: string;
  /** The bounded tail kept as evidence. */
  output: string;
  durationMs: number;
  timedOut: boolean;
};

/** Where a plan document ended up, and whether it had to be copied in. */
export type AdoptedPlan = { path: string; copied: boolean };

export type RunCheckResponse = { outcome: CheckOutcome; milestone: MilestoneRecord };

/** Where the `big-thing` skill landed, and whether this call wrote it. */
export type SkillInstall = { path: string; changed: boolean };

export type OdysseyJournalEntry = {
  id: string;
  odysseyId: string;
  at: number;
  kind: JournalKind;
  milestoneId?: string;
  baselineId?: string;
  summary: string;
  detail?: string;
  /** For a prompt: the provider and model of the session it went to. */
  provider?: Provider;
  model?: string;
};

export type OdysseyView = { goal: OdysseyRecord; milestones: MilestoneRecord[]; journal: OdysseyJournalEntry[] };

export type NewOdyssey = {
  workspaceId: string;
  /** The agent's id for the session. The native side resolves it to the desktop
   *  session row the goal's foreign key points at. */
  agentSessionId?: string;
  /** The provider that session runs on, for a session with no record yet. */
  provider?: Provider;
  title: string;
  brief: string;
  stopCondition: StopCondition;
  onUsageReset: OnUsageReset;
  onReport?: OnReport;
  maxContinuations: number;
  tokenBudget?: number;
  /** A plan document to hand to the model, and where it came from. Big Thing
   *  never reads it for milestones; the session's model proposes those. */
  planSource?: string;
  planDocument?: string;
  planPath?: string;
  defaultCheck?: string;
  dispatch?: Dispatch;
  reviewTasks?: boolean;
  isolate?: boolean;
  accountPolicy?: AccountPolicy;
  team?: GoalTeam;
};

/** Absent fields are left as they are; `tokenBudget: null` clears the budget. */
export type GoalEdit = {
  title?: string;
  brief?: string;
  stopCondition?: StopCondition;
  onUsageReset?: OnUsageReset;
  onReport?: OnReport;
  deadTurnMinutes?: number;
  maxContinuations?: number;
  tokenBudget?: number | null;
  /** `null` clears it. */
  defaultCheck?: string | null;
  onPlanChange?: OnPlanChange;
  orchestrator?: Orchestrator;
  dispatch?: Dispatch;
  reviewTasks?: boolean;
  isolate?: boolean;
  accountPolicy?: AccountPolicy;
  coordinatorAccounts?: CoordinatorAccounts;
  /** `null` clears it. */
  team?: GoalTeam | null;
};

/** What the engine is doing for one goal right now (ADR-010). */
export type BigThingRuntime = {
  resumeAt?: number;
  lastReason: string;
  lastReasonAt: number;
  ticking: boolean;
  stalledSince?: number;
  stallNotified: boolean;
  /** The attachment the goal runs on now. */
  sessionHandle?: string;
  /** What the spend forecast says about the next turn. */
  forecast?: string;
};

/** What the engine tells the interface, on `BIGTHING_EVENT`. */
export type BigThingEvent =
  | { kind: "changed"; goalId: string; workspaceId: string; agentSessionId?: string | null }
  | { kind: "runtime"; goalId: string; runtime: BigThingRuntime }
  | { kind: "announce"; goalId: string; text: string }
  | { kind: "notify"; goalId: string; workspaceId: string; attention: "needs_input" | "blocked" | "done"; text: string }
  | { kind: "session_opened"; workspaceId: string; handle: string; agentSessionId: string }
  | { kind: "session_named"; workspaceId: string }
  /** A nested fork reported back: held for its parent's next message. */
  | { kind: "nested_report"; workspaceId: string; parentAgentSessionId: string; report: NestedReport }
  /** A session's agent loaded a document into its Big Thing tab. */
  | { kind: "document_loaded"; handle: string; path: string }
  | { kind: "moved"; goalId: string; fromAgentSessionId?: string | null; toAgentSessionId: string; toHandle: string };

export const BIGTHING_EVENT = "thingmaker://bigthing";

// ---------------------------------------------------------------------------
// Crew: every open session at a glance (Home, the desktop widget and the
// phone's home-screen widgets). The main window works the summary out from
// the sessions it holds and publishes it; the host keeps the latest, shows it
// in the widget window and forwards it to a paired phone. Titles and one-line
// activity only: never transcripts, commands or file contents.
// ---------------------------------------------------------------------------

/** How a session stands, most urgent first. */
export type CrewState = "needs" | "failed" | "working" | "turn" | "idle";

export type CrewDigestSession = {
  id: string;
  workspaceId: string;
  title: string;
  project: string;
  provider: Provider;
  state: CrewState;
  /** One line: what it is doing now, or why it stopped. */
  line: string;
  done: number;
  total: number;
  /** Helpers working beside the lead. */
  helpers: number;
};

export type CrewDigest = {
  /** Milliseconds since the epoch when it was worked out. */
  at: number;
  counts: { needs: number; failed: number; working: number; turn: number; idle: number };
  /** The most urgent first, at most twelve. */
  sessions: CrewDigestSession[];
};

/** The latest crew digest, from the host. */
export const CREW_EVENT = "thingmaker://crew";
/** The crew widget asked the main window to open a session. */
export const CREW_OPEN_EVENT = "thingmaker://crew-open";

// ---------------------------------------------------------------------------
// Ultra-Review: a panel of models from several providers reviews one change,
// then cross-examines its own findings (crates/.../ultrareview).
// ---------------------------------------------------------------------------

export const ULTRA_REVIEW_EVENT = "thingmaker://ultra-review";

export type UrSeverity = "low" | "medium" | "high" | "critical";
export type UrLens = "architecture" | "correctness" | "tests" | "security" | "performance" | "readability" | "devils_advocate" | "general";
export const UR_LENSES: readonly UrLens[] = ["architecture", "correctness", "tests", "security", "performance", "readability", "devils_advocate", "general"] as const;

export type UrTarget = {
  kind: "pr" | "branch";
  number?: number;
  title: string;
  url?: string;
  baseRef: string;
  headRef: string;
  baseSha: string;
  headSha: string;
  files: number;
  additions: number;
  deletions: number;
};

export type UrReviewer = {
  /** "A", "B", …: the only name other reviewers see. */
  id: string;
  provider: Provider;
  model?: string;
  effort?: string;
  lens: UrLens;
  focus?: string;
  chair: boolean;
  absent: boolean;
  done?: string;
  lastJob?: string;
};

export type UrConfig = { quick: boolean; rounds: number; requireEvidence: boolean; allowTests: boolean };

export type UrEntryKind = "claim" | "confirm" | "challenge" | "refine" | "defend" | "accept" | "withdraw" | "note";
export type UrEntry = { by: string; kind: UrEntryKind; text: string; evidence?: string; severity?: UrSeverity; fix?: string; round: number; at: number };
export type UrStanding = "open" | "confirmed" | "contested" | "challenged" | "withdrawn";
export type UrFinding = { id: string; author: string; title: string; severity: UrSeverity; file?: string; line?: number; thread: UrEntry[]; standing: UrStanding; settled: boolean };

export type UrOutcome = "confirmed" | "refuted" | "split" | "withdrawn";
export type UrDecision = "fix" | "leave";
export type UrVerdictItem = { finding: string; outcome: UrOutcome; severity?: UrSeverity; summary: string; fix?: string; for?: string; against?: string; decision?: UrDecision };
export type UrRecommendation = "approve" | "approve_with_fixes" | "request_changes";
export type UrVerdict = { recommendation: UrRecommendation; headline: string; summary: string; items: UrVerdictItem[]; byChair: boolean };

export type UrPhase = "blind" | "cross" | "rebuttal" | "verdict" | "done";
export type UrStatus = "running" | "done" | "failed" | "cancelled" | "interrupted";

export type UltraReview = {
  id: string;
  workspaceId: string;
  host: string;
  target: UrTarget;
  config: UrConfig;
  reviewers: UrReviewer[];
  findings: UrFinding[];
  verdict?: UrVerdict;
  phase: UrPhase;
  round: number;
  status: UrStatus;
  error?: string;
  root: string;
  log: string[];
  createdAt: number;
  updatedAt: number;
  finishedAt?: number;
};

export type UrSeat = { provider: Provider; model?: string; effort?: string; lens: UrLens; focus?: string; chair: boolean };
export type UrStartRequest = { workspaceId: string; host: string; kind: "pr" | "branch"; number?: number; seats: UrSeat[]; config: UrConfig };
export type UrPullRequest = { number: number; title: string; headRefName: string; baseRefName: string; url: string; additions: number; deletions: number; changedFiles: number; isDraft: boolean; author?: { login: string } | null; state?: string };
export type UrSeatRecord = { provider: Provider; model?: string; lens: UrLens; raised: number; confirmed: number; reviews: number };

/** The key a review's reviewers run under, as their jobs' `orchestrator`. */
export const ultraReviewKey = (id: string) => `ultra-review:${id}`;

/** What a nested fork said, held for the session it was copied from: context
 *  for that session's next message, never a prompt of its own. */
export type NestedReport = { forkAgentSessionId: string; title: string; text: string; atUnixMs: number };

/** Phone access changed: a phone paired, connected or left; the bridge started or stopped. */
export const REMOTE_EVENT = "thingmaker://remote";

/** How the Mac's connection to its Cloudflare relay is doing. */
export type RelayView = {
  url: string | null;
  state: "off" | "connecting" | "connected" | "error";
  message: string | null;
  /** Whether a Cloudflare Access service token is set. */
  access: boolean;
};

/** A phone paired with this Mac. */
export type RemoteDevice = { id: string; name: string; pairedAt: number; lastSeen: number | null; connected: boolean };

/** An open pairing: the QR the phone scans, and the code it carries. */
export type RemotePairing = { code: string; expiresAt: number; payload: string; qrSvg: string };

/** Relay: both meet at the user's Cloudflare Worker. Direct: the user's own tunnel reaches the computer. */
export type ConnectionMode = "relay" | "direct";

export type RemoteStatus = {
  enabled: boolean;
  port: number;
  /** This Mac's name, as the phone shows it. */
  name: string;
  /** How the phone reaches this computer. */
  mode: ConnectionMode;
  /** The public HTTPS address of the user's tunnel, for the direct mode. */
  directUrl: string | null;
  /** The computer's line to its Cloudflare relay. */
  relay: RelayView;
  /** Loopback addresses the bridge listens on (the direct mode's tunnel target). */
  listening: string[];
  devices: RemoteDevice[];
  pairing: RemotePairing | null;
  /** Apps sent to phones today, newest first. */
  offers: ApkOffer[];
};

/** An Android app offered to a phone, and what the phone last said about it. */
export type ApkOffer = {
  id: string;
  name: string;
  size: number;
  sha256: string;
  device: string | null;
  offeredAt: number;
  expiresAt: number;
  /** sent, downloading, confirm (Android is asking), installed, failed, cancelled. */
  state: string;
  message: string | null;
};

/** Where a goal is moved: an open session by handle, or a fresh one. */
export type BigThingMoveTarget = { kind: "session"; handle: string } | { kind: "new"; provider: Provider };

/** One checkpoint commit on a run's own branch. */
export type RunCommit = { commit: string; subject: string };
export type MergeOutcome = { outcome: "merged"; commit: string } | { outcome: "up_to_date" } | { outcome: "conflicts"; files: string[] };

/** The project's shared memory. */
export type MemoryKind = "decision" | "convention" | "fact" | "todo" | "warning";
export type MemoryEntry = { id: string; workspaceId: string; kind: MemoryKind; title: string; body: string; author: string; odysseyId?: string; createdAt: number; updatedAt: number };
export type MemoryWrite = { id?: string; kind: MemoryKind; title: string; body: string };

export type MilestoneEdit = { title?: string; detail?: string; checkKind?: CheckKind; checkSpec?: string | null; section?: string | null };

/** Workspace-relative path of the handoff note the agent keeps for a run. */
export const ODYSSEY_STATE_NOTE = "docs/big-thing/STATE.md";
/** Workspace-relative directory subagents write their results into. */
export const ODYSSEY_AGENT_NOTES_DIR = "docs/big-thing/agents";

/** One file a run has written into the workspace, with its age. */
export type NoteInfo = { path: string; bytes: number; modifiedAtUnixMs: number };
export type WorkspaceNotes = { state?: NoteInfo; agentNotes: NoteInfo[] };

/** A per-turn checkpoint: the tree now against the tree at the previous one. */
export type OdysseyCheckpointFile = { path: string; kind: "added" | "modified" | "deleted" | "renamed" | "mode_changed"; additions: number; deletions: number };
export type OdysseyCheckpoint = {
  /** Every path with its content hash, hashed: equal means an identical tree. */
  treeHash: string;
  fileCount: number;
  /** No earlier checkpoint existed for this goal, so nothing is "changed". */
  first: boolean;
  changed: number;
  additions: number;
  deletions: number;
  /** The list below was cut; `changed` is still exact. */
  truncated: boolean;
  files: OdysseyCheckpointFile[];
};

/** One reading of the usage windows with the session's token counters. */
export type NewUsageSample = {
  odysseyId: string;
  primaryUsedPercent?: number;
  primaryResetAt?: number;
  secondaryUsedPercent?: number;
  secondaryResetAt?: number;
  calls: number;
  paidInputTokens: number;
  cachedInputTokens: number;
  outputTokens: number;
  reasoningTokens: number;
};
export type UsageSampleRecord = NewUsageSample & { id: number; at: number };

export type SpendVerdict = "cached_counts" | "cached_free" | "output_only" | "inconclusive" | "insufficient";
export type SpendHypothesis = { verdict: SpendVerdict; counts: string; tokensPerPercent?: number; rmse: number };
/** What a run's usage samples say the subscription window charges. */
export type SpendModel = { samples: number; pairs: number; hypotheses: SpendHypothesis[]; verdict: SpendVerdict; note: string };

export type EditorProfile = "vscode" | "rider" | "cursor" | "system";

// ---------------------------------------------------------------------------
// Terminals, history, outbox (TERM, REC)
// ---------------------------------------------------------------------------

export type TerminalInfo = {
  id: string;
  cwd: string;
  program: string;
  cols: number;
  rows: number;
  exited: boolean;
  exitCode: number | null;
  pid: number | null;
};

export type TerminalEvent = { type: "output"; dataBase64: string } | { type: "exit"; code: number | null };

export type TerminalOpened = { info: TerminalInfo; workspaceId: string; environmentNote: string };

export type OpenSessionEntry = { localSetup?: LocalSessionSetup; handle: SessionHandle; workspaceId: string | null; root: string; agentSessionId: string; /** The main session's handle, for a side session. */ sideOf?: string };

export type OutboxRecord = {
  requestId: string;
  sessionId: string;
  contentHash: string;
  payloadRef: string;
  state: SubmissionState;
  generation: DecimalId;
  message?: string;
  createdAt: number;
  updatedAt: number;
};

export type OutboxEntry = { record: OutboxRecord; agentSessionId: string | null; text: string | null };

// ---------------------------------------------------------------------------
// Context sources and integration configuration (CTX-01, CFG-04..11)
// ---------------------------------------------------------------------------

/** `thingmaker` is `~/.thingmaker/skills`: no agent reads it natively, the
 *  member selector offers its skills to every agent, and it has no workspace. */
export type SkillScope = "project" | "user" | "thingmaker";
export type SkillEntry = {
  directoryName: string;
  scope: SkillScope;
  path: string;
  name?: string;
  description?: string;
  bytes: number;
  contentHash: string;
  resources: string[];
  problems: string[];
  shadows?: SkillScope;
  shadowed: boolean;
};
export type SkillFrontmatter = { name?: string; description?: string; other: Record<string, string>; problems: string[] };
/** An instruction file an agent reads at session start. `readBy` lists the
 *  providers whose convention it is (`AGENTS.md` is Codex's, `CLAUDE.md` Claude Code's). */
export type InstructionFile = { path: string; bytes: number; contentHash: string; depth: number; readBy: Provider[] };
export type ContextSources = {
  root: string;
  instructionFiles: InstructionFile[];
  skills: SkillEntry[];
  notes: string[];
};
export type InstructionFileName = "AGENTS.md" | "CLAUDE.md";
export type ConfigTarget =
  | { kind: "instructions"; workspaceId: string; file: InstructionFileName }
  | { kind: "skill"; scope: SkillScope; workspaceId: string | null; directoryName: string };
export type ConfigFile = {
  path: string;
  exists: boolean;
  language: "markdown";
  content: string;
  contentHash?: string;
  skill?: SkillFrontmatter;
};
export type ConfigWriteOutcome = { path: string; contentHash: string; status: "saved_pending_reload" };
export type ImportedSkill = {
  directoryName: string;
  stagedSubpath: string;
  frontmatter: SkillFrontmatter;
  files: string[];
  bytes: number;
  problems: string[];
  collidesWith?: SkillScope;
  shadowsOrShadowedBy?: SkillScope;
};
export type ImportPlan = { stagingId: string; source: string; sourceKind: string; skills: ImportedSkill[]; rejected: string[]; totalBytes: number; entries: number };
export type AppliedSkill = { directoryName: string; path: string; replaced: boolean; backup?: string };
export type RemovedSkill = { directoryName: string; path: string; backup?: string };

/** Content Credentials (C2PA) read from a generated image. */
export type ContentCredentials = { generator?: string; generatorVersion?: string; claimGenerator?: string; created?: string };
export type WorkspaceImage = { relative: string; absolutePath: string; mime: string; width: number; height: number; bytes: number; dataBase64: string; credentials?: ContentCredentials };
export type RuntimeEnvInfo = { names: string[]; available: boolean; backend: string };

/** How an MCP server is reached: a program started on stdio, or a URL. */
export type McpTransport =
  | { type: "stdio"; command: string; args: string[]; env: Record<string, string> }
  | { type: "http"; url: string; headers: Record<string, string> };
export type McpServerSpec = { name: string; transport: McpTransport };
/** `user`: every project. `local`: this project only (Claude Code). `project`: the shared .mcp.json. */
export type McpScope = "user" | "local" | "project";
/** A server a provider has configured; secret values are never sent, only names. */
export type InstalledMcpServer = {
  name: string;
  provider: Provider;
  scope: McpScope;
  kind: "stdio" | "http";
  summary: string;
  envKeys: string[];
  headerKeys: string[];
  enabled: boolean;
  source: string;
};
export type McpOverview = { servers: InstalledMcpServer[]; providers: { provider: Provider; available: boolean; problem?: string }[]; folder?: string | null };
export type McpCatalogEntry = { id: string; title: string; description: string; homepage: string; spec: McpServerSpec; needs?: "node" | "uv"; secrets: [string, string][] };
export type McpInstallOutcome = { provider: Provider; ok: boolean; message: string };
export type McpProbe = { server?: string | null; version?: string | null; tools: string[] };

/** A reusable, user-authored context selection (CTX-04). Stored locally. */
export type ContextBundle = { id: string; name: string; instructions: string; refs: Mention[] };

// ---------------------------------------------------------------------------
// Attachments and mentions (UX-06, UX-07)
// ---------------------------------------------------------------------------

export type MediaKind = "image" | "audio" | "document";
export type AttachmentSnapshot = {
  id: string;
  name: string;
  mime: string;
  kind: MediaKind;
  bytes: number;
  width?: number;
  height?: number;
  blobPath: string;
  sourcePath?: string;
  document?: { text: string; warnings: string[] };
};
export type AttachmentPreview = { id: string; mime: string; dataBase64: string };
export type MentionMode = { mode: "path_reference" } | { mode: "copied_content"; startLine?: number; endLine?: number };
export type Mention = { relativePath: string; mode: MentionMode };
export type FileSearchResult = { matches: string[]; truncated: boolean };

// ---------------------------------------------------------------------------
// Artifacts (ART-01..04)
// ---------------------------------------------------------------------------

export type Provenance = "runtime_reported" | "observed";
export type ArtifactViewer = "text" | "markdown" | "json" | "code" | "image" | "markup_source" | "external";
export type ArtifactRecord = {
  id: string;
  workspaceId: string;
  environmentId: string;
  agentSessionId?: string;
  callId?: string;
  logicalPath: string;
  mime: string;
  viewer: ArtifactViewer;
  contentHash: string;
  bytes: number;
  provenance: Provenance;
  sourcePath: string;
  previousId?: string;
  version: number;
  createdAt: number;
};
export type ArtifactContent = {
  record: ArtifactRecord;
  text?: string;
  dataBase64?: string;
  width?: number;
  height?: number;
  truncated: boolean;
  unavailable?: string;
};
export type ArtifactsRefreshOutcome = { scanned: number; newVersions: number; artifacts: ArtifactRecord[]; notes: string[] };
export type ExportManifestEntry = {
  id: string;
  logicalPath: string;
  exportedAs: string;
  contentHash: string;
  bytes: number;
  mime: string;
  provenance: Provenance;
  callId?: string;
  agentSessionId?: string;
  version: number;
  createdAt: number;
};
export type ExportOutcome = { directory: string | null; written: ExportManifestEntry[]; excluded: { id: string; reason: string }[]; sensitiveHits: number };

// ---------------------------------------------------------------------------
// Support and storage (REL-06, section 15.2)
// ---------------------------------------------------------------------------

export type StorageEntry = { name: string; path: string; bytes: number; policy: string };
export type StorageReport = { dataDir: string; entries: StorageEntry[]; attachments: number; artifactVersions: number; notes: string[] };
export type CleanupCandidate = { kind: string; path: string; bytes: number; reason: string };

/** Token usage aggregated from the agent's canonical transcript (CTX-03). */
export type UsageCall = {
  generation: number;
  itemId: string;
  kind: string;
  /** Further transcript items that repeated this response's usage object. */
  foldedItemIds?: string[];
  createdAt?: string;
  inputTokens: number;
  outputTokens: number;
  reasoningTokens?: number;
  cachedInputTokens?: number;
  cacheWriteInputTokens?: number;
  contextWindow?: number;
  cost?: unknown;
  /** Re-sent prefix this call could have had from cache but did not. Absent on
   *  the first call of a session and when no cached figure was reported. */
  missedPrefixTokens?: number;
};
export type UsageTotals = {
  /** Model responses, not transcript items. */
  calls: number;
  inputTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  cachedInputTokens: number;
  cacheWriteInputTokens: number;
  /** Items folded into an earlier call because they repeated its usage. */
  foldedItems: number;
  /** Input the provider did not serve from its prompt cache. */
  paidInputTokens: number;
  /** Prefix re-sent after an earlier call already sent it: the ceiling on what
   *  caching could save. */
  cacheablePrefixTokens: number;
  /** Cacheable prefix the provider did not serve from cache. */
  missedPrefixTokens: number;
  /** A call reported no cached figure, so the three above are estimates. */
  cachePartial: boolean;
  partial: boolean;
};
/** One window of an account's percentage rate limit (5-hour or weekly). */
export type UsageWindow = { label?: string; usedPercent: number; windowSeconds: number; resetAfterSeconds?: number; resetAtUnix?: number };
/** Account-wide subscription status, for a provider that reports its windows
 *  as percentages (Codex). Derived from the provider's own quota events. */
export type UsageSnapshot = {
  fetchedAtUnixMs: number;
  planType?: string;
  email?: string;
  allowed: boolean;
  limitReached: boolean;
  primary?: UsageWindow;
  secondary?: UsageWindow;
  /** All model-group windows when a provider reports independent buckets. */
  windows?: UsageWindow[];
  creditsBalance?: string;
  rateLimitReachedType?: string;
};
export type TranscriptUsage = { path: string; bytes: number; lines: number; parseErrors: number; schemaVersions: number[]; calls: UsageCall[]; totals: UsageTotals };

/** Defaults applied to new sessions, captured from the last picker change. */
/** The model and effort last chosen on one provider. */
export type ProviderChoice = { model?: string; reasoningEffort?: string };
/** Remembered per provider: a model id means nothing to another one. */
export type SessionDefaults = Partial<Record<Provider, ProviderChoice>>;

/** Local UI preferences (non-secret). */
export type UiPrefs = {
  enterSends: boolean;
  reducedMotion: "system" | "reduce";
  transcriptPage: number;
  /** What the send key does while a turn runs: hold the prompt for the next
   *  turn, or steer it into this one (when the agent can be steered). The
   *  other is one modifier away. */
  followUp: "queue" | "steer";
  /** Whether a newer ThingMaker found at startup is offered in a popup. Absent on older saves: on. */
  updateReminder?: boolean;
  /** Save a private, readable context archive on a leader change. Absent means on. */
  autoContinuity?: boolean;
  /** Which end of a project's list receives new sessions, unless that project
   *  chose its own from its menu. Absent means the top. */
  newSessionsAtTop?: boolean;
};

/**
 * One session's visible conversation, saved as immutable Markdown in
 * ThingMaker's private data directory when its work moved to another leader.
 * `parent` is the archive that session was itself handed, when it was a
 * continuation: a line of hand-offs is read link by link, never copied.
 */
export type ContinuityArchive = { id: string; path: string; bytes: number; createdAtUnixMs: number; chars?: number; provider?: Provider; parent?: string | null };
/** Character offsets count Unicode code points, matching the team reader. */
export type ContinuityPage = { archive: ContinuityArchive; text: string; nextOffset: number | null; totalChars: number };

/** A newer ThingMaker release than the running one (REL-03). */
export type AvailableUpdate = { version: string; notes?: string; publishedAtUnixMs?: number };
export type UpdateCheck = { current: string; available?: AvailableUpdate };
export type UpdateProgress = { downloaded: number; total?: number };

export type DiffResponse = { report: DiffReport; baseline?: BaselineRecord; isGitRepository: boolean };

// ---------------------------------------------------------------------------
// Desktop preferences (UX-10, ARCH-02)
// ---------------------------------------------------------------------------

export type CloseBehavior = "ask" | "tray" | "quit";

export type NotificationSettings = {
  /** Master switch; OS permission is requested contextually when first needed. */
  enabled: boolean;
  notifyCompleted: boolean;
  notifyFailed: boolean;
  notifyNeedsInput: boolean;
  /** Local time "HH:MM"; when start == end quiet hours are off. Wraps midnight. */
  quietHoursStart: string;
  quietHoursEnd: string;
  mutedWorkspaceIds: string[];
  closeBehavior: CloseBehavior;
  /** Big Thing defaults for a new goal; a goal keeps the ceiling it was made with. */
  odysseyMaxContinuations: number;
  odysseyTokenBudget?: number;
  /** The model a Claude orchestrator runs on, by the adapter's own selection
   *  id, and the effort it runs at. Absent means the built-in preference. */
  claudeOrchestratorModel?: string;
  claudeOrchestratorEffort?: string;
  /** Model for reply suggestions; absent or empty disables them. */
  replySuggestionModel?: string;
  /** Missing means Claude, for settings saved before provider selection. */
  replySuggestionProvider?: Provider;
  /** Independent of reply suggestions. Empty/unset means no dictation cleanup. */
  voiceCleanupModel?: string;
  voiceCleanupProvider?: Provider;
  voiceInputDevice?: string;
  /** Hold off idle sleep while sessions, Big Things or team jobs work. */
  keepAwake: boolean;
  /** ...on battery too (off by default). */
  keepAwakeOnBattery: boolean;
  /** The crew widget, a small always-on-top window outside the app. Off by default. */
  crewWidget?: CrewWidgetMode;
  /** Which corner of the screen it sits in. */
  crewWidgetCorner?: CrewWidgetCorner;
  /** A short chime when a session comes to need you or finishes its turn; follows quiet hours. On by default. */
  crewChime?: boolean;
  /** Switch to another signed-in account of the same provider when a limit is reached. Absent = off. */
  quotaFallbackEnabled?: boolean;
  quotaFallbackMode?: QuotaFallbackMode;
};

/** An account pool that is cooling down after a limit, until `untilUnixMs`. */
export type QuotaCooldownView = {
  provider: Provider;
  accountId: string;
  pool: string;
  poolLabel: string;
  untilUnixMs: number;
  reason: string;
  source: "reactive" | "preventive";
};

export type CrewWidgetMode = "always" | "needs" | "off";
export type CrewWidgetCorner = "top_right" | "bottom_right" | "top_left" | "bottom_left";

/** What renaming a project's folder updated besides the folder itself. */
export type RenameReport = {
  workspace: WorkspaceRecord;
  oldRoot: string;
  newRoot: string;
  claudeTranscriptsMoved: number;
  configEntriesUpdated: number;
  gitWorktreesRepaired: boolean;
  /** What could not be updated, in words. */
  problems: string[];
};

/** What Wipe All removed from this computer. */
export type WipeReport = {
  claudeSessions: number;
  codexSessions: number;
  filesRemoved: number;
  historyLinesRemoved: number;
  /** Codex threads Codex itself confirmed deleting. */
  codexDeletedByCodex: number;
  /** What could not be removed, in words. */
  problems: string[];
};

/** A provider program's version and how it is kept current. */
export type ProviderVersion = {
  provider: Provider;
  installed?: string;
  /** The newest release, where it can be asked without updating. */
  latest?: string;
  updateAvailable: boolean;
  /** The release ThingMaker was last checked against, where it keeps one. */
  tested?: string;
  /** ThingMaker can run the update itself (with the provider's own tooling). */
  canUpdate: boolean;
  /** How it updates, in words. */
  how: string;
  problem?: string;
};
export type ProviderUpdateResult = { output: string; version: ProviderVersion };

/** What the keep-awake poller last decided. */
export type KeepAwakeStatus = {
  holding: boolean;
  work: { sessions: number; goals: number; jobs: number };
  onBattery: boolean | null;
  reason: string;
};

/** One model the Claude adapter offers, as the picker lists it. */
export type ClaudeModelChoice = { value: string; name: string; description?: string; needsCredits: boolean };

/**
 * What a Claude session runs on when nothing overrides it
 * (docs/plans/odyssey-second-orchestrator.md §12.9).
 *
 * `fable` is Fable's selection id as claude-agent-acp 0.89 lists it (0.84
 * called it `claude-fable-5-1`; the session actor selects whichever the
 * installed adapter offers). Where it cannot be selected the session lands on
 * the fallback, the adapter's current Opus.
 */
export const CLAUDE_ORCHESTRATOR_MODEL = "fable";
/** Where an orchestrator lands when the preferred model cannot be selected. */
export const CLAUDE_ORCHESTRATOR_FALLBACK = "opus";
export const CLAUDE_ORCHESTRATOR_EFFORT = "high";
/** Subagents raised by a Claude orchestrator. Never Fable: see above. */
export const CLAUDE_SUBAGENT_MODEL = "opus";

/** The agent definition a Claude orchestrator raises its delegates with. Its
 *  `model:` field is the only place a Claude subagent's model can be pinned. */
export const ODYSSEY_DELEGATE = "big-thing-delegate";

/** What a provider's sign-in program printed, streamed as it runs. */
export type LoginEvent =
  | { type: "started"; pid: number | null }
  | { type: "line"; stream: "stdout" | "stderr"; text: string }
  | { type: "url"; url: string }
  | { type: "exited"; status: number | null; success: boolean; cancelled: boolean; timedOut: boolean };

export type LocalSessionSetup = { model: string; resources?: MemberResourceSelection | null };
export type OpenResponse = { localSetup?: LocalSessionSetup; handle: SessionHandle; desktopSessionId: string; snapshot: Snapshot };

/** A locally connected device whose screen can be previewed read-only. */
export type ScreenDevice = { id: string; name: string; platform: "android" | "ios" };
export type WebFrame = {
  storeUrl?: string | null; chrome?: "connected" | "disconnected"; pairingCode?: string; relayAddress?: string;
  lentTabs?: {key:string; title:string; url:string}[];
  enabled: boolean; activity: string; revision: number; navigation: number; url: string; image: string | null;
  choices: { label: string; value: string; selected: boolean }[];
  /** The page's size in CSS pixels; clicks map onto it. */
  width?: number; height?: number;
  /** Where what scrolls in the middle of the page (a dialog, or the page) is: offset, full height and visible height. */
  scroll?: { top: number; height: number; view: number };
  /** Saved sign-ins: where they can be imported from, and how many sites have one. */
  signIns?: { available: boolean; sources: { id: string; label: string }[]; sites: number; imported?: number };
};
export type WebAction =
  | { kind: "enable" | "frame" | "close" | "pair" | "unshare" | "listBrowse" | "signIns" | "forgetSignIns" }
  | { kind: "viewport"; width: number; height: number }
  | { kind: "scrollTo"; navigation: number; fraction: number }
  | { kind: "importSignIns"; source: string; sites: string }
  | { kind: "attachBrowse"; key:string; url:string }
  | { kind: "search"; query: string }
  | { kind: "open"; url: string }
  | { kind: "click"; revision: number; navigation: number; x: number; y: number }
  | { kind: "scroll"; revision: number; navigation: number; x: number; y: number; dy: number }
  | { kind: "key"; revision: number; navigation: number; key: string }
  | { kind: "select"; revision: number; navigation: number; value: string }
  | { kind: "text"; revision: number; navigation: number; text: string };
export type ScreenStreamEvent = { kind: "frame"; sequence: number; dataUrl: string } | { kind: "error"; message: string };
/** A tool that live Android video needs. */
export type ScreenTool = "adb" | "scrcpy" | "ffmpeg";
/** What to do by hand when the app cannot install the tools itself. */
export type ScreenToolsManual = { kind: "homebrew"; url: string } | { kind: "winget"; url: string } | { kind: "command"; command: string };
/** Tools that live Android video needs, and whether the app can install them:
 * `plan` holds the exact commands an install runs, shown before it does. */
export type ScreenTools = { missing: ScreenTool[]; canInstall: boolean; manager: "winget" | "homebrew" | null; plan: string[]; manual: ScreenToolsManual | null };
/** Why an install did not leave every tool in place. */
export type ScreenToolsProblem =
  | { kind: "planChanged" | "busy" | "unavailable" | "cancelled" | "stillMissing" }
  | { kind: "timedOut" | "couldNotStart"; command: string }
  | { kind: "failed"; command: string; output: string };
export type ScreenToolsInstall = { tools: ScreenTools; problem: ScreenToolsProblem | null };

/** Command names exposed by the Tauri host. */
export const COMMANDS = {
  screenDevices: "screen_devices",
  webControl: "web_control",
  webBrowserOpen: "web_browser_open",
  screenCapture: "screen_capture",
  screenStreamStart: "screen_stream_start",
  screenStreamStop: "screen_stream_stop",
  screenStreamAck: "screen_stream_ack",
  screenStreamHeartbeat: "screen_stream_heartbeat",
  executionProfiles: "execution_profiles",
  workspaceInspect: "workspace_inspect",
  workspaceTrust: "workspace_trust",
  workspaceList: "workspace_list",
  sessionOpen: "session_open",
  sessionSubscribe: "session_subscribe",
  sessionSnapshot: "session_snapshot",
  sessionBackgroundOutput: "session_background_output",
  sessionBackgroundStop: "session_background_stop",
  sessionSubmit: "session_submit",
  sessionSteer: "session_steer",
  sessionEnqueue: "session_enqueue",
  sessionQueue: "session_queue",
  screenToolsStatus: "screen_tools_status",
  screenToolsInstall: "screen_tools_install",
  screenToolsCancel: "screen_tools_cancel",
  keepAwakeStatus: "keep_awake_status",
  providerVersions: "provider_versions",
  providerUpdate: "provider_update",
  providerInstall: "provider_install",
  appUpdateCheck: "app_update_check",
  appUpdateInstall: "app_update_install",
  keepAwakeRefresh: "keep_awake_refresh",
  quotaCooldownsGet: "quota_cooldowns_get",
  quotaCooldownsReset: "quota_cooldowns_reset",
  sessionCancel: "session_cancel",
  sessionSetConfigOption: "session_set_config_option",
  sessionStop: "session_stop",
  continuitySave: "continuity_save",
  continuityAttach: "continuity_attach",
  continuityRead: "continuity_read",
  sessionListOpen: "session_list_open",
  crewPublish: "crew_publish",
  crewSummary: "crew_summary",
  crewOpen: "crew_open",
  crewWidgetFit: "crew_widget_fit",
  crewWidgetReset: "crew_widget_reset",
  sessionArchive: "session_archive",
  sessionPin: "session_pin",
  sessionRename: "session_rename",
  sessionNest: "session_nest",
  sessionNestedReports: "session_nested_reports",
  sessionReporting: "session_reporting",
  sessionSetReporting: "session_set_reporting",
  mcpOverview: "mcp_overview",
  memberResources: "member_resources_catalog",
  importedSkillsSetup: "imported_skills_setup",
  mcpCatalog: "mcp_catalog",
  mcpParse: "mcp_parse",
  mcpInstall: "mcp_install",
  mcpRemove: "mcp_remove",
  mcpTest: "mcp_test",
  ultraReviewList: "ultra_review_list",
  ultraReviewStart: "ultra_review_start",
  ultraReviewCancel: "ultra_review_cancel",
  ultraReviewResume: "ultra_review_resume",
  ultraReviewNote: "ultra_review_note",
  ultraReviewDecide: "ultra_review_decide",
  ultraReviewDelete: "ultra_review_delete",
  ultraReviewPullRequests: "ultra_review_pull_requests",
  localStatus: "local_status",
  localStart: "local_start",
  localPull: "local_pull",
  localPullCancel: "local_pull_cancel",
  localDelete: "local_delete",
  localAllowLoopback: "local_allow_loopback",
  localSetWindow: "local_set_window",
  localImagesStatus: "local_images_status",
  localImagesInstall: "local_images_install",
  localImagesInstallCancel: "local_images_install_cancel",
  localImagesPull: "local_images_pull",
  localImagesPullCancel: "local_images_pull_cancel",
  localImagesDelete: "local_images_delete",
  localImagesTry: "local_images_try",
  accountsList: "accounts_list",
  accountAdd: "account_add",
  accountRename: "account_rename",
  accountRemove: "account_remove",
  accountSetActive: "account_set_active",
  ultraReviewMarkdown: "ultra_review_markdown",
  ultraReviewPost: "ultra_review_post",
  ultraReviewTrackRecord: "ultra_review_track_record",
  bigthingStart: "bigthing_start",
  bigthingPause: "bigthing_pause",
  bigthingTick: "bigthing_tick",
  bigthingMove: "bigthing_move",
  bigthingVerify: "bigthing_verify",
  bigthingRunCheck: "bigthing_run_check",
  bigthingRequestPlan: "bigthing_request_plan",
  bigthingAmend: "bigthing_amend",
  bigthingDecidePlanChange: "bigthing_decide_plan_change",
  bigthingAnswer: "bigthing_answer",
  bigthingDecideApproval: "bigthing_decide_approval",
  bigthingRuntime: "bigthing_runtime",
  bigthingBriefing: "bigthing_briefing",
  bigthingCommits: "bigthing_commits",
  bigthingRollback: "bigthing_rollback",
  bigthingMerge: "bigthing_merge",
  memoryList: "memory_list",
  memoryWrite: "memory_write",
  memoryDelete: "memory_delete",
  odysseyReadPlan: "odyssey_read_plan",
  odysseyAdoptPlan: "odyssey_adopt_plan",
  odysseyForSession: "odyssey_for_session",
  odysseyRepoint: "odyssey_repoint",
  odysseyClaudePreflight: "odyssey_claude_preflight",
  odysseyInstallDelegate: "odyssey_install_delegate",
  odysseyView: "odyssey_view",
  odysseyList: "odyssey_list",
  odysseyCreate: "odyssey_create",
  odysseyEditGoal: "odyssey_edit_goal",
  odysseyDelete: "odyssey_delete",
  odysseyAddMilestone: "odyssey_add_milestone",
  odysseyEditMilestone: "odyssey_edit_milestone",
  odysseyReorderMilestones: "odyssey_reorder_milestones",
  odysseyDeleteMilestone: "odyssey_delete_milestone",
  odysseySetState: "odyssey_set_state",
  odysseyRecordContinuation: "odyssey_record_continuation",
  odysseySetMilestoneState: "odyssey_set_milestone_state",
  odysseyRecordReport: "odyssey_record_report",
  odysseyRecordCheck: "odyssey_record_check",
  odysseyRunCheck: "odyssey_run_check",
  odysseyInstallSkill: "odyssey_install_skill",
  odysseySetPlan: "odyssey_set_plan",
  odysseyPlanDocument: "odyssey_plan_document",
  odysseyInspectRefs: "odyssey_inspect_refs",
  odysseyAmendAdd: "odyssey_amend_add",
  odysseyAmendList: "odyssey_amend_list",
  odysseyAmendDocument: "odyssey_amend_document",
  odysseyAmendSetState: "odyssey_amend_set_state",
  odysseyAmendMarkTold: "odyssey_amend_mark_told",
  odysseyJournalAppend: "odyssey_journal_append",
  odysseyAddStep: "odyssey_add_step",
  odysseySetStepState: "odyssey_set_step_state",
  odysseyDeleteStep: "odyssey_delete_step",
  odysseyEditStep: "odyssey_edit_step",
  odysseyAssignStep: "odyssey_assign_step",
  odysseyReorderSteps: "odyssey_reorder_steps",
  odysseyPlanChangeAdd: "odyssey_plan_change_add",
  odysseyPlanChangeList: "odyssey_plan_change_list",
  odysseyPlanChangeDecide: "odyssey_plan_change_decide",
  odysseyQuestionAdd: "odyssey_question_add",
  odysseyQuestionList: "odyssey_question_list",
  odysseyQuestionSettle: "odyssey_question_settle",
  odysseyCheckpoint: "odyssey_checkpoint",
  odysseyUsageSampleAdd: "odyssey_usage_sample_add",
  odysseySpendModel: "odyssey_spend_model",
  odysseyWorkspaceNotes: "odyssey_workspace_notes",
  sessionRecords: "session_records",
  openExternal: "open_external",
  artifactViewShow: "artifact_view_show",
  artifactViewBounds: "artifact_view_bounds",
  artifactViewHide: "artifact_view_hide",
  providersStatus: "providers_status",
  providerSetLocation: "provider_set_location",
  providerLoginStart: "provider_login_start",
  providerLoginTerminal: "provider_login_terminal",
  providerLoginCancel: "provider_login_cancel",
  providerModels: "provider_models",
  providerQuota: "provider_quota",
  providerAccountQuota: "provider_account_quota",
  providerLogout: "provider_logout",
  delegationComboGet: "delegation_combo_get",
  delegationComboSet: "delegation_combo_set",
  delegationDefaultComboGet: "delegation_default_combo_get",
  delegationDefaultComboSet: "delegation_default_combo_set",
  delegationChat: "delegation_chat",
  delegationJobs: "delegation_jobs",
  delegationJobCancel: "delegation_job_cancel",
  delegationQuota: "delegation_quota",
  delegationJobRetry: "delegation_job_retry",
  interruptedJobs: "interrupted_jobs",
  interruptedJobsRelaunch: "interrupted_jobs_relaunch",
  interruptedJobsDiscard: "interrupted_jobs_discard",
  delegationJobQuotaTargets: "delegation_job_quota_targets",
  sessionQuotaTargets: "session_quota_targets",
  delegationJobQuotaResolve: "delegation_job_quota_resolve",
  delegationRetryPolicyGet: "delegation_retry_policy_get",
  delegationRetryPolicySet: "delegation_retry_policy_set",
  delegationWaitOutLimits: "delegation_wait_out_limits",
  workspacePick: "workspace_pick",
  revealInFinder: "reveal_in_finder",
  openInTerminal: "open_in_terminal",
  replySuggest: "reply_suggest",
  voiceStatus: "voice_status",
  voicePermission: "voice_permission",
  voiceRemove: "voice_remove",
  voiceDownload: "voice_download",
  voiceCancelDownload: "voice_cancel_download",
  voiceDevices: "voice_devices",
  voiceStart: "voice_start",
  voiceStop: "voice_stop",
  voiceCleanup: "voice_cleanup",
  revealPath: "reveal_path",
  quickLook: "quick_look",
  settingsGet: "settings_get",
  settingsSet: "settings_set",
  appHideToTray: "app_hide_to_tray",
  appQuit: "app_quit",
  appQuitDismissed: "app_quit_dismissed",
  confirmDialog: "confirm_dialog",
  appActivity: "app_activity",
  workspaceListDir: "workspace_list_dir",
  fileRead: "file_read",
  fileWriteChecked: "file_write_checked",
  reviewCaptureBaseline: "review_capture_baseline",
  reviewBaselines: "review_baselines",
  reviewDiff: "review_diff",
  gitInfo: "git_info",
  gitStage: "git_stage",
  gitUnstage: "git_unstage",
  gitRevertFile: "git_revert_file",
  gitApplyHunk: "git_apply_hunk",
  gitCommit: "git_commit",
  gitPush: "git_push",
  reviewFileVersions: "review_file_versions",
  worktreeList: "worktree_list",
  worktreeCreate: "worktree_create",
  worktreeRemovePreview: "worktree_remove_preview",
  worktreeRemove: "worktree_remove",
  worktreePin: "worktree_pin",
  openInEditor: "open_in_editor",
  sessionHistory: "session_history",
  sessionTokenUsage: "session_token_usage",
  outboxList: "outbox_list",
  outboxResolve: "outbox_resolve",
  terminalOpen: "terminal_open",
  terminalList: "terminal_list",
  terminalSubscribe: "terminal_subscribe",
  terminalWrite: "terminal_write",
  terminalResize: "terminal_resize",
  terminalClose: "terminal_close",
  terminalExport: "terminal_export",
  saveTextFile: "save_text_file",
  contextSources: "context_sources_for_workspace",
  configReadFile: "config_read_file",
  configWriteFile: "config_write_file",
  skillCreate: "skill_create",
  skillImportPick: "skill_import_pick",
  skillImportFromPaths: "skill_import_from_paths",
  skillImportAnnotate: "skill_import_annotate",
  skillImportApply: "skill_import_apply",
  skillImportDiscard: "skill_import_discard",
  skillRemove: "skill_remove",
  runtimeEnvList: "runtime_env_list",
  runtimeEnvSet: "runtime_env_set",
  runtimeEnvRemove: "runtime_env_remove",
  workspaceImage: "workspace_image",
  generatedImage: "generated_image",
  localImage: "local_image",
  workspaceRemove: "workspace_remove",
  workspaceWipeSessions: "workspace_wipe_sessions",
  quickChatList: "quick_chat_list",
  quickChatCreate: "quick_chat_create",
  quickChatSetTemporary: "quick_chat_set_temporary",
  quickChatDelete: "quick_chat_delete",
  workspaceRenameFolder: "workspace_rename_folder",
  attachmentPick: "attachment_pick",
  attachmentAddPaths: "attachment_add_paths",
  attachmentAddBytes: "attachment_add_bytes",
  attachmentPreview: "attachment_preview",
  workspaceSearchFiles: "workspace_search_files",
  artifactsRefresh: "artifacts_refresh",
  artifactsList: "artifacts_list",
  artifactRead: "artifact_read",
  artifactsExportPreview: "artifacts_export_preview",
  artifactsExport: "artifacts_export",
  supportBundlePreview: "support_bundle_preview",
  storageInspect: "storage_inspect",
  cleanupPreview: "cleanup_preview",
  cleanupRun: "cleanup_run",
  prefGet: "pref_get",
  prefSet: "pref_set",
  remoteStatus: "remote_status",
  remoteSetEnabled: "remote_set_enabled",
  remotePairStart: "remote_pair_start",
  remotePairCancel: "remote_pair_cancel",
  remoteDeviceRevoke: "remote_device_revoke",
  remoteSetConnection: "remote_set_connection",
  remoteClearAccess: "remote_clear_access",
  remotePickApk: "remote_pick_apk",
  remoteSendApk: "remote_send_apk",
  /** Phone only: the original of a picture it was sent as a thumbnail. */
  remoteImage: "remote_image",
  /** Team catalogs. None of these is reachable from the phone. */
  catalogSources: "catalog_sources",
  catalogSourceAdd: "catalog_source_add",
  catalogSourceRemove: "catalog_source_remove",
  catalogRefresh: "catalog_refresh",
  catalogTokenSet: "catalog_token_set",
  catalogItems: "catalog_items",
  catalogSkillRead: "catalog_skill_read",
  catalogSkillInstall: "catalog_skill_install",
} as const;

export type CommandName = (typeof COMMANDS)[keyof typeof COMMANDS];



/** One message between two agents of a session. */
export interface TeamChatMessage {
  id: number;
  from: string;
  to: string;
  fromName: string;
  toName: string;
  /** The sender's provider, for its mark beside the message. */
  fromProvider: Provider;
  text: string;
  replyTo: number | null;
  sentAt: number;
  delivered: boolean;
  error: string | null;
}

/**
 * Why a session's agents can send no more: `paused` after too many messages
 * in a row started work without the person writing (it resumes when they
 * do), `full` once the session's total is spent.
 */
export type TeamChatStop = "paused" | "full";

/**
 * The host's record that it wrote an agent's message into a conversation,
 * under the token that prompt carries. A prompt is shown as another agent's
 * only when its token has one of these for the session it is in.
 */
export interface TeamChatReceipt {
  token: string;
  /** The sender's address: `orchestrator`, or a job id. */
  from: string;
  fromName: string;
  fromProvider: Provider;
  sentAt: number;
}

/** A session's agent chat as the host reports it. */
export interface TeamChatView {
  /** The messages of the team this session leads; none for a worker's. */
  messages: TeamChatMessage[];
  /** The agent messages written into this session's own conversation. */
  received?: TeamChatReceipt[];
  stopped?: TeamChatStop;
  /** Messages in a row that may start work before the chat pauses. */
  unpromptedLimit: number;
  /** Messages one session's agents may exchange in all. */
  messageLimit: number;
}

/** Emitted by the host when a session's agent chat changes; the payload names the session. */
export const TEAM_CHAT_EVENT = "thingmaker://team-chat";

export interface PendingQuotaChoice {
  id: string;
  provider: Provider;
  accountId: string;
  pool: "default" | "gemini" | "3p";
  resetsAtUnixMs: number | null;
  reason: string;
}

export type QuotaFallbackMode = "off" | "ask" | "auto";

export type QuotaChoiceScope = "job" | "account";

export type QuotaChoice =
  | { kind: "switch"; provider: Provider; accountId: string; model: string; effort?: string | null; scope: QuotaChoiceScope }
  | { kind: "wait_for_reset" }
  | { kind: "cancel" };

/** A team job whose worker was cut short: ThingMaker or its session closed. */
export interface InterruptedJob {
  id: string;
  /** The name its coordinator knew it by. */
  jobId: string;
  worker: string;
  provider: Provider;
  task: string;
  startedAtUnixMs: number;
  workspaceId: string;
  agentSessionId: string;
  title: string | null;
}

export interface RelaunchedJob {
  id: string;
  earlierJobId: string;
  job?: JobView;
  error?: string;
}

export interface JobQuotaChoiceRequest {
  handle: SessionHandle;
  jobId: string;
  choiceId: string;
}

export interface JobQuotaResolveRequest extends JobQuotaChoiceRequest {
  choice: QuotaChoice;
}

export interface QuotaTargetView {
  provider: Provider;
  accountId: string;
  label: string;
  usedPercent: number | null;
  resetsAtUnixMs: number | null;
  suggestedModel: string | null;
  models: QuotaTargetModelView[];
  disabledReason: string | null;
}

export interface QuotaTargetModelView extends ProviderModel {
  usedPercent: number | null;
  resetsAtUnixMs: number | null;
  disabledReason: string | null;
}
