/**
 * Typed client for the narrow Tauri command surface (spec section 20.1).
 *
 * Every call resolves with a typed result or rejects with a `DesktopError`.
 * There is no generic invoke passthrough: the renderer can only call the
 * commands enumerated in `@thingmaker/contracts`.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import {
  COMMANDS,
  type BackgroundOutput,
  type ContinuityArchive,
  type ContinuityPage,
  type EnqueueOutcome,
  type KeepAwakeStatus,
  type QuotaCooldownView,
  type ProviderUpdateResult,
  type ProviderVersion,
  type QueueOp,
  type QueueReply,
  type QueueRestore,
  isDesktopError,
  type Combo,
  type UltraReview,
  type UrDecision,
  type UrPullRequest,
  type LocalPullEvent,
  type LocalImagesInstallEvent,
  type LocalImagesPullEvent,
  type LocalImagesStatus,
  type LocalImagesTry,
  type LocalImageProgress,
  type AccountView,
  type LocalStatus,
  type UrSeatRecord,
  type UrStartRequest,
  type NestedReport,
  type JobView,
  type InterruptedJob,
  type RelaunchedJob,
  type JobQuotaChoiceRequest,
  type JobQuotaResolveRequest,
  type QuotaTargetView,
  type TeamChatView,
  type JobRetryPolicy,
  type AttachmentPreview,
  type GoalEdit,
  type MilestoneEdit,
  type MilestoneRecord,
  type NewOdyssey,
  type OdysseyRecord,
  type CheckSource,
  type JournalKind,
  type MilestoneState,
  type OdysseyJournalEntry,
  type OdysseyState,
  type OdysseyStep,
  type NewQuestion,
  type PlanChangeRecord,
  type PlanChangeState,
  type QuestionRecord,
  type QuestionState,
  type StepEdit,
  type UpdateCheck,
  type UpdateProgress,
  type ApprovalDecision,
  type OdysseyView,
  type AdoptedPlan,
  type AmendmentRecord,
  type AmendmentRef,
  type AmendmentState,
  type NewAmendment,
  type RunCheckResponse,
  type SkillInstall,
  type BigThingRuntime,
  type BigThingMoveTarget,
  type RunCommit,
  type MergeOutcome,
  type MemoryEntry,
  type MemoryWrite,
  type McpCatalogEntry,
  type McpInstallOutcome,
  type McpOverview,
  type MemberResourceCatalog,
  type CatalogItem,
  type CatalogSkillPreview,
  type CatalogStatus,
  type MemberResourceSelection,
  type ImportedSkillsProvider,
  type ImportedSkillsStatus,
  type McpProbe,
  type McpScope,
  type McpServerSpec,
  type StepState,
  type BaselineRecord,
  type CommitOutcome,
  type DiffResponse,
  type EditorProfile,
  type ApkOffer,
  type RemotePairing,
  type ConnectionMode,
  type RemoteStatus,
  type EventEnvelope as EventEnvelopeType,
  type FileVersions,
  type OpenSessionEntry,
  type OutboxEntry,
  type AppliedSkill,
  type RemovedSkill,
  type RuntimeEnvInfo,
  type ClaudeAccountStatus,
  type WipeReport,
  type RenameReport,
  type WorkspaceImage,
  type ImportPlan,
  type ArtifactContent,
  type ArtifactRecord,
  type ArtifactsRefreshOutcome,
  type AttachmentSnapshot,
  type CleanupCandidate,
  type ConfigFile,
  type ConfigTarget,
  type ConfigWriteOutcome,
  type ContextSources,
  type ExportOutcome,
  type FileSearchResult,
  type Mention,
  type SkillScope,
  type StorageReport,
  type TranscriptUsage,
  type TerminalEvent,
  type TerminalInfo,
  type TerminalOpened,
  type RepositoryInfo,
  type WorktreeCreated,
  type WorktreeRemovePreview,
  type WorktreeView,
  type DiffScope,
  type DirEntry,
  type FileRead,
  type WriteOutcome,
  type NotificationSettings,
  type DesktopError,
  type EventEnvelope,
  type ExitInfo,
  type OpenResponse,
  type ProfileInfo,
  type SessionHandle,
  type SessionRecord,
  type Snapshot,
  type SteerOutcome,
  type SubmissionOutcome,
  type TrustState,
  type WorkspaceInspection,
  type WorkspaceRecord,
  type NewUsageSample,
  type OdysseyCheckpoint,
  type SpendModel,
  type UsageSampleRecord,
  type WorkspaceNotes,
  type LoginEvent,
  type Provider,
  type ProviderInfo,
  type ProviderLocation,
  type ProviderModel,
  type QuotaSnapshot,
  type CrewDigest,
} from "@thingmaker/contracts";
import { t } from "./i18n";

function toDesktopError(error: unknown): DesktopError {
  if (isDesktopError(error)) return error;
  const message = error instanceof Error ? error.message : typeof error === "string" ? error : t("Unknown error");
  return { code: "IO", message, retry: "user_action" };
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw toDesktopError(error);
  }
}

export type OpenRequest = {
  forkSource?: { workspaceId: string; agentSessionId: string };
  resources?: MemberResourceSelection;
  workspaceId: string;
  mode: { mode: "new" } | { mode: "resume"; session_id: string } | { mode: "fork"; session_id: string };
  /** Which provider to launch. On a resume the session's own record wins. */
  provider?: Provider;
  /** Pin this session to an account without changing the provider's active account. */
  accountId?: string;
  fixedAccount?: boolean;
  model?: string;
  reasoningEffort?: string;
  /** The team the session starts with; absent keeps its own, or the default. */
  combo?: Combo;
  /** The main session's handle, for a side session of it. */
  sideOf?: string;
  /** For a fork: the agent's message the copy ends at; absent copies it all. */
  forkAt?: string;
};

/** Events per history reply; see `api.sessionHistory`. */
const HISTORY_PAGE = 500;

export const api = {
  webBrowserOpen: () => call<SessionHandle>(COMMANDS.webBrowserOpen),
  webControl: (handle: SessionHandle, action: import("@thingmaker/contracts").WebAction) =>
    call<import("@thingmaker/contracts").WebFrame>(COMMANDS.webControl, { handle, action }),
  voiceStatus: () => call<boolean>(COMMANDS.voiceStatus),
  voicePermission: () => call<void>(COMMANDS.voicePermission),
  voiceDownload: (onProgress: (event: import("./voice").VoiceDownload) => void) => {
    const channel = new Channel<import("./voice").VoiceDownload>(); channel.onmessage = onProgress;
    return call<void>(COMMANDS.voiceDownload, { channel });
  },
  voiceRemove: () => call<void>(COMMANDS.voiceRemove),
  voiceCancelDownload: () => call<void>(COMMANDS.voiceCancelDownload),
  voiceDevices: () => call<{ id: string; name: string }[]>(COMMANDS.voiceDevices),
  voiceStart: (id: string, onEvent: (event: import("./voice").VoiceEvent) => void) => {
    const channel = new Channel<import("./voice").VoiceEvent>(); channel.onmessage = onEvent;
    return call<void>(COMMANDS.voiceStart, { id, channel });
  },
  voiceStop: (id: string, cancel = false) => call<void>(COMMANDS.voiceStop, { id, cancel }),
  voiceCleanup: (text: string, localOnly = false) => call<string>(COMMANDS.voiceCleanup, { text, localOnly }),
  screenDevices: () => call<import("@thingmaker/contracts").ScreenDevice[]>(COMMANDS.screenDevices),
  screenCapture: (device: import("@thingmaker/contracts").ScreenDevice) => call<string>(COMMANDS.screenCapture, { device }),
  screenStreamStart: (device: import("@thingmaker/contracts").ScreenDevice, onEvent: (event: import("@thingmaker/contracts").ScreenStreamEvent) => void) => {
    const channel = new Channel<import("@thingmaker/contracts").ScreenStreamEvent>();
    channel.onmessage = onEvent;
    return call<string>(COMMANDS.screenStreamStart, { device, onEvent: channel });
  },
  screenStreamStop: (id: string) => call<void>(COMMANDS.screenStreamStop, { id }),
  screenStreamAck: (id: string, sequence: number) => call<void>(COMMANDS.screenStreamAck, { id, sequence }),
  screenStreamHeartbeat: (id: string) => call<void>(COMMANDS.screenStreamHeartbeat, { id }),
  executionProfiles: () => call<ProfileInfo[]>(COMMANDS.executionProfiles),
  screenToolsStatus: () => call<import("@thingmaker/contracts").ScreenTools>(COMMANDS.screenToolsStatus),
  screenToolsInstall: (plan: string[]) => call<import("@thingmaker/contracts").ScreenToolsInstall>(COMMANDS.screenToolsInstall, { plan }),
  screenToolsCancel: () => call<void>(COMMANDS.screenToolsCancel),
  workspaceInspect: (path: string) => call<WorkspaceInspection>(COMMANDS.workspaceInspect, { path }),
  workspaceTrust: (workspaceId: string, state: TrustState, trustDigest: string) =>
    call<WorkspaceInspection>(COMMANDS.workspaceTrust, { request: { workspaceId, state, trustDigest } }),
  workspaceList: () => call<WorkspaceRecord[]>(COMMANDS.workspaceList),
  sessionOpen: (request: OpenRequest) => call<OpenResponse>(COMMANDS.sessionOpen, { request }),
  sessionSubscribe: (handle: SessionHandle, onEvent: (event: EventEnvelope) => void) => {
    const channel = new Channel<EventEnvelope>();
    channel.onmessage = onEvent;
    return call<void>(COMMANDS.sessionSubscribe, { handle, onEvent: channel });
  },
  sessionSnapshot: (handle: SessionHandle) => call<Snapshot>(COMMANDS.sessionSnapshot, { handle }),
  sessionBackgroundStop: (handle: SessionHandle, taskId: string) => call<void>(COMMANDS.sessionBackgroundStop, { request: { handle, taskId } }),
  sessionBackgroundOutput: (handle: SessionHandle, taskId: string) => call<BackgroundOutput>(COMMANDS.sessionBackgroundOutput, { request: { handle, taskId } }),
  sessionSubmit: (handle: SessionHandle, requestId: string, text: string, attachmentIds: string[] = [], mentions: Mention[] = []) =>
    call<{ requestId: string; outcome: SubmissionOutcome }>(COMMANDS.sessionSubmit, {
      request: { handle, requestId, text, attachmentIds, mentions },
    }),
  sessionSteer: (handle: SessionHandle, text: string) =>
    call<SteerOutcome>(COMMANDS.sessionSteer, { request: { handle, text } }),
  sessionEnqueue: (handle: SessionHandle, requestId: string, text: string, attachmentIds: string[], mentions: Mention[], restore: QueueRestore) =>
    call<EnqueueOutcome>(COMMANDS.sessionEnqueue, { request: { handle, requestId, text, attachmentIds, mentions, restore } }),
  sessionQueue: (handle: SessionHandle, op: QueueOp) => call<QueueReply>(COMMANDS.sessionQueue, { request: { handle, op } }),
  sessionCancel: (handle: SessionHandle) => call<void>(COMMANDS.sessionCancel, { handle }),
  sessionSetConfigOption: (handle: SessionHandle, configId: string, value: unknown) =>
    call<unknown>(COMMANDS.sessionSetConfigOption, { request: { handle, configId, value } }),
  sessionStop: (handle: SessionHandle) => call<ExitInfo>(COMMANDS.sessionStop, { handle }),
  continuitySave: (handle: SessionHandle, markdown: string) => call<ContinuityArchive>(COMMANDS.continuitySave, { handle, markdown }),
  continuityAttach: (source: SessionHandle, target: SessionHandle, archiveId: string) => call<void>(COMMANDS.continuityAttach, { source, target, archiveId }),
  continuityRead: (handle: SessionHandle, archiveId: string, offset = 0, limit = 12000) => call<ContinuityPage>(COMMANDS.continuityRead, { handle, archiveId, offset, limit }),
  sessionListOpen: () => call<OpenSessionEntry[]>(COMMANDS.sessionListOpen),
  /** The crew digest for the desktop widget and the phone (crew.rs). */
  crewPublish: (digest: CrewDigest) => call<void>(COMMANDS.crewPublish, { digest }),
  crewSummary: () => call<CrewDigest | null>(COMMANDS.crewSummary),
  /** From the crew widget: the main window opens this session. */
  crewOpen: (sessionId: string) => call<void>(COMMANDS.crewOpen, { sessionId }),
  crewWidgetFit: (height: number) => call<void>(COMMANDS.crewWidgetFit, { height }),
  /** Forgets where the widget was dragged: back to its corner. */
  crewWidgetReset: () => call<void>(COMMANDS.crewWidgetReset),
  /**
   * Retained events after `after`, fetched a page at a time: a long session's
   * whole history in one reply is tens of megabytes, more than the Android
   * app can hold while it hands the message to the page.
   */
  sessionHistory: async (handle: SessionHandle, after: string, limit = 20000) => {
    const events: EventEnvelopeType[] = [];
    let cursor = after;
    while (events.length < limit) {
      const want = Math.min(HISTORY_PAGE, limit - events.length);
      const page = await call<EventEnvelopeType[]>(COMMANDS.sessionHistory, { request: { handle, after: cursor, limit: want } });
      events.push(...page);
      const last = page.at(-1);
      if (!last || page.length < want) break;
      cursor = last.sequence;
    }
    return events;
  },
  sessionTokenUsage: (workspaceId: string, agentSessionId: string) =>
    call<TranscriptUsage>(COMMANDS.sessionTokenUsage, { request: { workspaceId, agentSessionId } }),
  outboxList: (workspaceId: string) => call<OutboxEntry[]>(COMMANDS.outboxList, { workspaceId }),
  outboxResolve: (requestId: string, reason: string) => call<void>(COMMANDS.outboxResolve, { request: { requestId, reason } }),
  terminalOpen: (workspaceId: string, cols: number, rows: number) => call<TerminalOpened>(COMMANDS.terminalOpen, { request: { workspaceId, cols, rows } }),
  terminalList: () => call<{ info: TerminalInfo; workspaceId: string | null }[]>(COMMANDS.terminalList),
  terminalSubscribe: (id: string, onEvent: (event: TerminalEvent) => void) => {
    const channel = new Channel<TerminalEvent>();
    channel.onmessage = onEvent;
    return call<void>(COMMANDS.terminalSubscribe, { id, onEvent: channel });
  },
  terminalWrite: (id: string, text: string) => call<void>(COMMANDS.terminalWrite, { request: { id, text } }),
  terminalResize: (id: string, cols: number, rows: number) => call<void>(COMMANDS.terminalResize, { request: { id, cols, rows } }),
  terminalClose: (id: string) => call<void>(COMMANDS.terminalClose, { id }),
  terminalExport: (id: string) => call<string>(COMMANDS.terminalExport, { id }),
  saveTextFile: (suggestedName: string, content: string) => call<string | null>(COMMANDS.saveTextFile, { request: { suggestedName, content } }),
  contextSources: (workspaceId: string) => call<ContextSources>(COMMANDS.contextSources, { workspaceId }),
  configReadFile: (target: ConfigTarget) => call<ConfigFile>(COMMANDS.configReadFile, { target }),
  configWriteFile: (target: ConfigTarget, expectedHash: string | null, content: string) =>
    call<ConfigWriteOutcome>(COMMANDS.configWriteFile, { request: { target, expectedHash, content } }),
  skillCreate: (scope: SkillScope, workspaceId: string | null, directoryName: string) =>
    call<ConfigFile>(COMMANDS.skillCreate, { request: { scope, workspaceId, directoryName } }),
  skillImportPick: (kind: "folder" | "zip", scope: SkillScope, workspaceId: string | null) =>
    call<ImportPlan | null>(COMMANDS.skillImportPick, { request: { kind, scope, workspaceId } }),
  skillImportFromPaths: (paths: string[], scope: SkillScope, workspaceId: string | null) =>
    call<ImportPlan | null>(COMMANDS.skillImportFromPaths, { request: { paths, scope, workspaceId } }),
  skillImportAnnotate: (stagingId: string, scope: SkillScope, workspaceId: string | null) =>
    call<ImportPlan>(COMMANDS.skillImportAnnotate, { request: { stagingId, scope, workspaceId } }),
  skillImportApply: (stagingId: string, selected: string[], scope: SkillScope, workspaceId: string | null, replace: boolean) =>
    call<AppliedSkill[]>(COMMANDS.skillImportApply, { request: { stagingId, selected, scope, workspaceId, replace } }),
  skillImportDiscard: (stagingId: string) => call<void>(COMMANDS.skillImportDiscard, { stagingId }),
  skillRemove: (scope: SkillScope, workspaceId: string | null, directoryName: string, keepBackup: boolean) =>
    call<RemovedSkill>(COMMANDS.skillRemove, { request: { scope, workspaceId, directoryName, keepBackup } }),
  mcpOverview: (workspaceId: string | null) => call<McpOverview>(COMMANDS.mcpOverview, { workspaceId }),
  memberResources: (workspaceId: string | null, provider: Provider, local = false) => call<MemberResourceCatalog>(COMMANDS.memberResources, { workspaceId, provider, local }),
  /** Copies every skill the provider has into ThingMaker's imported-skills folder, or brings the copies up to date; reload the catalog afterwards. */
  importedSkillsSetup: (provider: ImportedSkillsProvider, workspaceId: string | null) => call<ImportedSkillsStatus>(COMMANDS.importedSkillsSetup, { provider, workspaceId }),
  mcpCatalog: () => call<McpCatalogEntry[]>(COMMANDS.mcpCatalog),
  mcpParse: (text: string, name?: string) => call<McpServerSpec[]>(COMMANDS.mcpParse, { request: { text, name: name ?? null } }),
  mcpInstall: (workspaceId: string | null, spec: McpServerSpec, providers: Provider[], scope: McpScope) =>
    call<McpInstallOutcome[]>(COMMANDS.mcpInstall, { request: { workspaceId, spec, providers, scope } }),
  mcpRemove: (workspaceId: string | null, provider: Provider, name: string, scope: McpScope) => call<string>(COMMANDS.mcpRemove, { request: { workspaceId, provider, name, scope } }),
  mcpTest: (workspaceId: string | null, spec: McpServerSpec) => call<McpProbe>(COMMANDS.mcpTest, { request: { workspaceId, spec } }),
  runtimeEnvList: () => call<RuntimeEnvInfo>(COMMANDS.runtimeEnvList),
  runtimeEnvSet: (name: string, value: string) => call<string[]>(COMMANDS.runtimeEnvSet, { name, value }),
  runtimeEnvRemove: (name: string) => call<string[]>(COMMANDS.runtimeEnvRemove, { name }),
  workspaceRemove: (workspaceId: string) => call<void>(COMMANDS.workspaceRemove, { workspaceId }),
  workspaceWipeSessions: (workspaceId: string) => call<WipeReport>(COMMANDS.workspaceWipeSessions, { workspaceId }),
  quickChatList: () => call<import("@thingmaker/contracts").QuickChat[]>(COMMANDS.quickChatList),
  quickChatCreate: (temporary = false) =>
    call<{ chat: import("@thingmaker/contracts").QuickChat; workspace: WorkspaceRecord }>(COMMANDS.quickChatCreate, { temporary }),
  quickChatSetTemporary: (workspaceId: string, temporary: boolean) => call<import("@thingmaker/contracts").QuickChat>(COMMANDS.quickChatSetTemporary, { workspaceId, temporary }),
  quickChatDelete: (workspaceId: string) => call<void>(COMMANDS.quickChatDelete, { workspaceId }),
  workspaceRenameFolder: (workspaceId: string, newName: string) => call<RenameReport>(COMMANDS.workspaceRenameFolder, { workspaceId, newName }),
  workspaceImage: (workspaceId: string, relative: string) => call<WorkspaceImage>(COMMANDS.workspaceImage, { workspaceId, relative }),
  generatedImage: (path: string) => call<WorkspaceImage>(COMMANDS.generatedImage, { path }),
  localImage: (path: string) => call<WorkspaceImage>(COMMANDS.localImage, { path }),
  attachmentPick: () => call<AttachmentSnapshot[]>(COMMANDS.attachmentPick),
  attachmentAddPaths: (paths: string[]) => call<AttachmentSnapshot[]>(COMMANDS.attachmentAddPaths, { request: { paths } }),
  attachmentAddBytes: (name: string, dataBase64: string) => call<AttachmentSnapshot>(COMMANDS.attachmentAddBytes, { request: { name, dataBase64 } }),
  attachmentPreview: (id: string) => call<AttachmentPreview>(COMMANDS.attachmentPreview, { request: { id } }),
  workspaceSearchFiles: (workspaceId: string, query: string, limit = 20) =>
    call<FileSearchResult>(COMMANDS.workspaceSearchFiles, { request: { workspaceId, query, limit } }),
  artifactsRefresh: (workspaceId: string, agentSessionId: string | null) =>
    call<ArtifactsRefreshOutcome>(COMMANDS.artifactsRefresh, { request: { workspaceId, agentSessionId } }),
  artifactsList: (workspaceId: string, agentSessionId: string | null) => call<ArtifactRecord[]>(COMMANDS.artifactsList, { workspaceId, agentSessionId }),
  artifactRead: (id: string) => call<ArtifactContent>(COMMANDS.artifactRead, { id }),
  artifactsExportPreview: (ids: string[]) => call<ExportOutcome>(COMMANDS.artifactsExportPreview, { request: { ids } }),
  artifactsExport: (ids: string[]) => call<ExportOutcome>(COMMANDS.artifactsExport, { request: { ids } }),
  supportBundlePreview: () => call<unknown>(COMMANDS.supportBundlePreview),
  storageInspect: () => call<StorageReport>(COMMANDS.storageInspect),
  cleanupPreview: () => call<CleanupCandidate[]>(COMMANDS.cleanupPreview),
  cleanupRun: (paths: string[]) => call<CleanupCandidate[]>(COMMANDS.cleanupRun, { request: { paths } }),
  prefGet: <T>(key: string) => call<T | null>(COMMANDS.prefGet, { key }),
  prefSet: (key: string, value: unknown) => call<void>(COMMANDS.prefSet, { key, value }),
  /** `continuedAs`: the conversation taking over from this one, which gets its unfinished team tasks. */
  sessionArchive: (workspaceId: string, agentSessionId: string, archived: boolean, provider?: Provider, continuedAs?: string) =>
    call<void>(COMMANDS.sessionArchive, { request: { workspaceId, agentSessionId, archived, provider, continuedAs } }),
  sessionPin: (workspaceId: string, agentSessionId: string, pinned: boolean, provider?: Provider) =>
    call<void>(COMMANDS.sessionPin, { request: { workspaceId, agentSessionId, pinned, provider } }),
  sessionNestedReports: (workspaceId: string, agentSessionId: string) => call<NestedReport[]>(COMMANDS.sessionNestedReports, { request: { workspaceId, agentSessionId } }),
  sessionReporting: (workspaceId: string, agentSessionId: string) => call<boolean>(COMMANDS.sessionReporting, { request: { workspaceId, agentSessionId } }),
  sessionSetReporting: (workspaceId: string, agentSessionId: string, on: boolean) => call<void>(COMMANDS.sessionSetReporting, { request: { workspaceId, agentSessionId, on } }),
  sessionNest: (workspaceId: string, agentSessionId: string, parentAgentSessionId: string | null) =>
    call<void>(COMMANDS.sessionNest, { request: { workspaceId, agentSessionId, parentAgentSessionId } }),
  sessionRename: (workspaceId: string, agentSessionId: string, title: string | null, provider?: Provider) =>
    call<void>(COMMANDS.sessionRename, { request: { workspaceId, agentSessionId, title, provider } }),

  // Big Thing's engine (ADR-010): the user's actions, handed to it.
  ultraReviewList: (host: string) => call<UltraReview[]>(COMMANDS.ultraReviewList, { host }),
  ultraReviewStart: (request: UrStartRequest) => call<UltraReview>(COMMANDS.ultraReviewStart, { request }),
  ultraReviewCancel: (id: string) => call<void>(COMMANDS.ultraReviewCancel, { id }),
  ultraReviewResume: (id: string) => call<UltraReview>(COMMANDS.ultraReviewResume, { id }),
  ultraReviewNote: (id: string, finding: string, text: string) => call<UltraReview>(COMMANDS.ultraReviewNote, { request: { id, finding, text } }),
  ultraReviewDecide: (id: string, finding: string, decision: UrDecision | null) => call<UltraReview>(COMMANDS.ultraReviewDecide, { request: { id, finding, decision } }),
  ultraReviewDelete: (id: string) => call<void>(COMMANDS.ultraReviewDelete, { id }),
  ultraReviewPullRequests: (workspaceId: string, query = "") => call<UrPullRequest[]>(COMMANDS.ultraReviewPullRequests, { workspaceId, query }),
  ultraReviewMarkdown: (id: string) => call<string>(COMMANDS.ultraReviewMarkdown, { id }),
  ultraReviewPost: (id: string) => call<void>(COMMANDS.ultraReviewPost, { id }),
  ultraReviewTrackRecord: () => call<UrSeatRecord[]>(COMMANDS.ultraReviewTrackRecord),
  bigthingStart: (goalId: string) => call<void>(COMMANDS.bigthingStart, { goalId }),
  bigthingPause: (goalId: string, reason?: string) => call<void>(COMMANDS.bigthingPause, { goalId, reason: reason ?? null }),
  bigthingTick: (goalId: string) => call<void>(COMMANDS.bigthingTick, { goalId }),
  bigthingMove: (goalId: string, target: BigThingMoveTarget) => call<void>(COMMANDS.bigthingMove, { request: { goalId, target } }),
  bigthingVerify: (goalId: string, milestoneId: string) => call<void>(COMMANDS.bigthingVerify, { request: { goalId, milestoneId } }),
  bigthingRunCheck: (goalId: string, milestoneId: string) => call<void>(COMMANDS.bigthingRunCheck, { request: { goalId, milestoneId } }),
  bigthingRequestPlan: (goalId: string) => call<void>(COMMANDS.bigthingRequestPlan, { goalId }),
  bigthingAmend: (request: NewAmendment) => call<void>(COMMANDS.bigthingAmend, { request }),
  bigthingDecidePlanChange: (goalId: string, id: string, apply: boolean, note?: string) =>
    call<void>(COMMANDS.bigthingDecidePlanChange, { request: { goalId, id, apply, note: note ?? null } }),
  bigthingAnswer: (goalId: string, id: string, answer: string | null) => call<void>(COMMANDS.bigthingAnswer, { request: { goalId, id, answer } }),
  bigthingDecideApproval: (goalId: string, id: string, decision: ApprovalDecision, comment: string | null) =>
    call<void>(COMMANDS.bigthingDecideApproval, { request: { goalId, id, decision, comment } }),
  bigthingRuntime: (goalId: string) => call<BigThingRuntime>(COMMANDS.bigthingRuntime, { goalId }),
  bigthingBriefing: (goalId: string) => call<string>(COMMANDS.bigthingBriefing, { goalId }),
  bigthingCommits: (goalId: string) => call<RunCommit[]>(COMMANDS.bigthingCommits, { goalId }),
  bigthingRollback: (goalId: string, commit: string) => call<void>(COMMANDS.bigthingRollback, { request: { goalId, commit } }),
  bigthingMerge: (goalId: string) => call<MergeOutcome>(COMMANDS.bigthingMerge, { goalId }),
  memoryList: (workspaceId: string, query?: string) => call<MemoryEntry[]>(COMMANDS.memoryList, { request: { workspaceId, query: query ?? null } }),
  memoryWrite: (workspaceId: string, entry: MemoryWrite) => call<MemoryEntry>(COMMANDS.memoryWrite, { request: { workspaceId, entry } }),
  memoryDelete: (id: string) => call<void>(COMMANDS.memoryDelete, { id }),

  odysseyReadPlan: (path: string) => call<string>(COMMANDS.odysseyReadPlan, { request: { path } }),
  odysseyAdoptPlan: (workspaceId: string, path: string) => call<AdoptedPlan>(COMMANDS.odysseyAdoptPlan, { request: { workspaceId, path } }),
  odysseyRunCheck: (workspaceId: string, milestoneId: string) => call<RunCheckResponse>(COMMANDS.odysseyRunCheck, { request: { workspaceId, milestoneId } }),
  odysseyInstallSkill: () => call<SkillInstall>(COMMANDS.odysseyInstallSkill),
  odysseySetPlan: (id: string, source: string | null, document: string | null) => call<void>(COMMANDS.odysseySetPlan, { request: { id, source, document } }),
  odysseyPlanDocument: (id: string) => call<string | null>(COMMANDS.odysseyPlanDocument, { id }),
  odysseyInspectRefs: (workspaceId: string, paths: string[]) => call<AmendmentRef[]>(COMMANDS.odysseyInspectRefs, { request: { workspaceId, paths } }),
  odysseyAmendAdd: (request: NewAmendment) => call<AmendmentRecord>(COMMANDS.odysseyAmendAdd, { request }),
  odysseyAmendList: (odysseyId: string) => call<AmendmentRecord[]>(COMMANDS.odysseyAmendList, { odysseyId }),
  odysseyAmendDocument: (id: string) => call<string | null>(COMMANDS.odysseyAmendDocument, { id }),
  odysseyAmendSetState: (id: string, state: AmendmentState) => call<void>(COMMANDS.odysseyAmendSetState, { request: { id, state } }),
  odysseyAmendMarkTold: (id: string, continuationsUsed: number) => call<void>(COMMANDS.odysseyAmendMarkTold, { request: { id, continuationsUsed } }),
  odysseyForSession: (workspaceId: string, agentSessionId: string) => call<OdysseyView | null>(COMMANDS.odysseyForSession, { request: { workspaceId, agentSessionId } }),
  odysseyRepoint: (id: string, workspaceId: string, agentSessionId: string, provider?: Provider) =>
    call<OdysseyView>(COMMANDS.odysseyRepoint, { request: { id, workspaceId, agentSessionId, provider } }),
  odysseyClaudePreflight: () => call<ClaudeAccountStatus>(COMMANDS.odysseyClaudePreflight),
  odysseyInstallDelegate: (workspaceId: string) => call<SkillInstall>(COMMANDS.odysseyInstallDelegate, { workspaceId }),
  odysseyView: (id: string) => call<OdysseyView | null>(COMMANDS.odysseyView, { id }),
  odysseyList: (workspaceId: string) => call<OdysseyRecord[]>(COMMANDS.odysseyList, { workspaceId }),
  odysseyCreate: (request: NewOdyssey) => call<OdysseyView>(COMMANDS.odysseyCreate, { request }),
  odysseyEditGoal: (id: string, edit: GoalEdit) => call<OdysseyRecord>(COMMANDS.odysseyEditGoal, { request: { id, ...edit } }),
  odysseyDelete: (id: string) => call<void>(COMMANDS.odysseyDelete, { id }),
  odysseyAddMilestone: (request: { odysseyId: string; title: string; detail?: string; checkKind?: string; checkSpec?: string | null; section?: string | null }) =>
    call<MilestoneRecord>(COMMANDS.odysseyAddMilestone, { request }),
  odysseyEditMilestone: (id: string, edit: MilestoneEdit) => call<MilestoneRecord>(COMMANDS.odysseyEditMilestone, { request: { id, ...edit } }),
  odysseyReorderMilestones: (odysseyId: string, orderedIds: string[]) =>
    call<void>(COMMANDS.odysseyReorderMilestones, { request: { odysseyId, orderedIds } }),
  odysseyDeleteMilestone: (id: string) => call<void>(COMMANDS.odysseyDeleteMilestone, { id }),
  odysseySetState: (id: string, state: OdysseyState) => call<void>(COMMANDS.odysseySetState, { request: { id, state } }),
  odysseyRecordContinuation: (id: string, tokens: number) => call<void>(COMMANDS.odysseyRecordContinuation, { request: { id, tokens } }),
  odysseySetMilestoneState: (id: string, state: MilestoneState) => call<void>(COMMANDS.odysseySetMilestoneState, { request: { id, state } }),
  odysseyRecordReport: (id: string, note: string) => call<void>(COMMANDS.odysseyRecordReport, { request: { id, note } }),
  odysseyRecordCheck: (id: string, passed: boolean, output: string, source: CheckSource) =>
    call<MilestoneRecord>(COMMANDS.odysseyRecordCheck, { request: { id, passed, output, source } }),
  odysseyJournalAppend: (request: { odysseyId: string; kind: JournalKind; milestoneId?: string | null; baselineId?: string | null; summary: string; detail?: string | null }) =>
    call<OdysseyJournalEntry>(COMMANDS.odysseyJournalAppend, { request }),
  odysseyAddStep: (milestoneId: string, title: string, detail = "", dependsOn: string[] = []) =>
    call<OdysseyStep>(COMMANDS.odysseyAddStep, { request: { milestoneId, title, detail, dependsOn } }),
  odysseyEditStep: (id: string, edit: StepEdit) => call<OdysseyStep>(COMMANDS.odysseyEditStep, { request: { id, ...edit } }),
  odysseyAssignStep: (id: string, agentName: string | null, harness: string | null, model: string | null) =>
    call<void>(COMMANDS.odysseyAssignStep, { request: { id, agentName, harness, model } }),
  odysseyReorderSteps: (milestoneId: string, orderedIds: string[]) => call<void>(COMMANDS.odysseyReorderSteps, { request: { milestoneId, orderedIds } }),
  odysseyPlanChangeAdd: (request: { odysseyId: string; ops: string; summary: string; reason?: string | null; state: PlanChangeState }) =>
    call<PlanChangeRecord>(COMMANDS.odysseyPlanChangeAdd, { request }),
  odysseyPlanChangeList: (odysseyId: string) => call<PlanChangeRecord[]>(COMMANDS.odysseyPlanChangeList, { odysseyId }),
  odysseyPlanChangeDecide: (id: string, state: PlanChangeState, note?: string | null) =>
    call<void>(COMMANDS.odysseyPlanChangeDecide, { request: { id, state, note: note ?? null } }),
  odysseyQuestionAdd: (request: NewQuestion) => call<QuestionRecord>(COMMANDS.odysseyQuestionAdd, { request }),
  odysseyQuestionList: (odysseyId: string) => call<QuestionRecord[]>(COMMANDS.odysseyQuestionList, { odysseyId }),
  odysseyQuestionSettle: (id: string, state: QuestionState, answer?: string | null) =>
    call<void>(COMMANDS.odysseyQuestionSettle, { request: { id, state, answer: answer ?? null } }),
  odysseySetStepState: (id: string, state: StepState, note?: string) => call<void>(COMMANDS.odysseySetStepState, { request: { id, state, note: note ?? null } }),
  odysseyDeleteStep: (id: string) => call<void>(COMMANDS.odysseyDeleteStep, { id }),
  odysseyCheckpoint: (workspaceId: string, odysseyId: string) => call<OdysseyCheckpoint>(COMMANDS.odysseyCheckpoint, { request: { workspaceId, odysseyId } }),
  odysseyUsageSampleAdd: (request: NewUsageSample) => call<UsageSampleRecord | null>(COMMANDS.odysseyUsageSampleAdd, { request }),
  odysseySpendModel: (odysseyId: string) => call<SpendModel>(COMMANDS.odysseySpendModel, { odysseyId }),
  odysseyWorkspaceNotes: (workspaceId: string) => call<WorkspaceNotes>(COMMANDS.odysseyWorkspaceNotes, { request: { workspaceId } }),
  sessionRecords: (workspaceId: string) => call<SessionRecord[]>(COMMANDS.sessionRecords, { workspaceId }),
  openExternal: (url: string) => call<void>(COMMANDS.openExternal, { url }),
  artifactViewShow: (url: string, bounds: { x: number; y: number; width: number; height: number; zoom?: number }) => call<void>(COMMANDS.artifactViewShow, { url, bounds }),
  artifactViewBounds: (bounds: { x: number; y: number; width: number; height: number; zoom?: number }) => call<void>(COMMANDS.artifactViewBounds, { bounds }),
  artifactViewHide: () => call<void>(COMMANDS.artifactViewHide),
  providersStatus: () => call<ProviderInfo[]>(COMMANDS.providersStatus),
  providerSetLocation: (provider: Provider, location: ProviderLocation | null) =>
    call<void>(COMMANDS.providerSetLocation, { request: { provider, location } }),
  providerLoginTerminal: (account: string) => call<TerminalInfo>(COMMANDS.providerLoginTerminal, { account }),
  providerLoginStart: (provider: Provider, onEvent: (event: LoginEvent) => void, account?: string) => {
    const channel = new Channel<LoginEvent>();
    channel.onmessage = onEvent;
    return call<{ runId: string }>(COMMANDS.providerLoginStart, { provider, onEvent: channel, account: account ?? null });
  },
  providerLoginCancel: (runId: string) => call<boolean>(COMMANDS.providerLoginCancel, { runId }),
  providerModels: (provider: Provider) => call<ProviderModel[]>(COMMANDS.providerModels, { provider }),
  localStatus: () => call<LocalStatus>(COMMANDS.localStatus),
  localStart: () => call<string>(COMMANDS.localStart),
  localPull: (name: string, onEvent: (event: LocalPullEvent) => void) => {
    const channel = new Channel<LocalPullEvent>();
    channel.onmessage = onEvent;
    return call<void>(COMMANDS.localPull, { name, onEvent: channel });
  },
  localPullCancel: (name: string) => call<boolean>(COMMANDS.localPullCancel, { name }),
  localDelete: (name: string) => call<void>(COMMANDS.localDelete, { name }),
  localAllowLoopback: () => call<boolean>(COMMANDS.localAllowLoopback),
  localSetWindow: (name: string, tokens: number) => call<void>(COMMANDS.localSetWindow, { name, tokens }),
  localImagesStatus: () => call<LocalImagesStatus>(COMMANDS.localImagesStatus),
  /** Installs the image engine, streaming its steps. Resolves when the install has started. */
  localImagesInstall: (onEvent: (event: LocalImagesInstallEvent) => void) => {
    const channel = new Channel<LocalImagesInstallEvent>();
    channel.onmessage = onEvent;
    return call<void>(COMMANDS.localImagesInstall, { onEvent: channel });
  },
  localImagesInstallCancel: () => call<boolean>(COMMANDS.localImagesInstallCancel),
  /** Downloads an image model by its id (`flux2-klein-4b`), streaming progress. Resolves when the download has started. */
  localImagesPull: (id: string, onEvent: (event: LocalImagesPullEvent) => void) => {
    const channel = new Channel<LocalImagesPullEvent>();
    channel.onmessage = onEvent;
    return call<void>(COMMANDS.localImagesPull, { id, onEvent: channel });
  },
  localImagesPullCancel: (id: string) => call<boolean>(COMMANDS.localImagesPullCancel, { id }),
  localImagesDelete: (id: string) => call<void>(COMMANDS.localImagesDelete, { id }),
  /** Makes one small test picture with an installed model, streaming its progress; resolves when it is done (tens of seconds). */
  localImagesTry: (id: string, prompt: string, onProgress: (progress: LocalImageProgress) => void = () => undefined) => {
    const channel = new Channel<LocalImageProgress>();
    channel.onmessage = onProgress;
    return call<LocalImagesTry>(COMMANDS.localImagesTry, { id, prompt, onProgress: channel });
  },
  providerVersions: (askLatest: boolean) => call<ProviderVersion[]>(COMMANDS.providerVersions, { askLatest }),
  providerUpdate: (provider: Provider) => call<ProviderUpdateResult>(COMMANDS.providerUpdate, { provider }),
  providerInstall: (provider: Provider) => call<string>(COMMANDS.providerInstall, { provider }),
  appUpdateCheck: () => call<UpdateCheck>(COMMANDS.appUpdateCheck),
  /** Resolves only if installing fails: on success the app restarts into the new version. */
  appUpdateInstall: (onProgress: (progress: UpdateProgress) => void) => {
    const channel = new Channel<UpdateProgress>();
    channel.onmessage = onProgress;
    return call<void>(COMMANDS.appUpdateInstall, { onProgress: channel });
  },
  providerQuota: (provider: Provider) => call<QuotaSnapshot | null>(COMMANDS.providerQuota, { provider }),
  providerAccountQuota: (provider: Provider, accountId: string) => call<QuotaSnapshot | null>(COMMANDS.providerAccountQuota, { provider, accountId }),
  providerLogout: (provider: Provider, account?: string) => call<void>(COMMANDS.providerLogout, { provider, account: account ?? null }),
  accountsList: (provider: Provider) => call<AccountView[]>(COMMANDS.accountsList, { provider }),
  accountAdd: (provider: Provider, label: string) => call<AccountView>(COMMANDS.accountAdd, { provider, label }),
  accountRename: (provider: Provider, id: string, label: string) => call<void>(COMMANDS.accountRename, { provider, id, label }),
  accountRemove: (provider: Provider, id: string, localOnly = false) => call<string | null>(COMMANDS.accountRemove, { provider, id, localOnly }),
  accountSetActive: (provider: Provider, id: string) => call<void>(COMMANDS.accountSetActive, { provider, id }),
  delegationComboGet: (handle: SessionHandle) => call<Combo | null>(COMMANDS.delegationComboGet, { handle }),
  delegationComboSet: (handle: SessionHandle, combo: Combo, accountId?: string) => call<Combo>(COMMANDS.delegationComboSet, { request: { handle, combo, ...(accountId ? { accountId } : {}) } }),
  delegationDefaultComboGet: () => call<Combo>(COMMANDS.delegationDefaultComboGet),
  delegationDefaultComboSet: (combo: Combo) => call<Combo>(COMMANDS.delegationDefaultComboSet, { combo }),
  delegationChat: (handle: SessionHandle) => call<TeamChatView>(COMMANDS.delegationChat, { handle }),
  delegationJobs: (handle: SessionHandle) => call<JobView[]>(COMMANDS.delegationJobs, { handle }),
  delegationJobCancel: (handle: SessionHandle, jobId: string) => call<JobView>(COMMANDS.delegationJobCancel, { request: { handle, jobId } }),
  interruptedJobs: () => call<InterruptedJob[]>(COMMANDS.interruptedJobs),
  interruptedJobsRelaunch: (handle: SessionHandle, ids: string[]) => call<RelaunchedJob[]>(COMMANDS.interruptedJobsRelaunch, { request: { handle, ids } }),
  interruptedJobsDiscard: (ids: string[]) => call<void>(COMMANDS.interruptedJobsDiscard, { ids }),
  delegationJobQuotaTargets: (request: JobQuotaChoiceRequest) => call<QuotaTargetView[]>(COMMANDS.delegationJobQuotaTargets, { request }),
  sessionQuotaTargets: (handle: SessionHandle) => call<QuotaTargetView[]>(COMMANDS.sessionQuotaTargets, { handle }),
  delegationJobQuotaResolve: (request: JobQuotaResolveRequest) => call<JobView>(COMMANDS.delegationJobQuotaResolve, { request }),
  delegationJobRetry: (handle: SessionHandle, jobId: string) => call<JobView>(COMMANDS.delegationJobRetry, { request: { handle, jobId } }),
  delegationRetryPolicyGet: () => call<JobRetryPolicy>(COMMANDS.delegationRetryPolicyGet),
  delegationRetryPolicySet: (policy: JobRetryPolicy) => call<JobRetryPolicy>(COMMANDS.delegationRetryPolicySet, { policy }),
  /** Autopilot for a session's helpers: their jobs wait out usage limits. */
  delegationWaitOutLimits: (handle: SessionHandle, on: boolean) => call<void>(COMMANDS.delegationWaitOutLimits, { request: { handle, on } }),
  workspacePick: () => call<string | null>(COMMANDS.workspacePick),
  revealInFinder: (path: string) => call<void>(COMMANDS.revealInFinder, { path }),
  openInTerminal: (path: string) => call<void>(COMMANDS.openInTerminal, { path }),
  revealPath: (path: string) => call<void>(COMMANDS.revealPath, { path }),
  quickLook: (path: string) => call<void>(COMMANDS.quickLook, { path }),
  remoteStatus: () => call<RemoteStatus>(COMMANDS.remoteStatus),
  remoteSetEnabled: (enabled: boolean) => call<RemoteStatus>(COMMANDS.remoteSetEnabled, { enabled }),
  remotePairStart: () => call<RemotePairing>(COMMANDS.remotePairStart),
  remotePairCancel: () => call<void>(COMMANDS.remotePairCancel),
  remoteDeviceRevoke: (id: string) => call<RemoteStatus>(COMMANDS.remoteDeviceRevoke, { id }),
  remotePickApk: () => call<string | null>(COMMANDS.remotePickApk),
  /** The relay's address and the Access service token; empty token fields keep the saved ones. */
  /** The connection mode and its address; empty Access fields keep the saved token. */
  remoteSetConnection: (mode: ConnectionMode, url: string, accessClientId: string, accessClientSecret: string) =>
    call<RemoteStatus>(COMMANDS.remoteSetConnection, { mode, url, accessClientId: accessClientId || null, accessClientSecret: accessClientSecret || null }),
  remoteClearAccess: () => call<RemoteStatus>(COMMANDS.remoteClearAccess),
  /** From the phone, the Mac sends it to that phone; from the Mac, to one phone or every connected one. */
  remoteSendApk: (path: string, device?: string) => call<ApkOffer>(COMMANDS.remoteSendApk, { path, device: device ?? null }),
  /** Phone only: the original of a picture the computer sent as a thumbnail. */
  remoteImage: (id: string) => call<{ mimeType: string; data: string }>(COMMANDS.remoteImage, { id }),
  replySuggest: (messages: [string, string, string]) => call<string>(COMMANDS.replySuggest, { messages }),
  settingsGet: () => call<NotificationSettings>(COMMANDS.settingsGet),
  keepAwakeStatus: () => call<KeepAwakeStatus>(COMMANDS.keepAwakeStatus),
  keepAwakeRefresh: () => call<KeepAwakeStatus>(COMMANDS.keepAwakeRefresh),
  quotaCooldownsGet: () => call<QuotaCooldownView[]>(COMMANDS.quotaCooldownsGet),
  quotaCooldownsReset: (scope: { provider?: Provider; accountId?: string; pool?: string } = {}) => call<void>(COMMANDS.quotaCooldownsReset, scope),
  settingsSet: (settings: NotificationSettings) => call<NotificationSettings>(COMMANDS.settingsSet, { settings }),
  appHideToTray: () => call<void>(COMMANDS.appHideToTray),
  appQuit: (stopSessions: boolean) => call<void>(COMMANDS.appQuit, { stopSessions }),
  /** The close question was dismissed, so the next quit asks again. */
  appQuitDismissed: () => call<void>(COMMANDS.appQuitDismissed),
  confirmDialog: (request: { title: string; message: string; okLabel: string; cancelLabel: string; warning?: boolean }) =>
    call<boolean>(COMMANDS.confirmDialog, { request }),
  appActivity: () => call<{ id: string; active: boolean; detachedCalls: number; openJobs?: number }[]>(COMMANDS.appActivity),
  workspaceListDir: (workspaceId: string, relative: string, showIgnored: boolean) =>
    call<DirEntry[]>(COMMANDS.workspaceListDir, { workspaceId, relative, showIgnored }),
  fileRead: (workspaceId: string, relative: string, offsetLine = 0, limit = 5000) =>
    call<FileRead>(COMMANDS.fileRead, { workspaceId, relative, offsetLine, limit }),
  fileWriteChecked: (workspaceId: string, relative: string, expectedHash: string | null, content: string) =>
    call<WriteOutcome>(COMMANDS.fileWriteChecked, { request: { workspaceId, relative, expectedHash, content } }),
  reviewCaptureBaseline: (workspaceId: string, sessionId?: string) =>
    call<BaselineRecord>(COMMANDS.reviewCaptureBaseline, { request: { workspaceId, sessionId: sessionId ?? null, scope: "session_baseline" } }),
  reviewBaselines: (workspaceId: string) => call<BaselineRecord[]>(COMMANDS.reviewBaselines, { workspaceId }),
  reviewDiff: (workspaceId: string, scope: DiffScope, sessionId?: string, baselineId?: string) =>
    call<DiffResponse>(COMMANDS.reviewDiff, { request: { workspaceId, scope, sessionId: sessionId ?? null, baselineId: baselineId ?? null } }),
  gitInfo: (workspaceId: string) => call<RepositoryInfo>(COMMANDS.gitInfo, { workspaceId }),
  gitStage: (workspaceId: string, paths: string[]) => call<void>(COMMANDS.gitStage, { request: { workspaceId, paths } }),
  gitUnstage: (workspaceId: string, paths: string[]) => call<void>(COMMANDS.gitUnstage, { request: { workspaceId, paths } }),
  gitRevertFile: (workspaceId: string, path: string, expectedHash: string, untracked: boolean) =>
    call<void>(COMMANDS.gitRevertFile, { request: { workspaceId, path, expectedHash, untracked } }),
  gitApplyHunk: (workspaceId: string, patch: string, staged: boolean, reverse: boolean) =>
    call<void>(COMMANDS.gitApplyHunk, { request: { workspaceId, patch, staged, reverse } }),
  gitCommit: (workspaceId: string, message: string) => call<CommitOutcome>(COMMANDS.gitCommit, { request: { workspaceId, message } }),
  gitPush: (workspaceId: string, remote: string) => call<string>(COMMANDS.gitPush, { request: { workspaceId, remote } }),
  reviewFileVersions: (workspaceId: string, scope: DiffScope, path: string, beforeHash?: string) =>
    call<FileVersions>(COMMANDS.reviewFileVersions, { request: { workspaceId, scope, path, beforeHash: beforeHash ?? null } }),
  worktreeList: (workspaceId: string) => call<WorktreeView>(COMMANDS.worktreeList, { workspaceId }),
  worktreeCreate: (workspaceId: string, branch: string, baseRef: string, carryUncommitted: boolean) =>
    call<WorktreeCreated>(COMMANDS.worktreeCreate, { request: { workspaceId, branch, baseRef, carryUncommitted } }),
  worktreeRemovePreview: (workspaceId: string, worktreeId: string) =>
    call<WorktreeRemovePreview>(COMMANDS.worktreeRemovePreview, { request: { workspaceId, worktreeId } }),
  worktreeRemove: (workspaceId: string, worktreeId: string) => call<string | null>(COMMANDS.worktreeRemove, { request: { workspaceId, worktreeId } }),
  worktreePin: (worktreeId: string, pinned: boolean) => call<void>(COMMANDS.worktreePin, { request: { worktreeId, pinned } }),
  openInEditor: (workspaceId: string, relative: string, editor: EditorProfile, line?: number) =>
    call<void>(COMMANDS.openInEditor, { request: { workspaceId, relative, editor, line: line ?? null } }),
  /** Team catalogs (desktop only). Every catalog the person has, as last fetched. */
  catalogSources: () => call<CatalogStatus[]>(COMMANDS.catalogSources),
  /** Adds a catalog (`owner/name` or a git URL) and fetches it; the new catalog's status. */
  catalogSourceAdd: (location: string, branch?: string) => call<CatalogStatus>(COMMANDS.catalogSourceAdd, { location, branch: branch ?? null }),
  catalogSourceRemove: (id: string) => call<void>(COMMANDS.catalogSourceRemove, { id }),
  /** Fetches one catalog again, or all of them; their statuses. */
  catalogRefresh: (id?: string) => call<CatalogStatus[]>(COMMANDS.catalogRefresh, { id: id ?? null }),
  /** Stores (or with null removes) an access token for a catalog, in the system keychain. */
  catalogTokenSet: (id: string, token: string | null) => call<void>(COMMANDS.catalogTokenSet, { id, token }),
  /** What one catalog, or every catalog, offers. */
  catalogItems: (id?: string) => call<CatalogItem[]>(COMMANDS.catalogItems, { id: id ?? null }),
  catalogSkillRead: (catalogId: string, path: string) => call<CatalogSkillPreview>(COMMANDS.catalogSkillRead, { catalogId, path }),
  /** Installs a catalog's skill; the new skill's member-resource id. */
  catalogSkillInstall: (catalogId: string, path: string) => call<string>(COMMANDS.catalogSkillInstall, { catalogId, path }),
};

export { toDesktopError };
