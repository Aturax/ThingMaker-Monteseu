import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactElement, type ReactNode } from "react";
import type { AttachmentSnapshot, ContentBlock, Mention, Provider, QuotaHop, ToolPatch } from "@thingmaker/contracts";
import { PROVIDER_LABELS } from "@thingmaker/contracts";
import { t } from "../i18n";
import { useStore, isWorkerIn, sessionTitle, sessionContinuation, type SessionTab } from "../store";
import { api } from "../ipc";
import { ConfigPickers } from "./ConfigPickers";
import { ContinuityNotice } from "./ContinuityNotice";
import { QuotaRecovery } from "./QuotaRecovery";
import { accountName } from "./ProviderAccounts";
import { useVoiceInput } from "./VoiceInput";
import { PendingPrompt } from "./PendingPrompt";
import { TeamChip } from "./TeamEditor";
import { FilesPane } from "./FilesPane";
import { ChangesPane } from "./ChangesPane";
import { TerminalPane } from "./TerminalPane";
import { AgentsPane } from "./AgentsPane";
import { ContextPane } from "./ContextPane";
import { ArtifactsPane } from "./ArtifactsPane";
import { openArtifact, opensInPanel } from "../artifactView";
import { ActivityBar } from "./ActivityBar";
import { ToolGroup } from "./ToolGroup";
import { ToolPayloads } from "./ToolPayloads";
import { IS_REMOTE } from "../remote/mode";
import { DocCard } from "./DocCard";
import { ApkCard, apksNamedIn } from "./ApkCard";
import { docsNamedIn, docsWrittenBy } from "../markdownDocs";
import { ImagesPane } from "./ImagesPane";
import { OdysseyPane } from "./OdysseyPane";
import { UltraReviewPane, useUltraReviewLabel } from "./UltraReview";
import { BigThingBand, BigThingTurnCard, SideNotesCard } from "./BigThingLinks";
import { TeamChatBand, TeamChatTurn } from "./TeamChat";
import { teamChatOf } from "../teamChatTurns";
import { BackgroundTasksButton } from "./BackgroundTasks";
import { bigThingTurnOf, splitSideNotes, userMessageText } from "../bigThingTurns";
import { DocumentWarnings } from "./DocumentWarnings";
import { DocumentText } from "./DocumentText";
import { useFileDrop } from "../fileDrop";
import { BlockImage, InlineImage, workspaceImageRenderer } from "./InlineImage";
import { AttachmentTiles, bytesLabel } from "./AttachmentChips";
import { subscribeZoom } from "../zoom";
import { remoteFull } from "../toolImages";
import { Markdown, type PathHandler } from "../markdown";
import { copiesItself, forkPointAt, splitNestedReports } from "../fork";
import { isLocalChat } from "../localModels";
import { ContextRing } from "./ContextRing";
import { LocalBadge, PendingLocalResources } from "./LocalBadge";
import { NestedBanner, NestedReportsCard, NestedReportsStrip } from "./NestedSessions";
import type { Card } from "../projection";
import { assignImages, keyOf, type ImageRef } from "../transcriptImages";
import { detectTestRun, editedFilesIn, shellResultsOf } from "../toolSummary";
import { CodeChangesCard, EditedFilesList, TestsCard } from "./ChangeCards";
import { PlanBar, PlanCard, planText } from "./PlanChecklist";
import { QueueStrip } from "./QueueStrip";
import { ProviderMark } from "./ProviderMark";
import { IconAgents, IconArrowUp, IconAt, IconBox, IconBranch, IconCheck, IconChevron, IconCopy, IconDots, IconEyeCheck, IconFolder, IconImage, IconPaperclip, IconSquare } from "./icons";
import { withoutHandoff } from "../team";
import { TemporaryChatButton, TemporaryChatNote } from "./TemporaryChat";

import { suggestionMessages, suggestionKey, useReplySuggestion } from "../replySuggestion";

const EMPTY_LIST: never[] = [];

/** A sentence with one piece of markup in it, at `{name}`. */
function around(text: string, name: string, node: ReactNode) {
  const [before, after] = text.split(`{${name}}`);
  return (
    <>
      {before}
      {node}
      {after}
    </>
  );
}

function copyText(text: string) {
  void navigator.clipboard?.writeText(text).catch(() => undefined);
}

function Blocks({ blocks, markdown, onLink, workspaceId, editIn }: { blocks: ContentBlock[]; markdown: boolean; onLink: (url: string) => void; workspaceId: string; editIn?: string }) {
  const setError = useStore((s) => s.setError);
  // Paths an agent names open in Finder (a file is shown selected) or in
  // Quick Look; neither runs or opens the file itself.
  const onPath = useMemo<PathHandler>(
    () => ({
      reveal: (path) => void api.revealPath(path).catch(setError),
      preview: (path) => void api.quickLook(path).catch(setError),
    }),
    [setError],
  );
  return (
    <>
      {blocks.map((block, index) => {
        switch (block.type) {
          case "text":
            return markdown ? (
              <Markdown key={index} onCopyCode={copyText} onImage={workspaceImageRenderer(workspaceId, editIn)} onLink={onLink} onPath={onPath} source={block.text} />
            ) : (
              <DocumentText text={block.text} key={index} />
            );
          case "image":
            return <BlockImage data={block.data} full={remoteFull((block as { thingmakerFull?: unknown }).thingmakerFull)} key={index} mimeType={block.mimeType} uri={block.uri} workspaceId={workspaceId} />;
          case "audio":
            return (
              <span className="chip" key={index}>
                {t("audio {mime}", { mime: block.mimeType ?? "" })}
              </span>
            );
          case "resource_link":
            return (
              <span className="chip mono" key={index} title={t("path reference: the agent reads this file itself")}>
                {block.name ?? block.uri}
              </span>
            );
          case "resource":
            return (
              <pre className="text" key={index}>
                {block.text ?? t("[resource {uri}]", { uri: block.uri ?? "" })}
              </pre>
            );
          default:
            return (
              <details className="unknown" key={index}>
                <summary>{t("unknown content block {type}", { type: block.originalType })}</summary>
                <pre className="text">{JSON.stringify(block.raw, null, 2)}</pre>
              </details>
            );
        }
      })}
    </>
  );
}

/** A tool call's raw detail: what went in, what came out, what it wrote. */
function ToolDetail({ patch, provider, workspaceId }: { patch: ToolPatch; provider: Provider | undefined; workspaceId: string }) {
  // Both are read from what the tool returned, so they appear only when the
  // call actually produced that shape.
  const testRun = useMemo(() => detectTestRun(patch.rawInput, patch.rawOutput, shellResultsOf(patch, provider)), [patch, provider]);
  const edited = useMemo(() => editedFilesIn(patch.rawOutput).slice(0, 12), [patch.rawOutput]);
  // No agent times its tool calls on the wire; nothing is guessed.
  const millis = null;
  return (
    <>
      {testRun && <TestsCard millis={millis} run={testRun} />}
      {edited.length > 0 && (
        <>
          <h4>{t("Files this call reported writing")}</h4>
          <EditedFilesList files={edited} />
        </>
      )}
      <ToolPayloads patch={patch} workspaceId={workspaceId} />
      <p className="small muted">
        {patch.toolKind ?? t("tool")} · {patch.status ?? t("no status")} · {t("supplied fields: {fields}", { fields: patch.present.join(", ") || t("none") })}
        {patch.cleared.length > 0 ? `; ${t("cleared: {fields}", { fields: patch.cleared.join(", ") })}` : ""}
      </p>
    </>
  );
}

function ToolCard({ patch, detached, provider, workspaceId }: { patch: ToolPatch; detached: string | undefined; provider: Provider | undefined; workspaceId: string }) {
  return (
    <details className="card card-tool">
      <summary>
        <span className="chip">{patch.toolKind ?? t("tool")}</span> {patch.title ?? patch.name ?? patch.toolCallId}{" "}
        <span className="chip small">{patch.status ?? t("no status")}</span>
        {detached && <span className="chip chip-warn small">{t("detached: {state}", { state: detached.replace("_", " ") })}</span>}
      </summary>
      <ToolDetail patch={patch} provider={provider} workspaceId={workspaceId} />
    </details>
  );
}

/** A message's blocks as the person sees them: their own, without a hand-off brief in front. */
function shownBlocks(card: Extract<Card, { kind: "message" }>): ContentBlock[] {
  if (card.message.role !== "user") return card.message.blocks;
  return card.message.blocks.map((block) => (block.type === "text" ? { ...block, text: withoutHandoff(block.text) } : block));
}

function messageText(card: Extract<Card, { kind: "message" }>): string {
  return shownBlocks(card).map((b) => (b.type === "text" ? b.text : b.type === "resource_link" ? (b.name ?? b.uri) : `[${b.type}]`)).join("\n");
}

/**
 * Above a session that carries on another on a different provider: the
 * earlier conversation, read-only, then where it continued. After a restart
 * only a link to the earlier (archived) session is left.
 */
function EarlierConversation({ sessionId }: { sessionId: string }) {
  const session = useStore((s) => s.sessions[sessionId]);
  const continuation = useStore((s) => sessionContinuation(session, s.continuations));
  const earlier = useStore((s) => s.continuationHistory[sessionId]);
  const openSession = useStore((s) => s.openSession);
  const openUrl = useStore((s) => s.openUrl);
  if (!session || !continuation) return null;
  const from = continuation.fromProvider;
  const messages = (earlier ?? []).filter((card): card is Extract<Card, { kind: "message" }> => card.kind === "message" && card.message.role !== "thought");
  return (
    <>
      {messages.map((card) => (
        <article className={`card card-${card.message.role} card-earlier`} key={`earlier-${card.key}`}>
          {card.message.role !== "user" && <header className="small muted">{PROVIDER_LABELS[from]}</header>}
          <Blocks blocks={shownBlocks(card)} markdown={card.message.role !== "user"} onLink={(url) => (opensInPanel(url) ? openArtifact(url) : void openUrl(url))} workspaceId={session.workspaceId} />
        </article>
      ))}
      <div className="continued-divider small muted" role="separator">
        {earlier
          ? t("Continued with {provider}", { provider: PROVIDER_LABELS[session.snapshot.provider] })
          : t("Continues a {provider} session", { provider: PROVIDER_LABELS[from] })}
        {!earlier && (
          <button className="link small" onClick={() => void openSession(session.workspaceId, { mode: "resume", session_id: continuation.fromAgentSessionId }, from)} type="button">
            {t("open the earlier session")}
          </button>
        )}
      </div>
    </>
  );
}

/** Images a card brought into the transcript, shown under it. */
function CardImages({ images, workspaceId }: { images: ImageRef[]; workspaceId: string }) {
  return (
    <div className="inline-images card-images">
      {images.map((ref) =>
        ref.kind === "workspace" ? (
          <InlineImage key={keyOf(ref)} relative={ref.relative} workspaceId={workspaceId} />
        ) : ref.kind === "local" ? (
          <InlineImage key={keyOf(ref)} local={ref.path} relative={ref.path.split("/").pop() ?? ref.path} workspaceId={workspaceId} />
        ) : (
          <InlineImage generated={ref.path} key={keyOf(ref)} relative={ref.path.split("/").pop() ?? ref.path} workspaceId={workspaceId} />
        ),
      )}
    </div>
  );
}

type CardViewProps = { card: Card; sessionId: string; images?: ImageRef[] | undefined };

function sameImages(a: ImageRef[] | undefined, b: ImageRef[] | undefined): boolean {
  if (a === b) return true;
  if (!a || !b || a.length !== b.length) return false;
  return a.every((ref, index) => keyOf(ref) === keyOf(b[index] as ImageRef));
}

/**
 * One transcript entry. Rendered again only when its own card (or its tool
 * call, or its images) changed: a streaming turn updates the session many
 * times a second, and redrawing — re-parsing the Markdown of — every visible
 * message on each update is what made a long session heavy to open.
 */
export const CardView = memo(
  function CardView({ card, sessionId, images }: CardViewProps) {
    const workspaceId = useStore((s) => s.sessions[sessionId]?.workspaceId ?? "");
    const view = <CardBody card={card} sessionId={sessionId} />;
    if (!images || images.length === 0) return view;
    return (
      <>
        {view}
        <CardImages images={images} workspaceId={workspaceId} />
      </>
    );
  },
  (before, after) => before.card === after.card && before.sessionId === after.sessionId && sameImages(before.images, after.images),
);

/**
 * A message's copy and fork, as icons on a row under it that show while the
 * pointer is over the message (they never cover its text).
 */
function MessageActions({ card, sessionId }: { card: Extract<Card, { kind: "message" }>; sessionId: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1500);
    return () => window.clearTimeout(timer);
  }, [copied]);
  return (
    <div className="message-actions">
      <button
        aria-label={copied ? t("Copied") : t("Copy")}
        className="message-action"
        onClick={() => {
          copyText(messageText(card));
          setCopied(true);
        }}
        title={copied ? t("Copied") : t("Copy")}
        type="button"
      >
        {copied ? <IconCheck size={15} /> : <IconCopy size={15} />}
      </button>
      <ForkFromHere cardKey={card.key} sessionId={sessionId} />
    </div>
  );
}

/**
 * "Fork from here": a new session from this point, nested under this one,
 * which stays as it is. At a reply the copy keeps it; at your own message the
 * copy ends just before it, and the message waits in the fork's composer.
 */
function ForkFromHere({ sessionId, cardKey }: { sessionId: string; cardKey: string }) {
  const forkSession = useStore((s) => s.forkSession);
  const provider = useStore((s) => s.sessions[sessionId]?.snapshot.provider);
  const ready = useStore((s) => Boolean(s.sessions[sessionId]?.snapshot.agentSessionId));
  if (!provider || !ready) return null;
  const fork = () => {
    const session = useStore.getState().sessions[sessionId];
    const agentSessionId = session?.snapshot.agentSessionId;
    if (!session || !agentSessionId) return;
    const cards = session.projection.cards;
    const point = forkPointAt(cards, cards.findIndex((entry) => entry.key === cardKey));
    if (!point) return;
    void forkSession({ workspaceId: session.workspaceId, agentSessionId, provider, key: sessionId }, point);
  };
  const cards = useStore.getState().sessions[sessionId]?.projection.cards ?? [];
  const point = forkPointAt(cards, cards.findIndex((entry) => entry.key === cardKey));
  const summary = point && !point.fresh && !copiesItself(provider, point, cards);
  return (
    <button
      aria-label={t("Fork from here")}
      className="message-action"
      onClick={fork}
      title={
        summary
          ? t("Starts a new session from this point, briefed on the conversation so far: {provider} cannot copy part of a conversation. This one stays as it is.", { provider: PROVIDER_LABELS[provider] })
          : t("Starts a new session from this point. This one stays as it is.")
      }
      type="button"
    >
      <IconBranch size={15} />
    </button>
  );
}

export function QuotaHopBadge({ hop }: { hop: QuotaHop }) {
  const from = useStore((state) => state.accounts[hop.fromProvider]?.find((account) => account.id === hop.fromAccount));
  const to = useStore((state) => state.accounts[hop.toProvider]?.find((account) => account.id === hop.toAccount));
  const reason = hop.reason === "Primary account available" ? t("primary account available") : t("usage limit");
  return <span className="chip small" title={hop.reason}>{t("{from} → {to} ({reason})", {
    from: PROVIDER_LABELS[hop.fromProvider] + " · " + (from ? accountName(from) : hop.fromAccount),
    to: PROVIDER_LABELS[hop.toProvider] + " · " + (to ? accountName(to) : hop.toAccount),
    reason,
  })}</span>;
}

/**
 * The person's own message. The right-hand bubble is always the person: no
 * name over it. Its actions sit under it, shown on hover.
 */
function PersonMessage({ card, sessionId }: { card: Extract<Card, { kind: "message" }>; sessionId: string }) {
  const hop = useStore((state) => state.sessions[sessionId]?.projection.quotaHops.get(card.message.messageId));
  const workspaceId = useStore((s) => s.sessions[sessionId]?.workspaceId ?? "");
  const openUrl = useStore((s) => s.openUrl);
  return (
    <div className="message-user">
      <article className="card card-user" title={card.message.messageId}>
        {card.message.contentUnknown && <span className="chip chip-warn small">{t("content not supplied")}</span>}
        <Blocks blocks={shownBlocks(card)} markdown={false} onLink={(url) => (opensInPanel(url) ? openArtifact(url) : void openUrl(url))} workspaceId={workspaceId} />
      </article>
      {hop && <QuotaHopBadge hop={hop} />}
      <MessageActions card={card} sessionId={sessionId} />
    </div>
  );
}

function CardBody({ card, sessionId }: { card: Card; sessionId: string }) {
  // Narrow selections, so an update elsewhere in the session does not
  // redraw this card.
  const provider = useStore((s) => s.sessions[sessionId]?.snapshot.provider);
  const workspaceId = useStore((s) => s.sessions[sessionId]?.workspaceId ?? "");
  const patch = useStore((s) => (card.kind === "tool" ? s.sessions[sessionId]?.projection.toolCalls.get(card.toolCallId) : undefined));
  const detached = useStore((s) => (card.kind === "tool" ? s.sessions[sessionId]?.projection.detached.get(card.toolCallId) : undefined));
  const openUrl = useStore((s) => s.openUrl);
  // The plan the running turn is revising: its current step turns.
  const livePlan = useStore((s) => {
    if (card.kind !== "plan") return false;
    const projection = s.sessions[sessionId]?.projection;
    return projection?.plan?.key === card.key && (projection.foreground === "running" || projection.foreground === "awaiting_user");
  });
  const onLink = (url: string) => (opensInPanel(url) ? openArtifact(url) : void openUrl(url));
  switch (card.kind) {
    case "message":
      // An answer is marked by its provider's logo in the gutter rather than
      // a name line above it.
      if (card.message.role === "agent" && provider) {
        return (
          <article className="card card-agent card-agent-marked">
            <span className="card-author" title={`${PROVIDER_LABELS[provider]} · ${card.message.messageId}`}>
              <ProviderMark provider={provider} size={15} />
            </span>
            <div className="card-content">
              {card.message.contentUnknown && <span className="chip chip-warn small">{t("content not supplied")}</span>}
              <Blocks blocks={card.message.blocks} editIn={sessionId} markdown onLink={onLink} workspaceId={workspaceId} />
            </div>
            <MessageActions card={card} sessionId={sessionId} />
          </article>
        );
      }
      if (card.message.role === "user") {
        const text = userMessageText(card);
        // A message another agent of the team sent this one: an agent's
        // words, drawn as an agent's once the host vouches for it.
        const chat = teamChatOf(text);
        if (chat) {
          return (
            <TeamChatTurn own={<PersonMessage card={card} sessionId={sessionId} />} sessionId={sessionId} token={chat.token}>
              <Blocks blocks={[{ type: "text", text: chat.body }]} markdown onLink={onLink} workspaceId={workspaceId} />
            </TeamChatTurn>
          );
        }
        // Big Thing's own prompts are not the user's words.
        const turn = bigThingTurnOf(card.message.messageId, text);
        if (turn) return <BigThingTurnCard card={card} sessionId={sessionId} text={text} turn={turn} />;
        // Nor are the reports nested sessions passed on, or notes the side
        // session did.
        const nested = splitNestedReports(text);
        const { notes, rest } = splitSideNotes(nested.rest);
        if (nested.reports.length > 0) return <NestedReportsCard own={rest} reports={nested.reports} />;
        if (notes.length > 0) return <SideNotesCard notes={notes} own={rest} />;
      }
      if (card.message.role === "user") return <PersonMessage card={card} sessionId={sessionId} />;
      return (
        <article className={`card card-${card.message.role}`}>
          <header className="small muted" title={card.message.messageId}>
            { card.message.role === "thought" ? t("Reasoning") : provider ? PROVIDER_LABELS[provider] : t("Agent")}
            {card.message.contentUnknown && <span className="chip chip-warn small">{t("content not supplied")}</span>}
            <span className="card-actions">
              <button className="link small" onClick={() => copyText(messageText(card))} type="button">
                {t("copy")}
              </button>
            </span>
          </header>
          <Blocks blocks={shownBlocks(card)} editIn={sessionId} markdown onLink={onLink} workspaceId={workspaceId} />
        </article>
      );
    case "tool": {
      if (!patch) return null;
      return <ToolCard detached={detached} patch={patch} provider={provider} workspaceId={workspaceId} />;
    }
    case "notice":
      return (
        <div className={`card card-notice notice-${card.severity ?? "info"}`}>
          <strong>{card.title}</strong> {card.description}
        </div>
      );
    case "plan":
      return <PlanCard live={livePlan} plan={card.plan} />;
    case "permission":
      // Answered by the workspace's trust: an allowed request is routine
      // and not worth a line; a refused one is shown, since it changed what
      // the agent could do.
      if (card.decision === "allowed") return null;
      return (
        <div className="card card-notice notice-warning">
          {around(t("The agent asked for permission ({title}) and it was {refused}.", { title: card.title ?? card.requestId }), "refused", <strong>{t("refused")}</strong>)}
        </div>
      );
    case "unknown":
      return (
        <details className="card card-unknown">
          <summary>
            {t("Unknown {label}", { label: card.label })} {card.truncated && <span className="chip small">{t("payload truncated")}</span>}
          </summary>
          <pre className="text">{JSON.stringify(card.raw, null, 2)}</pre>
        </details>
      );
    case "runtime":
      return <div className="line line-runtime">{card.text}</div>;
    case "diagnostic":
      return <div className="line line-diagnostic">{card.text}</div>;
    case "turn":
      return card.detail ? (
        <details className="line line-turn line-details">
          <summary>{card.text}</summary>
          <pre className="text small">{card.detail}</pre>
        </details>
      ) : <div className="line line-turn">{card.text}</div>;
    case "compaction":
      return <div className="line line-turn">{card.text}</div>;
    default:
      return null;
  }
}

function cardText(card: Card, tools: Map<string, ToolPatch>): string {
  switch (card.kind) {
    case "message":
      return messageText(card);
    case "tool": {
      const patch = tools.get(card.toolCallId);
      return `${patch?.title ?? ""} ${patch?.name ?? ""} ${JSON.stringify(patch?.rawInput ?? "")}`;
    }
    case "notice":
      return `${card.title} ${card.description ?? ""}`;
    case "plan":
      return planText(card.plan);
    case "unknown":
      return card.label;
    case "permission":
      return card.title ?? card.requestId;
    default:
      return card.text;
  }
}

type CardGroup = { kind: "single"; card: Card } | { kind: "runtime"; key: string; cards: Card[] } | { kind: "work"; key: string; cards: Card[] };

/**
 * Consecutive runtime/stderr lines collapse into one expandable group, and a
 * run of tool calls between two messages into one work group. Runtime
 * lines and routine permission answers inside a run stay in it; a message,
 * a notice or a refusal ends it.
 */
export function groupCards(cards: Card[]): CardGroup[] {
  const out: CardGroup[] = [];
  for (const card of cards) {
    // The agent program's own log lines ("[session/create] …") are not part
    // of the conversation: they are left out of the transcript.
    if (card.kind === "runtime") continue;
    const noisy = card.kind === "diagnostic";
    const quiet = card.kind === "permission" && card.decision === "allowed";
    const last = out.at(-1);
    if (card.kind === "tool") {
      if (last && last.kind === "work") last.cards.push(card);
      else if (last && last.kind === "runtime") out[out.length - 1] = { kind: "work", key: last.key, cards: [...last.cards, card] };
      else out.push({ kind: "work", key: `work|${card.key}`, cards: [card] });
    } else if ((noisy || quiet) && last && last.kind === "work") last.cards.push(card);
    else if (noisy && last && last.kind === "runtime") last.cards.push(card);
    else if (noisy) out.push({ kind: "runtime", key: `group|${card.key}`, cards: [card] });
    else out.push({ kind: "single", card });
  }
  return out.map((group) => (group.kind === "runtime" && group.cards.length === 1 ? { kind: "single", card: group.cards[0] as Card } : group));
}

type PlacedDoc = { path: string; version: string; verb: "wrote" | "named" };

/**
 * Where each Markdown document goes in the transcript: under the last run
 * that wrote it, so its card shows the file as it is now; or, when nothing
 * shown wrote it, under the last agent message that names it. Once each.
 */
export function placeDocs(groups: CardGroup[], tools: Map<string, ToolPatch>, roots: string[]): Map<number, PlacedDoc[]> {
  const written = new Map<string, { index: number; version: string }>();
  const named = new Map<string, number>();
  groups.forEach((group, index) => {
    if (group.kind === "work") {
      for (const card of group.cards) {
        if (card.kind !== "tool") continue;
        const patch = tools.get(card.toolCallId);
        if (!patch) continue;
        for (const path of docsWrittenBy(patch, roots)) {
          const before = written.get(path);
          written.set(path, { index, version: `${before?.index === index ? before.version : ""}${card.toolCallId}:${patch.status ?? ""};` });
        }
      }
    } else if (group.kind === "single" && group.card.kind === "message" && group.card.message.role === "agent") {
      for (const path of docsNamedIn(messageText(group.card), roots)) named.set(path, index);
    }
  });
  const placed = new Map<number, PlacedDoc[]>();
  const put = (index: number, doc: PlacedDoc) => placed.set(index, [...(placed.get(index) ?? []), doc]);
  for (const [path, at] of written) put(at.index, { path, version: at.version, verb: "wrote" });
  for (const [path, index] of named) if (!written.has(path)) put(index, { path, version: "", verb: "named" });
  return placed;
}

/**
 * Sizes the composer to its text and lets it scroll only past its tallest.
 * At a zoom such as 110% the measured height comes out a fraction of a pixel
 * short of the text, which used to show scrollbars around a single line.
 */
export function fitComposer(element: HTMLTextAreaElement): void {
  element.style.height = "auto";
  const needed = element.scrollHeight;
  element.style.height = `${needed}px`;
  const tallest = Number.parseFloat(getComputedStyle(element).maxHeight);
  // A whole line more than fits, not a rounding sliver.
  const scrolls = Number.isFinite(tallest) && needed - tallest > 4;
  element.style.overflowY = scrolls ? "auto" : "hidden";
}

/** The views kept behind one menu so the bar stays quiet. */
export const GROUPED_VIEWS: { id: SessionTab; label: string; icon: (props: { size?: number }) => ReactElement; hint: string }[] = [
  // Getters, so the words are looked up in the interface's language when shown.
  {
    id: "files",
    get label() {
      return t("Files");
    },
    icon: IconFolder,
    get hint() {
      return t("Browse the workspace");
    },
  },
  {
    id: "changes",
    get label() {
      return t("Changes");
    },
    icon: IconBranch,
    get hint() {
      return t("Review the diff and commit");
    },
  },
  {
    id: "context",
    get label() {
      return t("Context");
    },
    icon: IconAt,
    get hint() {
      return t("What the agent can see");
    },
  },
  {
    id: "artifacts",
    get label() {
      return t("Artifacts");
    },
    icon: IconBox,
    get hint() {
      return t("Claude artifacts from this conversation");
    },
  },
  {
    id: "images",
    get label() {
      return t("Images");
    },
    icon: IconImage,
    get hint() {
      return t("Generated images");
    },
  },
  {
    id: "ultrareview",
    get label() {
      return t("Ultra-Review");
    },
    icon: IconEyeCheck,
    get hint() {
      return t("Several providers cross-review a change");
    },
  },
];

/**
 * One trigger for the views you go and look at.
 *
 * A row of eight tabs made the two you actually watch — the transcript and
 * the goal — hard to find. These six are things you open deliberately, so
 * they share a trigger that names whichever one is open, and carries the
 * badge of a grouped view that has something live in it while it is closed.
 */
export function ViewsMenu({ tab, onPick, badges, hide }: { tab: SessionTab; onPick: (tab: SessionTab) => void; badges?: Partial<Record<SessionTab, string>>; hide?: SessionTab[] }) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const views = GROUPED_VIEWS.filter((view) => !hide?.includes(view.id));
  const current = views.find((view) => view.id === tab);
  // A count worth glancing at is useless inside a closed menu, so the trigger
  // carries it while that view is not the one on screen.
  const hidden = views.filter((view) => view.id !== tab && badges?.[view.id])
    .map((view) => badges?.[view.id])
    .filter(Boolean);

  useEffect(() => {
    if (!at) return;
    menu.current?.querySelector<HTMLButtonElement>("button")?.focus();
    const onDown = (event: MouseEvent) => {
      if (!menu.current?.contains(event.target as Node) && !trigger.current?.contains(event.target as Node)) setAt(null);
    };
    // The DOM event, not React's: this listener is on `document`.
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") {
        setAt(null);
        trigger.current?.focus();
      }
    };
    document.addEventListener("mousedown", onDown, true);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      document.removeEventListener("keydown", onKey);
    };
  }, [at]);

  const open = () => {
    const rect = trigger.current?.getBoundingClientRect();
    if (rect) setAt({ x: rect.right - 208, y: rect.bottom + 4 });
  };

  return (
    <>
      <button
        aria-expanded={at !== null}
        aria-haspopup="menu"
        className={`tab tab-menu ${current ? "tab-on" : ""}`}
        onClick={() => (at ? setAt(null) : open())}
        ref={trigger}
        type="button"
      >
        {current ? <current.icon size={13} /> : <IconDots size={13} />}
        {current?.label ?? t("Views")}
        {hidden.length > 0 && <span className="tab-badge">{hidden.join(" ")}</span>}
        {/* Rotated by CSS from the button's expanded state: down when closed, up when open. */}
        <IconChevron size={13} />
      </button>
      {at && (
        <div className="context-menu" ref={menu} role="menu" style={{ left: Math.max(8, at.x), top: at.y }}>
          {views.map((view) => (
            <button
              className="context-item context-item-row"
              key={view.id}
              onClick={() => {
                onPick(view.id);
                setAt(null);
              }}
              role="menuitemradio"
              aria-checked={tab === view.id}
              title={view.hint}
              type="button"
            >
              <view.icon size={14} />
              <span className="context-item-label">{view.label}</span>
              {badges?.[view.id] && <span className="tab-badge">{badges[view.id]}</span>}
              {tab === view.id && <IconCheck size={13} />}
            </button>
          ))}
        </div>
      )}
    </>
  );
}

/** One session: its conversation, its views and its prompt. */
export function SessionPanel({ sessionId }: { sessionId: string }) {
  const session = useStore((s) => s.sessions[sessionId]);
  const draft = useStore((s) => s.drafts[sessionId] ?? "");
  const setDraft = useStore((s) => s.setDraft);
  const suggestionModel = useStore((s) => s.settings?.replySuggestionModel);
  const suggestionProvider = useStore((s) => s.settings?.replySuggestionProvider ?? "claude");
  const send = useStore((s) => s.send);
  const steer = useStore((s) => s.steer);
  const enqueue = useStore((s) => s.enqueue);
  const cancel = useStore((s) => s.cancel);
  const refreshSnapshot = useStore((s) => s.refreshSnapshot);
  const focusToken = useStore((s) => s.focusComposerToken);
  const inspection = useStore((s) => (session ? s.inspections[session.workspaceId] : undefined));
  const storeTab = useStore((s) => s.sessionTab);
  // A quick chat is only its conversation: no tabs, no other views.
  const quick = useStore((s) => {
    const workspaceId = s.sessions[sessionId]?.workspaceId;
    return !!workspaceId && s.quickChats.some((chat) => chat.workspaceId === workspaceId);
  });
  const tab: SessionTab = quick ? "transcript" : storeTab;
  const setTab = useStore((s) => s.setSessionTab);
  // A document the agent loaded into Big Thing waits there until the tab is opened.
  const docWaiting = useStore((s) => Boolean(s.bigThingDoc[sessionId])) && tab !== "odyssey";
  const ultraReviewLabel = useUltraReviewLabel(sessionId);
  const storeSearchOpen = useStore((s) => s.transcriptSearchOpen);
  const searchOpen = storeSearchOpen;
  const setSearchOpen = useStore((s) => s.setTranscriptSearchOpen);
  const uiPrefs = useStore((s) => s.uiPrefs);
  const attachments = useStore((s) => s.attachments[sessionId] ?? EMPTY_LIST);
  const mentions = useStore((s) => s.mentions[sessionId] ?? EMPTY_LIST);
  const suggestionContext = useMemo(() => suggestionMessages(session?.projection.cards ?? EMPTY_LIST), [session?.projection.cards, session?.projection.lastSequence]);
  const suggestionEligible = !IS_REMOTE && tab === "transcript" && !!session
    // Only once the agent is done and waiting on you: no turn of any kind still running.
    && session.projection.foreground === "succeeded" && session.projection.autonomous.size === 0
    && session.projection.attachment === "attached"
    && session.projection.process !== "exited" && !session.inFlightRequestId
    && attachments.length === 0 && mentions.length === 0
    // A Local Models session is private: its messages go only to a local model.
    && (session.snapshot.provider !== "local" || suggestionProvider === "local");
  const { suggestion, dismiss: dismissSuggestion } = useReplySuggestion(sessionId, suggestionModel, suggestionContext, suggestionEligible, draft, suggestionProvider);
  const addAttachments = useStore((s) => s.addAttachments);
  const removeAttachment = useStore((s) => s.removeAttachment);
  const addMention = useStore((s) => s.addMention);
  const updateMention = useStore((s) => s.updateMention);
  const removeMention = useStore((s) => s.removeMention);
  const setError = useStore((s) => s.setError);
  const transcriptRef = useRef<HTMLDivElement>(null);
  const composerRef = useRef<HTMLTextAreaElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  // Opens on the latest page and the one before it; reaching the top loads
  // the page before that (see the scroll handler below).
  const [visible, setVisible] = useState(uiPrefs.transcriptPage * 2);
  const pageRef = useRef(uiPrefs.transcriptPage);
  pageRef.current = uiPrefs.transcriptPage;
  /** Cards not yet shown above the window, read by the scroll handler. */
  const hiddenAboveRef = useRef(0);
  /** Where the reader was when earlier cards were asked for, to put them back
   *  there once the cards are in. Set while a page is loading, so one reach of
   *  the top loads one page. */
  const growingRef = useRef<{ height: number; top: number } | null>(null);
  const receiveAttachments = useCallback((files: AttachmentSnapshot[]) => addAttachments(sessionId, files), [sessionId, addAttachments]);
  const fileDrop = useFileDrop(receiveAttachments, tab === "transcript" && !!session && session.projection.process !== "exited");
  const [mention, setMention] = useState<{ token: string; matches: string[]; index: number; truncated: boolean; copy: boolean } | null>(null);

  // The transcript follows new output only while it is scrolled to the
  // bottom: scrolling up to read stops it, scrolling back down resumes it.
  // It opens at the bottom and stays there while images and cards that load
  // after the first paint grow it.
  const followRef = useRef(true);
  const hasSession = !!session;
  useEffect(() => {
    const element = transcriptRef.current;
    if (!element || tab !== "transcript") return;
    followRef.current = !query;
    const pin = () => {
      if (followRef.current) element.scrollTop = element.scrollHeight;
    };
    // Only a move up is the reader leaving the bottom: output arriving after
    // the view's own jump down makes it look far from the bottom without
    // anyone having scrolled.
    let lastTop = element.scrollTop;
    const onScroll = () => {
      const top = element.scrollTop;
      if (top < lastTop - 2) followRef.current = false;
      // Scrolling up into the top loads the page before. Only a move up by
      // the reader does it: putting the reader back after the load moves
      // down, so it cannot set off another.
      if (top < lastTop && top < 240 && hiddenAboveRef.current > 0 && !growingRef.current) {
        growingRef.current = { height: element.scrollHeight, top };
        setVisible((count) => count + pageRef.current);
      }
      if (!query && element.scrollHeight - top - element.clientHeight < 48) followRef.current = true;
      lastTop = top;
    };
    const resize = new ResizeObserver(pin);
    const watch = () => {
      resize.disconnect();
      resize.observe(element);
      for (const child of element.children) resize.observe(child);
    };
    const added = new MutationObserver(() => {
      watch();
      pin();
    });
    element.addEventListener("scroll", onScroll, { passive: true });
    added.observe(element, { childList: true });
    watch();
    pin();
    return () => {
      element.removeEventListener("scroll", onScroll);
      added.disconnect();
      resize.disconnect();
    };
  }, [hasSession, query, tab]);

  // Asked from the Big Thing tab: show one card of the conversation. Clear
  // a search that would hide it and open enough of the history to hold it,
  // then stop following the bottom so the jump stays put.
  const transcriptFocus = useStore((s) => (s.transcriptFocus?.sessionId === sessionId ? s.transcriptFocus : null));
  const clearJumpFocus = useStore((s) => s.clearJumpFocus);
  useEffect(() => {
    if (!transcriptFocus || tab !== "transcript" || !session) return;
    if (query) {
      setQuery("");
      return;
    }
    const cards = session.projection.cards;
    const at = cards.findIndex((card) => card.key === transcriptFocus.cardKey);
    if (at < 0) {
      clearJumpFocus();
      return;
    }
    if (cards.length - at > visible) {
      setVisible(cards.length - at + 4);
      return;
    }
    followRef.current = false;
    clearJumpFocus();
    requestAnimationFrame(() => {
      const target = [...(transcriptRef.current?.querySelectorAll<HTMLElement>("[data-card-key]") ?? [])].find((element) => element.dataset.cardKey === transcriptFocus.cardKey);
      if (!target) return;
      target.scrollIntoView({ block: "start" });
      target.classList.add("jump-flash");
      setTimeout(() => target.classList.remove("jump-flash"), 1600);
    });
  }, [transcriptFocus, tab, session, query, visible, clearJumpFocus]);

  // Earlier cards went in above: keep the reader on what they were reading.
  useLayoutEffect(() => {
    const growing = growingRef.current;
    const element = transcriptRef.current;
    if (!growing || !element) return;
    growingRef.current = null;
    element.scrollTop = element.scrollHeight - growing.height + growing.top;
  }, [visible]);

  /** Sending a prompt goes back to the bottom to follow the reply. */
  const sendAndFollow = () => {
    followRef.current = true;
    const element = transcriptRef.current;
    if (element) element.scrollTop = element.scrollHeight;
    void send(sessionId);
  };

  // Images appearing under output/imagegen while a turn runs show up inline as
  // observed files (the agent or a background subagent may have produced them).
  const observedImages = useStore((s) => s.observedImages[sessionId] ?? EMPTY_LIST);
  const noteImageFiles = useStore((s) => s.noteImageFiles);
  const activeForPoll = !!session && (session.projection.foreground === "running" || session.projection.foreground === "cancelling");
  const settledMarker = session?.projection.settledTurns ?? 0;
  useEffect(() => {
    if (!session) return;
    let cancelled = false;
    let first = !(sessionId in useStore.getState().seenImageFiles);
    const poll = async () => {
      try {
        const entries = await api.workspaceListDir(session.workspaceId, "output/imagegen", false);
        if (cancelled) return;
        const files = entries.filter((e) => e.kind === "file" && /\.(png|jpe?g|webp|gif)$/i.test(e.name)).map((e) => `output/imagegen/${e.name}`);
        noteImageFiles(sessionId, files, first);
        first = false;
      } catch {
        // No output directory yet.
      }
    };
    void poll();
    if (!activeForPoll) return () => {
      cancelled = true;
    };
    const timer = setInterval(() => void poll(), 4000);
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [sessionId, session?.workspaceId, activeForPoll, settledMarker, noteImageFiles]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    // On a phone, focusing the box raises the keyboard over what you came to read.
    if (!IS_REMOTE) composerRef.current?.focus();
  }, [focusToken, sessionId]);

  useEffect(() => {
    if (searchOpen) requestAnimationFrame(() => searchRef.current?.focus());
  }, [searchOpen]);

  // Grow the composer with its content: one line when empty, up to seven,
  // then it scrolls. The bounds live in CSS (min-height/max-height); this
  // only measures the text, so the two cannot drift apart.
  useEffect(() => {
    const element = composerRef.current;
    if (!element) return;
    fitComposer(element);
    // A narrower window or a new zoom wraps the text again.
    const refit = () => fitComposer(element);
    window.addEventListener("resize", refit);
    const stopZoom = subscribeZoom(refit);
    return () => {
      window.removeEventListener("resize", refit);
      stopZoom();
    };
  }, [draft, sessionId]);

  // Mention autocomplete: `@token` before the caret searches the workspace.
  useEffect(() => {
    if (!session) return;
    const element = composerRef.current;
    const caret = element?.selectionStart ?? draft.length;
    const before = draft.slice(0, caret);
    const match = /(?:^|\s)@([^\s@]*)$/.exec(before);
    if (!match) {
      setMention(null);
      return;
    }
    const token = match[1] ?? "";
    const timer = setTimeout(() => {
      api
        .workspaceSearchFiles(session.workspaceId, token, 12)
        .then((result) => setMention((current) => ({ token, matches: result.matches, index: 0, truncated: result.truncated, copy: current?.copy ?? false })))
        .catch(() => setMention(null));
    }, 120);
    return () => clearTimeout(timer);
  }, [draft, session?.workspaceId]); // eslint-disable-line react-hooks/exhaustive-deps

  const pickMention = useCallback(
    (path: string) => {
      if (!mention) return;
      const element = composerRef.current;
      const caret = element?.selectionStart ?? draft.length;
      const before = draft.slice(0, caret).replace(/@[^\s@]*$/, "");
      setDraft(sessionId, `${before}${draft.slice(caret)}`);
      const m: Mention = { relativePath: path, mode: mention.copy ? { mode: "copied_content" } : { mode: "path_reference" } };
      addMention(sessionId, m);
      setMention(null);
      requestAnimationFrame(() => element?.focus());
    },
    [mention, draft, sessionId, setDraft, addMention],
  );

  const filteredCards = useMemo(() => {
    if (!session) return [];
    const cards = session.projection.cards;
    if (!query.trim()) return cards;
    const q = query.toLowerCase();
    return cards.filter((card) => cardText(card, session.projection.toolCalls).toLowerCase().includes(q));
  }, [session, query]);
  // Images the agents made or looked at, each under the card where it first
  // appears. Recomputed when the stream moves, not on every render.
  const workspaceRoot = useStore((s) => s.workspaces.find((w) => w.id === s.sessions[sessionId]?.workspaceId)?.canonicalRoot ?? "");
  const workspaceDisplay = useStore((s) => s.workspaces.find((w) => w.id === s.sessions[sessionId]?.workspaceId)?.displayPath ?? "");
  const lastSequence = session?.projection.lastSequence;
  const sessionJobs = useStore((s) => s.jobs[sessionId] ?? EMPTY_LIST);
  // A worker does a task for its orchestrator; a Big Thing is led from the
  // orchestrator's session, so a worker has no Big Thing tab.
  const isWorker = useStore((s) => isWorkerIn(s, sessionId, s.sessions[sessionId]));
  // A local chat only talks: no helpers, Big Thing or Ultra-Review.
  const localChat = isLocalChat(session?.snapshot);
  const setSessionTab = useStore((s) => s.setSessionTab);
  useEffect(() => {
    if ((isWorker || localChat) && (tab === "odyssey" || tab === "ultrareview")) setSessionTab("transcript");
    if (localChat && tab === "agents") setSessionTab("transcript");
  }, [isWorker, localChat, tab, setSessionTab]);
  const cardImages = useMemo(
    () => (session ? assignImages(session.projection.cards, session.projection.toolCalls, workspaceRoot) : new Map<string, ImageRef[]>()),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [lastSequence, session?.projection.cards.length, workspaceRoot],
  );

  // Called before the early return so the hook order never changes; the
  // mic sits beside Send and its panel above the composer bar.
  const voice = useVoiceInput({
    target: sessionId,
    draft,
    input: composerRef,
    localOnly: session?.snapshot.provider === "local",
    disabled: !session || !!session.inFlightRequestId || fileDrop.uploading || session.projection.attachment !== "attached" || session.projection.process === "exited",
    onChange: (text) => { dismissSuggestion(); setDraft(sessionId, text); },
  });

  if (!session) {
    return (
      <section className="panel session-panel">
        <h2>{t("Session")}</h2>
        <p className="muted">{t("This session is no longer attached.")}</p>
      </section>
    );
  }

  const { projection, handle, inFlightRequestId, steerInFlight } = session;
  const title = sessionTitle(session, useStore.getState().records[session.workspaceId]);
  const configOptions = projection.configOptions ?? session.snapshot.configOptions;
  const busy = useStore.getState().busy;
  const active = projection.foreground === "running" || projection.foreground === "awaiting_user" || projection.foreground === "cancelling";
  const canSteer = active && !!projection.capabilities?.supportsSteering;
  const followUp = uiPrefs.followUp ?? "queue";
  const steerFirst = followUp === "steer" && canSteer;
  const sendKey = uiPrefs.enterSends ? "Enter" : "Shift+Enter";
  const hasInput = !!draft.trim() || attachments.length > 0 || mentions.length > 0;
  const canSend = !inFlightRequestId && !fileDrop.uploading && projection.attachment === "attached" && projection.process !== "exited";
  // Only a submission that went wrong is worth a line under the prompt.
  const lastSubmission = [...projection.submissions.entries()].filter(([, entry]) => entry.state === "rejected" || entry.state === "outcome_unknown").at(-1);
  const mediaOk = { image: projection.capabilities?.promptImage ?? false, audio: projection.capabilities?.promptAudio ?? false };
  const windowStart = Math.max(0, filteredCards.length - visible);
  hiddenAboveRef.current = windowStart;
  const shownCards = filteredCards.slice(windowStart);
  const transcriptGroups = groupCards(shownCards);
  const docPlaces = placeDocs(transcriptGroups, projection.toolCalls, [workspaceRoot, workspaceDisplay].filter(Boolean));

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (mention && mention.matches.length > 0) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setMention({ ...mention, index: Math.min(mention.matches.length - 1, mention.index + 1) });
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setMention({ ...mention, index: Math.max(0, mention.index - 1) });
        return;
      }
      if (event.key === "Tab" || event.key === "Enter") {
        event.preventDefault();
        pickMention(mention.matches[mention.index] ?? mention.matches[0] ?? "");
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        setMention(null);
        return;
      }
    }
    if (suggestionKey(event, suggestion, (text) => setDraft(sessionId, text), dismissSuggestion)) return;
    if (event.key === "Enter" && !event.nativeEvent.isComposing) {
      const sends = uiPrefs.enterSends ? !event.shiftKey : event.shiftKey;
      if (!sends) return;
      event.preventDefault();
      if (!active) {
        if (canSend && hasInput) sendAndFollow();
        return;
      }
      // While a turn runs the send key does the preferred follow-up, and
      // with ⌘ (Ctrl) held, the other one.
      const alternate = event.metaKey || event.ctrlKey;
      const wantsSteer = (followUp === "steer") !== alternate;
      if (wantsSteer && canSteer) void steer(sessionId);
      else if (canSend && hasInput) void enqueue(sessionId);
    }
  };

  // A goal's headline number belongs on the tab: it is the thing you check
  // without opening it.
  const odysseyView = useStore.getState().odyssey[sessionId];
  const odysseyLabel = odysseyView
    ? `Big Thing ${odysseyView.milestones.filter((m) => m.state === "verified").length}/${odysseyView.milestones.length}`
    : "Big Thing";
  // Only the views you watch stay in the bar; the rest live behind one menu
  // and the terminal behind one icon, so the bar reads at a glance.
  // Agents is a main tab again, second: delegated jobs and subagents are
  // things you watch while a turn runs, not something you go and look for.
  // Its label carries what is busy in it.
  const working = [...projection.inspector.agents.values()].filter((agent) => agent.status === "working" || agent.status === "starting").length;
  const jobsBusy = sessionJobs.filter((job) => job.status === "starting" || job.status === "running").length;
  const jobsWaiting = sessionJobs.filter((job) => job.status === "waiting").length;
  const agentsBusy = working + jobsBusy;
  const agentsLabel = `${t("Agents")}${agentsBusy > 0 ? ` · ${agentsBusy}` : ""}${jobsWaiting > 0 ? ` · ${t("{n} waiting", { n: jobsWaiting })}` : ""}`;
  const tabs: { id: typeof tab; label: string; waiting?: string }[] = [
    { id: "transcript", label: t("Conversation") },
    ...(localChat ? [] : [{ id: "agents" as const, label: agentsLabel }]),
    ...(isWorker || localChat
      ? []
      : [
          { id: "odyssey" as const, label: odysseyLabel, ...(docWaiting ? { waiting: t("A document is waiting for you in Big Thing") } : {}) },
        ]),
  ];

  return (
    <section className={`panel session-panel ${fileDrop.dropping ? "drop-target" : ""} ${quick ? "session-quick" : ""}`} {...(tab === "transcript" ? fileDrop.handlers : {})}>
      <>
      <header className="session-header">
        <h2
          title={[
            handle.id,
            t("process {process} · attachment {attachment} · turn {turn}", { process: projection.process, attachment: projection.attachment, turn: projection.foreground }),
            projection.capabilities
              ? `${projection.capabilities.agentName} ${projection.capabilities.agentVersion} · ACP v${projection.capabilities.protocolVersion} · ${projection.capabilities.supportsSteering ? t("steering") : t("no steering")}`
              : null,
            projection.usage ? t("context {used}/{size}", { used: projection.usage.used ?? "?", size: projection.usage.size ?? "?" }) : null,
            t("events {n} · seq {seq}", { n: projection.eventCount, seq: projection.lastSequence }),
          ]
            .filter(Boolean)
            .join("\n")}
        >
          {title} <span className="mono small muted">{handle.id}</span>
        </h2>
        {/* Nominal state is not worth a row of chips; only the states you would
            want to act on are shown, and the details stay on hover. */}
        {(projection.process !== "ready" || projection.attachment !== "attached" || projection.exit || projection.autonomous.size > 0) && (
          <div className="row wrap">
            {projection.process !== "ready" && <span className="chip chip-warn">{t("process: {state}", { state: projection.process })}</span>}
            {projection.attachment !== "attached" && <span className="chip chip-warn">{t("attachment: {state}", { state: projection.attachment })}</span>}
            {projection.autonomous.size > 0 && <span className="chip chip-active">{t("autonomous turns: {n}", { n: projection.autonomous.size })}</span>}
            {projection.exit && (
              <span className="chip chip-warn">
                {t("exited status {status}", { status: projection.exit.status ?? "?" })}
                {projection.exit.forced ? ` ${t("(forced)")}` : ""}
              </span>
            )}
          </div>
        )}
        {projection.snapshotNeeded && (
          <div className="banner banner-busy">
            {t("The event stream lagged; deltas were skipped.")}{" "}
            <button className="link" onClick={() => void refreshSnapshot(sessionId)} type="button">
              {t("refresh from snapshot and history")}
            </button>
          </div>
        )}
      </header>

      {!quick && <div className="tabs">
        {/* Only the real tabs are in the tablist; the trailing controls are a
            toggle and a menu, and claiming otherwise would mislead a reader
            using a screen reader. */}
        <div className="tablist" role="tablist">
          {tabs.map((item) => (
            <button
              aria-selected={tab === item.id}
              className={`tab ${tab === item.id ? "tab-on" : ""} ${item.id === "transcript" && active ? "tab-running" : ""}`}
              key={item.id}
              onClick={() => setTab(item.id)}
              role="tab"
              title={item.waiting}
              type="button"
            >
              {item.label}
              {item.waiting && <span aria-label={item.waiting} className="tab-dot" />}
            </button>
          ))}
        </div>
        <span className="tabs-spacer" />
        {/* The terminal is still a view (the command palette opens it); its
            place in the bar went to the commands left running in the
            background, which nothing else shows once a turn has ended. */}
        <BackgroundTasksButton sessionId={sessionId} />
        {/* Ultra-Review lives in the menu; a running one shows its phase on the trigger. */}
        {!IS_REMOTE && (
          <ViewsMenu
            badges={ultraReviewLabel.includes(" · ") ? { ultrareview: ultraReviewLabel.split(" · ").slice(1).join(" · ") } : {}}
            hide={isWorker || localChat ? ["ultrareview"] : []}
            onPick={setTab}
            tab={tab}
          />
        )}
      </div>}
      </>
      {active && <div aria-hidden="true" className="progress-line" />}
      {tab === "transcript" && (
        <>
          {/* Only rendered while searching, so the transcript keeps the
              height. Search opens with ⌘F and export lives in the top bar;
              earlier cards load on their own when the top is reached. */}
          {searchOpen && (
            <div className="transcript-tools">
              <input
                aria-label={t("Search transcript")}
                className="input"
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    setQuery("");
                    setSearchOpen(false);
                    composerRef.current?.focus();
                  }
                }}
                placeholder={t("Search transcript (Esc to close)")}
                ref={searchRef}
                value={query}
              />
              <span className="small muted">
                {t("{shown} of {total} entries", { shown: filteredCards.length, total: projection.cards.length })}
              </span>
            </div>
          )}
          <BigThingBand sessionId={sessionId} />
          <TeamChatBand sessionId={sessionId} />
          <div aria-busy={active} className="transcript" ref={transcriptRef}>
            <EarlierConversation sessionId={sessionId} />
            {transcriptGroups.map((group, index, groups) => (
              <Fragment key={group.kind === "single" ? group.card.key : group.key}>
              {group.kind === "single" ? (
                <CardView card={group.card} images={cardImages.get(group.card.key)} key={group.card.key} sessionId={sessionId} />
              ) : group.kind === "work" ? (
                <>
                  <ToolGroup
                    cards={group.cards}
                    key={group.key}
                    live={active && index === groups.length - 1}
                    renderCard={(card) => <CardView card={card} key={card.key} sessionId={sessionId} />}
                    renderDetail={(patch) => <ToolDetail patch={patch} provider={session.snapshot.provider} workspaceId={session.workspaceId} />}
                    sessionId={sessionId}
                  />
                  {/* Images the folded tools made or looked at stay in view
                      under the run, not hidden inside it. */}
                  {(() => {
                    const images = group.cards.flatMap((card) => cardImages.get(card.key) ?? []);
                    return images.length > 0 ? <CardImages images={images} workspaceId={session.workspaceId} /> : null;
                  })()}
                </>
              ) : (
                <details className="runtime-group" key={group.key}>
                  <summary className="small muted">
                    {t("runtime · {n} events · latest: {text}", { n: group.cards.length, text: (group.cards.at(-1) as { text: string }).text.slice(0, 120) })}
                  </summary>
                  {group.cards.map((card) => (
                    <CardView card={card} key={card.key} sessionId={sessionId} />
                  ))}
                </details>
              )}
              {group.kind === "single" &&
                group.card.kind === "message" &&
                group.card.message.role === "agent" &&
                apksNamedIn(messageText(group.card), workspaceRoot).map((path) => <ApkCard key={`apk|${path}`} path={path} />)}
              {docPlaces.get(index)?.map((doc) => (
                <DocCard key={`doc|${doc.path}`} relative={doc.path} sessionId={sessionId} verb={doc.verb} version={doc.version} workspaceId={session.workspaceId} />
              ))}
              </Fragment>
            ))}
            <PendingPrompt sessionId={sessionId} />
            {/* What this session has changed on disk, at the end of the
                reading order so it is the last thing before the composer. */}
            {projection.cards.length > 0 && <CodeChangesCard refreshKey={projection.cards.length} sessionId={sessionId} workspaceId={session.workspaceId} />}
            {observedImages.length > 0 && (
              // Most of these already appear inline where the agent produced
              // them, so this catch-all stays folded: it is a backstop for
              // files that never made it into the transcript, not a gallery.
              <details className="card observed-images">
                <summary className="small muted">
                  {observedImages.length === 1
                    ? t("{n} image appeared in output/imagegen during this session (observed files)", { n: observedImages.length })
                    : t("{n} images appeared in output/imagegen during this session (observed files)", { n: observedImages.length })}
                  <span className="link small observed-images-open" onClick={(event) => event.stopPropagation()} role="none">
                    <button className="link small" onClick={() => setTab("images")} type="button">
                      {t("open Images tab")}
                    </button>
                  </span>
                </summary>
                <div className="inline-images">
                  {observedImages.map((relative) => (
                    <InlineImage key={relative} relative={relative} workspaceId={session.workspaceId} />
                  ))}
                </div>
              </details>
            )}
            {query && filteredCards.length === 0 && <p className="muted">{t("No entries match.")}</p>}
          </div>
        </>
      )}
      {tab === "files" && <FilesPane workspaceId={session.workspaceId} />}
      {tab === "changes" && <ChangesPane isGit={inspection?.isGitRepository ?? false} sessionId={sessionId} workspaceId={session.workspaceId} />}
      {tab === "terminal" && <TerminalPane workspaceId={session.workspaceId} />}
      {tab === "agents" && <AgentsPane sessionId={sessionId} />}
      {tab === "context" && <ContextPane sessionId={sessionId} />}
      {tab === "artifacts" && <ArtifactsPane sessionId={sessionId} />}
      {tab === "images" && <ImagesPane sessionId={sessionId} />}
      {tab === "odyssey" && <OdysseyPane sessionId={sessionId} />}
      {tab === "ultrareview" && <UltraReviewPane sessionId={sessionId} />}
      <footer className="composer">
        {/* Between the transcript and the prompt, so anything still running
            stays visible however far the transcript has scrolled. */}
        <ActivityBar onOpenAgents={() => setTab("agents")} sessionId={sessionId} />
        {projection.plan && <PlanBar active={active} key={projection.plan.content.id} plan={projection.plan.content} />}
        {quick && <TemporaryChatNote local={session.snapshot.provider === "local"} workspaceId={session.workspaceId} />}
        {/* The Big Thing view has no use for a prompt box: the run submits its
            own turns. The activity strip above stays, because background work
            outliving a turn is exactly what it is for. */}
        {tab !== "odyssey" && tab !== "ultrareview" && (
        <>
        <QueueStrip active={active} canSteer={canSteer} queue={projection.queue} sessionId={sessionId} />
        {!isWorker && <QuotaRecovery sessionId={sessionId} />}
        {!isWorker && <ContinuityNotice sessionId={sessionId} />}
        <NestedBanner sessionId={sessionId} />
        <NestedReportsStrip sessionId={sessionId} />
        <div className="composer-card">
        {fileDrop.uploading && <span className="small muted" role="status">{t("Reading files…")}</span>}
        {fileDrop.dropping && <span className="small" role="status">{t("Drop files to attach them")}</span>}
        <AttachmentTiles files={attachments} onRemove={(id) => removeAttachment(sessionId, id)} warning={mediaOk.image ? undefined : t("runtime did not advertise image prompts")} />
        {(attachments.some((a) => a.kind !== "image") || mentions.length > 0) && (
          <div className="attachment-strip">
            {mentions.map((m, index) => (
              <span
                className="attachment-chip"
                key={`${m.relativePath}-${index}`}
                title={m.mode.mode === "path_reference" ? t("The agent receives an environment-local path and reads the file itself.") : t("The file content is copied into the prompt with its path and hash.")}
              >
                <span className="mono small">@{m.relativePath}</span>
                <button
                  className="link small"
                  onClick={() => updateMention(sessionId, index, { ...m, mode: m.mode.mode === "path_reference" ? { mode: "copied_content" } : { mode: "path_reference" } })}
                  type="button"
                >
                  {m.mode.mode === "path_reference" ? t("as path") : `${t("copied")}${m.mode.startLine ? ` ${m.mode.startLine}-${m.mode.endLine ?? ""}` : ""}`}
                </button>
                <button aria-label={t("remove mention {path}", { path: m.relativePath })} className="link small" onClick={() => removeMention(sessionId, index)} type="button">
                  ×
                </button>
              </span>
            ))}
            {attachments.filter((a) => a.kind !== "image").map((a) => (
              <span className={`attachment-chip${a.kind === "document" ? " attachment-chip-document" : ""}`} key={a.id} title={`${a.mime} · ${a.bytes} bytes · ${a.id.slice(0, 12)}`}>
                <span className="small">
                  {a.name}
                  <span className="muted">
                    {" "}
                    · {bytesLabel(a.bytes)}
                  </span>
                </span>
                {a.kind === "audio" && !mediaOk.audio && <span className="chip small chip-warn">{t("runtime did not advertise audio prompts")}</span>}
                <DocumentWarnings attachment={a} />
                <button aria-label={t("remove attachment {name}", { name: a.name })} className="link small" onClick={() => removeAttachment(sessionId, a.id)} type="button">
                  ×
                </button>
              </span>
            ))}
          </div>
        )}
        <div className="composer-wrap">
          {mention && (
            <div aria-label={t("Mention a file")} className="mention-popover" role="listbox">
              <div className="row wrap small" style={{ padding: "4px 8px" }}>
                <span className="muted">{t("Mention @{token}", { token: mention.token })}</span>
                <label className="check small">
                  <input checked={mention.copy} onChange={(e) => setMention({ ...mention, copy: e.target.checked })} type="checkbox" /> {t("copy content into the prompt (default: path reference)")}
                </label>
                {mention.truncated && <span className="muted">{t("more matches; keep typing")}</span>}
              </div>
              <ul className="mention-list">
                {mention.matches.length === 0 && <li className="mention-item muted small">{t("No files match.")}</li>}
                {mention.matches.map((path, i) => (
                  <li
                    aria-selected={i === mention.index}
                    className={`mention-item mono small ${i === mention.index ? "mention-item-on" : ""}`}
                    key={path}
                    onClick={() => pickMention(path)}
                    onMouseEnter={() => setMention({ ...mention, index: i })}
                    role="option"
                  >
                    {path}
                  </li>
                ))}
              </ul>
            </div>
          )}
          <textarea
            aria-label={t("Prompt")}
            className="textarea"
            onChange={(event) => { dismissSuggestion(); setDraft(sessionId, event.target.value); }}
            onKeyDown={onKeyDown}
            onPaste={fileDrop.onPaste}
            aria-describedby={suggestion ? "reply-suggestion-hint" : undefined}
            placeholder={suggestion || (
              active
                ? canSteer
                  ? steerFirst
                    ? t("Steer this turn ({key}), or queue for the next (⌘{key}). Type @ to mention a file.", { key: sendKey })
                    : t("Queue for the next turn ({key}), or steer this one (⌘{key}). Type @ to mention a file.", { key: sendKey })
                  : t("Queue for the next turn ({key}). Type @ to mention a file.", { key: sendKey })
                : uiPrefs.enterSends
                  ? t("Enter to send | Shift + Enter for newline")
                  : t("Shift + Enter to send | Enter for newline")
            )}
            ref={composerRef}
            rows={1}
            value={draft}
          />
        </div>
        {suggestion && <span className="small muted" id="reply-suggestion-hint">{t("Tab to accept · Esc to dismiss")}</span>}
        {voice.panel}
        <div className="composer-row">
          <button
            aria-label={t("Attach files")}
            className="icon-button"
            disabled={!canSend}
            onClick={() =>
              api
                .attachmentPick()
                .then((snapshots) => addAttachments(sessionId, snapshots))
                .catch(setError)
            }
            title={t("Attach images, audio, Markdown, JSON, TXT, DOCX or PDF (8 files, 10 MiB each, 20 MiB total). Type @ to mention a file.")}
            type="button"
          >
            <IconPaperclip />
          </button>
          <ContextRing sessionId={sessionId} />
          <ConfigPickers configOptions={configOptions} disabled={projection.process === "exited" || busy !== null} sessionId={sessionId} />
          {!configOptions && <span className="chip small">{t("the account's default model")}</span>}
          {!localChat && !quick && <TeamChip disabled={projection.process === "exited"} sessionId={sessionId} />}
          <PendingLocalResources sessionId={sessionId} />
          {session.snapshot.provider === "local" && <LocalBadge configOptions={configOptions} localChat={localChat} sessionId={sessionId} />}
          <span className="composer-spacer" />
          {quick && <TemporaryChatButton workspaceId={session.workspaceId} />}
          {active && (
            <button aria-label={t("Cancel turn")} className="icon-button" onClick={() => void cancel(sessionId)} title={t("Cancel the current turn")} type="button">
              <IconSquare />
            </button>
          )}
          {voice.mic}
          {active ? (
            <>
              {canSteer && (
                <button
                  className={`send-button ${steerFirst ? "" : "send-secondary"}`}
                  disabled={steerInFlight || !draft.trim()}
                  onClick={() => void steer(sessionId)}
                  title={t("Send into the running turn now ({key})", { key: steerFirst ? sendKey : `⌘${sendKey}` })}
                  type="button"
                >
                  {t("Steer")}
                </button>
              )}
              <button
                className={`send-button ${steerFirst ? "send-secondary" : ""}`}
                disabled={!canSend || !hasInput}
                onClick={() => void enqueue(sessionId)}
                title={t("Send when the running turn is over ({key})", { key: steerFirst ? `⌘${sendKey}` : sendKey })}
                type="button"
              >
                {t("Queue")} <IconArrowUp size={14} />
              </button>
            </>
          ) : (
            <button aria-label={t("Send")} className="send-button send-round" disabled={!canSend || !hasInput} onClick={sendAndFollow} title={t("Send")} type="button">
              <IconArrowUp size={16} />
            </button>
          )}
        </div>
        </div>
        <div className="row wrap composer-meta">
          {lastSubmission && (
            <span className="small muted">
              {t("last submission {id}: {state}", { id: String(lastSubmission[0]).slice(0, 8), state: String(lastSubmission[1].state).replace("_", " ") })}
              {lastSubmission[1].message ? ` (${lastSubmission[1].message})` : ""}
            </span>
          )}
          {[...projection.steers.entries()].slice(-1).map(([id, state]) => (
            <span className="small muted" key={id}>
              {t("steer {id}: {state}", { id, state: state.replace("_", " ") })}
            </span>
          ))}
        </div>
        </>
        )}
      </footer>
    </section>
  );
}
