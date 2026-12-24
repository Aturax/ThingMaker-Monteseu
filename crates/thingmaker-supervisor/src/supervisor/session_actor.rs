//! The session actor: one task owning one agent attachment.
//!
//! The actor is the single owner of the transport, the reducer, the tool-call
//! projection and the event sequence. Requests to the agent run as spawned
//! tasks so the loop never stops draining incoming traffic; their results
//! re-enter the loop as internal messages and are applied in order. Text
//! chunks are coalesced at about 30 Hz and flushed before every non-text
//! transition, command reply and shutdown (F02).
//!
//! Bootstrap: `initialize` -> `session/new` | `session/load` (which replays
//! the session as updates before it answers). Replay updates are published
//! while the load request is pending, so history is visible before the
//! attachment is reported `Attached`.
//!
//! Every provider is ACP here. `session/prompt` answers when the turn is
//! over, with its `stopReason`; the prompt reaching the agent's input is the
//! acceptance.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, RwLock},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{broadcast, mpsc, oneshot},
    time::{self, Instant},
};

use super::{
    events::{EventEnvelope, EventSubscription, SessionEvent, SteerState},
    state::{
        AttachmentState, DetachedCallState, ProcessState, SessionReducer, SubmissionState,
        TurnEffect, TurnInput, TurnKind, TurnPhase,
    },
};
use crate::{
    acp::{
        ClientIdentity,
        capabilities::{self, CapabilitySnapshot},
        errors,
        launch::{self, LaunchTarget},
        updates::{AvailableCommand, ContentBlock, MessageUpdate, SessionUpdate, ToolPatch, cap_chars, decode_update},
    },
    agents::{AgentLaunch, Provider, claude, codex},
    delegation::AccountKey,
    error::{DesktopError, ErrorCode, RateLimit},
    quota_fallback::{QuotaFallbackMode, Wanted},
    ids::{DecimalId, SessionHandle},
    security::EnvironmentProfile,
    transport::{ExitInfo, Incoming, RequestId, TransportError, jsonrpc, limits},
};

use super::{
    background::{self, BackgroundTask, BackgroundTaskState},
    chat_quota::{self, ChatBranch, ChatQuota, QuotaContinuation, Switch},
    connection::Connection,
};

/// Envelopes retained per actor for history replay. Beyond this the oldest
/// are dropped and `Snapshot::history_dropped` reports the gap.
pub const HISTORY_LIMIT: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    pub control: Duration,
    pub resume_inactivity: Duration,
    /// Ceiling on one turn (`session/prompt`) and on a `session/load`
    /// replay. Progress inside a replay is policed separately by
    /// `resume_inactivity`.
    pub turn: Duration,
    /// A running turn with nothing happening for this long is cancelled; a
    /// tool call in flight counts as something happening.
    pub turn_inactivity: Duration,
    pub shutdown: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            control: limits::CONTROL_REQUEST_TIMEOUT,
            resume_inactivity: limits::RESUME_INACTIVITY_TIMEOUT,
            turn: limits::TURN_TIMEOUT,
            turn_inactivity: limits::TURN_INACTIVITY_TIMEOUT,
            shutdown: limits::SHUTDOWN_BUDGET,
        }
    }
}

/// Runs, off the actor loop, before each `session/prompt` is written, with
/// the agent's session id. The prompt waits for it, so whatever it records
/// (the desktop's per-prompt file snapshot) sees the tree before the turn
/// can touch it.
#[derive(Clone)]
pub struct BeforePrompt(pub Arc<dyn Fn(&str) + Send + Sync>);

impl std::fmt::Debug for BeforePrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BeforePrompt")
    }
}

#[derive(Debug, Clone)]
pub struct SessionActorConfig {
    pub target: LaunchTarget,
    pub launch: AgentLaunch,
    /// Account fixed by the host at attachment creation, not a live global setting.
    pub account_id: Option<String>,
    /// Whether the host handed this attachment a team to lead (its own
    /// `team` server). The snapshot says so.
    pub leads_team: bool,
    pub environment: EnvironmentProfile,
    pub client: ClientIdentity,
    pub timeouts: Timeouts,
    pub attachment_generation: u64,
    pub event_capacity: usize,
    /// ACP `mcpServers` for `session/new` and `session/load`: the session's
    /// own servers (the ThingMaker one, for an orchestrator), never the user's
    /// configuration files.
    pub mcp_servers: Vec<Value>,
    /// Opens the session as a copy of this one (ACP `session/fork`), with its
    /// whole conversation as context, instead of a fresh `session/new`.
    pub fork_from: Option<String>,
    /// With `fork_from`, the message the copy ends at (the agent's own
    /// message id); `None` copies the whole conversation.
    pub fork_at: Option<String>,
    pub before_prompt: Option<BeforePrompt>,
    /// Present only on ordinary chat attachments.
    pub chat_quota: Option<ChatQuota>,
    pub quota_continuation: Option<QuotaContinuation>,
    /// Keeps generated skill-only plugins alive for this actor's lifetime.
    pub builtin_web: bool,
    pub resource_files: Option<Arc<tempfile::TempDir>>,
    /// Dropping the last actor configuration closes its local team endpoint.
    #[cfg(windows)]
    pub local_team_lifetime: Option<Arc<tokio::sync::oneshot::Sender<()>>>,
    /// Closing the control pipe stops the Windows stdio bridge and its children.
    pub local_mcp_bridge: Option<Arc<tokio::process::ChildStdin>>,
}

impl SessionActorConfig {
    /// Resuming or starting fresh is the launch's to say
    /// ([`AgentLaunch::is_resume`]): a resume is `session/load` with the id
    /// the agent gave out, and that id is already on the options.
    pub fn new(target: LaunchTarget, launch: AgentLaunch) -> Self {
        Self {
            target,
            launch,
            account_id: None,
            leads_team: false,
            environment: EnvironmentProfile::trusted_local(),
            client: ClientIdentity::default(),
            timeouts: Timeouts::default(),
            attachment_generation: 1,
            event_capacity: 4096,
            mcp_servers: Vec::new(),
            fork_from: None,
            fork_at: None,
            before_prompt: None,
            chat_quota: None,
            quota_continuation: None,
            builtin_web: false,
            resource_files: None,
            #[cfg(windows)]
            local_team_lifetime: None,
            local_mcp_bridge: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum SubmissionOutcome {
    Accepted,
    Rejected { error: DesktopError },
    OutcomeUnknown { error: DesktopError },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum SteerOutcome {
    Accepted { message_id: String },
    Rejected { error: DesktopError },
    OutcomeUnknown { error: DesktopError },
}

/// Prompts one session holds at most, waiting for the running turn.
pub const QUEUE_LIMIT: usize = 20;

/// The bytes of composer state a queued prompt may carry back for editing.
pub const QUEUE_RESTORE_LIMIT_BYTES: usize = 16 * 1024;

/// A prompt held until the running turn is over.
///
/// The blocks are built exactly as a submit builds them; the queue only
/// decides *when* they go. `restore` is the client's own description of the
/// composer the prompt came from (its attachments and mentions), carried
/// verbatim and handed back when the prompt is taken out to be edited, so
/// editing works from any window or from the phone.
#[derive(Debug, Clone)]
pub struct QueuedPrompt {
    pub id: String,
    pub text: String,
    pub blocks: Vec<Value>,
    pub restore: Value,
}

impl QueuedPrompt {
    fn view(&self) -> QueuedPromptView {
        let typed = usize::from(!self.text.trim().is_empty());
        QueuedPromptView {
            id: self.id.clone(),
            text: self.text.clone(),
            extras: self.blocks.len().saturating_sub(typed),
            restore: self.restore.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedPromptView {
    pub id: String,
    pub text: String,
    /// Blocks besides the typed text: mentioned files and media.
    pub extras: usize,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub restore: Value,
}

/// The queue as the interface shows it. Published whole on every change: it
/// is at most [`QUEUE_LIMIT`] short entries.
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    pub items: Vec<QueuedPromptView>,
    /// Why the queue stopped sending by itself: the turn before did not
    /// finish well, and the next prompt was probably written for a turn that
    /// did. `None` while it flows.
    pub paused: Option<String>,
    /// The queued prompt on its way to the agent now.
    pub sending: Option<String>,
}

impl QueueView {
    /// Whether the queue is about to start a turn of its own: something is
    /// on its way, or waiting with nothing to stop it. Anyone else who would
    /// prompt the session waits while this holds.
    pub fn holds_next_turn(&self) -> bool {
        self.sending.is_some() || (!self.items.is_empty() && self.paused.is_none())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum QueueOp {
    /// Takes a prompt out, to drop it or to edit it.
    Remove { id: String },
    Move { id: String, index: usize },
    /// Into the running turn when the agent can steer; otherwise the turn is
    /// cancelled and this prompt goes next, whatever the turn ended as.
    SendNow { id: String },
    /// Lets a paused queue flow again, starting now if the session is idle.
    Resume,
    Clear,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueReply {
    /// The prompt a `Remove` took out, with its `restore`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<QueuedPromptView>,
    pub queue: QueueView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum EnqueueOutcome {
    /// Held for after the running turn, at this position (1-based).
    Queued { position: usize },
    /// Nothing was running, so it went straight to the agent.
    Sent,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub handle: SessionHandle,
    /// Which provider this attachment runs on. The renderer reads it to know
    /// which account a turn is charged to and which transcript to look in.
    pub provider: Provider,
    pub account_id: Option<String>,
    /// Whether this attachment has the tools to lead a team. A session
    /// without them cannot be given one while it runs.
    pub leads_team: bool,
    pub web_available: bool,
    /// The agent's own id for the session, once `session/new` has answered.
    pub agent_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_continuation: Option<QuotaContinuation>,
    pub process: ProcessState,
    pub attachment: AttachmentState,
    pub capabilities: Option<CapabilitySnapshot>,
    pub foreground: TurnPhase,
    pub autonomous_turns: Vec<i64>,
    pub detached_calls: BTreeMap<String, DetachedCallState>,
    pub tool_calls: BTreeMap<String, ToolPatch>,
    /// Commands the agent left running in the background, oldest first.
    pub background_tasks: Vec<BackgroundTask>,
    pub config_options: Value,
    pub available_commands: Vec<AvailableCommand>,
    pub pending_steers: Vec<String>,
    pub queue: QueueView,
    pub last_sequence: DecimalId,
    /// Sequence of the oldest retained event; events before it are gone.
    pub history_start: DecimalId,
    pub history_dropped: u64,
    pub exit: Option<ExitInfo>,
}

type Reply<T> = oneshot::Sender<Result<T, DesktopError>>;

enum Command {
    Submit {
        request_id: String,
        blocks: Vec<Value>,
        reply: Reply<SubmissionOutcome>,
    },
    Steer {
        blocks: Vec<Value>,
        reply: Reply<SteerOutcome>,
    },
    Enqueue {
        prompt: QueuedPrompt,
        reply: Reply<EnqueueOutcome>,
    },
    Queue {
        op: QueueOp,
        reply: Reply<QueueReply>,
    },
    Cancel {
        reply: Reply<()>,
    },
    SetConfigOption {
        config_id: String,
        value: Value,
        reply: Reply<Value>,
    },
    Snapshot {
        reply: oneshot::Sender<Snapshot>,
    },
    StopBackground {
        task_id: String,
        reply: Reply<()>,
    },
    BackgroundTasks {
        reply: oneshot::Sender<Vec<BackgroundTask>>,
    },
    History {
        after: u64,
        limit: usize,
        reply: oneshot::Sender<Vec<Arc<EventEnvelope>>>,
    },
    Stop {
        reply: Reply<ExitInfo>,
    },
}

enum Internal {
    QuotaSelected { request_id: String, result: Result<Option<Switch>, DesktopError> },
    InitializeResult(u64, Result<Value, TransportError>),
    AttachResult(u64, Result<Value, TransportError>),
    PromptWritten {
        request_id: String,
    },
    PromptResult {
        request_id: String,
        result: Result<Value, TransportError>,
    },
    SteerResult {
        message_id: String,
        result: Result<Value, TransportError>,
        reply: Option<Reply<SteerOutcome>>,
    },
    StopBackgroundResult {
        task_id: String,
        result: Result<Value, TransportError>,
        reply: Reply<()>,
    },
    SetConfigResult {
        result: Result<Value, TransportError>,
        reply: Reply<Value>,
    },
    Stopped {
        exit: ExitInfo,
        reply: Reply<ExitInfo>,
    },
    /// A background command's output file says how it ended.
    BackgroundEnded {
        task_id: String,
        state: BackgroundTaskState,
        exit_code: Option<i64>,
        ending: String,
        ended_at_unix_ms: i64,
    },
}

/// Handle to a running session actor. Cloning shares the same actor.
#[derive(Clone)]
pub struct SessionActor {
    handle: SessionHandle,
    account_id: Option<String>,
    native_id: Arc<RwLock<Option<String>>>,
    commands: mpsc::Sender<Command>,
    events: broadcast::Sender<Arc<EventEnvelope>>,
    /// Ollama endpoint and exact served name, retained until explicit stop.
    local_model: Option<(String, String)>,
}

impl std::fmt::Debug for SessionActor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionActor").field("handle", &self.handle).finish()
    }
}

impl SessionActor {
    /// Launches the agent, negotiates ACP and attaches the session. Returns
    /// only after the attachment is ready or has failed with a typed error.
    pub async fn open(mut config: SessionActorConfig) -> Result<SessionActor, DesktopError> {
        // A Gemini attachment handed session-local MCP servers has to be on
        // native ACP: the stream-json bridge cannot forward them. The host
        // hands one only to a Gemini session that leads a team; this keeps
        // the transport and the servers from disagreeing.
        if !config.mcp_servers.is_empty()
            && let AgentLaunch::Gemini(options) = &mut config.launch
        {
            // A worker's private home carries its servers itself; ACP would
            // run on the home its launch was not checked for.
            if options.member_home.is_some() {
                return Err(DesktopError::unsupported("A Gemini worker with custom resources takes its MCP servers from its own folder"));
            }
            options.native_acp = true;
        }
        let account_id = config.account_id.clone();
        let launch = config.launch.clone();
        let session_id = launch.session_id();
        let mut environment = config.environment.clone();
        for (name, value) in launch.environment() {
            environment = environment.with_set(name, value);
        }
        if let Some((name, value)) = task_list_switch(&launch) {
            environment = environment.with_set(name, value);
        }
        let spec = launch::launch_spec(&config.target, launch.arguments(), launch.root(), &environment, std::env::vars());
        let local_model = match &launch {
            // An image model is not Ollama's: there is nothing to release.
            AgentLaunch::Claude(options) => options.local.as_ref().and_then(|local| {
                use crate::agents::local::{LocalKind, ollama};
                let variable = match local.kind {
                    LocalKind::Chat => ollama::ADDRESS_ENV,
                    LocalKind::Agent => "ANTHROPIC_BASE_URL",
                    LocalKind::Image => return None,
                };
                Some((ollama::local_address(spec.env.get(variable).map(String::as_str)), local.served.clone()))
            }),
            AgentLaunch::Codex(options) if options.local => options.model.clone().map(|model| (crate::agents::local::ollama::address(), model)),
            _ => None,
        };
        let generation = config.attachment_generation;
        let (transport, incoming) = Connection::spawn(&launch, spec, generation)
            .await
            .map_err(errors::map_transport_error)?;
        let handle = SessionHandle {
            id: session_id.clone(),
            attachment_generation: DecimalId(generation),
        };
        let (events_tx, _) = broadcast::channel(config.event_capacity.max(16));
        let (commands_tx, commands_rx) = mpsc::channel(64);
        let (internal_tx, internal_rx) = mpsc::channel(256);
        let (ready_tx, ready_rx) = oneshot::channel();

        let native_id = Arc::new(RwLock::new(None));
        let state = ActorState {
            handle: handle.clone(),
            config: config.clone(),
            launch,
            transport,
            events: events_tx.clone(),
            internal: internal_tx,
            sequence: DecimalId(0),
            process: ProcessState::Starting,
            attachment: AttachmentState::New,
            capabilities: None,
            reducer: SessionReducer::new(generation),
            expected_session_id: session_id,
            agent_session_id: None,
            native_id: Arc::clone(&native_id),
            quota_attempt: None,
            quota_pending: None,
            quota_rotation: None,
            replacement_incoming: None,
            branch_start: DecimalId(0),
            bootstrap_epoch: 0,
            quota_echo_prefix: None,
            tool_calls: BTreeMap::new(),
            detached: BTreeMap::new(),
            background: BTreeMap::new(),
            background_watches: BTreeMap::new(),
            config_options: Value::Array(Vec::new()),
            available_commands: Vec::new(),
            pending_steers: BTreeSet::new(),
            open_tools: BTreeSet::new(),
            submitted_prompts: BTreeMap::new(),
            echo: None,
            steer_echoes: BTreeMap::new(),
            steer_blocks: BTreeMap::new(),
            message_run: None,
            message_serial: 0,
            pending_submits: BTreeMap::new(),
            queue: VecDeque::new(),
            queue_paused: None,
            spent_until: None,
            queue_sending: None,
            queue_jump: false,
            queue_steers: BTreeMap::new(),
            pending_chunk: None,
            chunk_deadline: None,
            last_progress: Instant::now(),
            history: std::collections::VecDeque::new(),
            history_dropped: 0,
            ready: Some(ready_tx),
            exit: None,
            exited_emitted: false,
            stopping: false,
        };
        tokio::spawn(run_loop(state, commands_rx, incoming, internal_rx));

        match ready_rx.await {
            Ok(Ok(())) => Ok(SessionActor {
                handle,
                account_id,
                native_id,
                commands: commands_tx,
                events: events_tx,
                local_model,
            }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(DesktopError::not_ready("session actor stopped during startup")),
        }
    }

    pub fn account_id(&self) -> Option<&str> {
        self.account_id.as_deref()
    }

    pub fn current_native_id(&self) -> Option<String> {
        self.native_id.read().ok()?.clone()
    }

    pub fn handle(&self) -> &SessionHandle {
        &self.handle
    }

    pub fn subscribe(&self) -> EventSubscription {
        EventSubscription::new(self.events.subscribe(), self.handle.clone())
    }

    async fn send<T>(&self, build: impl FnOnce(Reply<T>) -> Command) -> Result<T, DesktopError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.commands
            .send(build(reply_tx))
            .await
            .map_err(|_| DesktopError::not_ready("session actor has stopped"))?;
        reply_rx
            .await
            .map_err(|_| DesktopError::not_ready("session actor dropped the reply"))?
    }

    /// Submits a new prompt. Resolves at acceptance, rejection or uncertainty;
    /// completion arrives later as `Turn` events.
    pub async fn submit(
        &self,
        request_id: impl Into<String>,
        blocks: Vec<Value>,
    ) -> Result<SubmissionOutcome, DesktopError> {
        let request_id = request_id.into();
        self.send(|reply| Command::Submit {
            request_id,
            blocks,
            reply,
        })
        .await
    }

    pub async fn submit_text(
        &self,
        request_id: impl Into<String>,
        text: &str,
    ) -> Result<SubmissionOutcome, DesktopError> {
        self.submit(request_id, vec![json!({ "type": "text", "text": text })])
            .await
    }

    /// Steers the current turn: the input is injected into the turn that is
    /// running rather than queued as the next one ([`capabilities::STEER_METHOD`]).
    pub async fn steer(&self, blocks: Vec<Value>) -> Result<SteerOutcome, DesktopError> {
        self.send(|reply| Command::Steer { blocks, reply }).await
    }

    pub async fn steer_text(&self, text: &str) -> Result<SteerOutcome, DesktopError> {
        self.steer(vec![json!({ "type": "text", "text": text })]).await
    }

    /// Holds a prompt for after the running turn, or sends it at once when
    /// nothing is running. The queue sends by itself when a turn succeeds and
    /// pauses when one does not.
    pub async fn enqueue(&self, prompt: QueuedPrompt) -> Result<EnqueueOutcome, DesktopError> {
        self.send(|reply| Command::Enqueue { prompt, reply }).await
    }

    pub async fn enqueue_text(&self, id: impl Into<String>, text: &str) -> Result<EnqueueOutcome, DesktopError> {
        let prompt = QueuedPrompt { id: id.into(), text: text.to_string(), blocks: vec![text_block(text)], restore: Value::Null };
        self.enqueue(prompt).await
    }

    pub async fn queue(&self, op: QueueOp) -> Result<QueueReply, DesktopError> {
        self.send(|reply| Command::Queue { op, reply }).await
    }

    pub async fn cancel(&self) -> Result<(), DesktopError> {
        self.send(|reply| Command::Cancel { reply }).await
    }

    pub async fn set_config_option(
        &self,
        config_id: impl Into<String>,
        value: Value,
    ) -> Result<Value, DesktopError> {
        let config_id = config_id.into();
        self.send(|reply| Command::SetConfigOption {
            config_id,
            value,
            reply,
        })
        .await
    }

    /// Events with sequence greater than `after`, oldest first, from the
    /// actor's bounded in-memory history. Used to rebuild a projection after
    /// resume replay, a lagging subscription or a renderer restart (REC-04).
    pub async fn history(&self, after: u64, limit: usize) -> Result<Vec<Arc<EventEnvelope>>, DesktopError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.commands
            .send(Command::History { after, limit, reply: reply_tx })
            .await
            .map_err(|_| DesktopError::not_ready("session actor has stopped"))?;
        reply_rx
            .await
            .map_err(|_| DesktopError::not_ready("session actor dropped the history reply"))
    }

    /// Stops only the selected task, leaving the parent turn running.
    pub async fn stop_background(&self, task_id: String) -> Result<(), DesktopError> {
        self.send(|reply| Command::StopBackground { task_id, reply }).await
    }

    /// The commands this session's agent left running in the background,
    /// running or ended, oldest first.
    pub async fn background_tasks(&self) -> Result<Vec<BackgroundTask>, DesktopError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.commands
            .send(Command::BackgroundTasks { reply: reply_tx })
            .await
            .map_err(|_| DesktopError::not_ready("session actor has stopped"))?;
        reply_rx.await.map_err(|_| DesktopError::not_ready("session actor has stopped"))
    }

    pub async fn snapshot(&self) -> Result<Snapshot, DesktopError> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.commands
            .send(Command::Snapshot { reply: reply_tx })
            .await
            .map_err(|_| DesktopError::not_ready("session actor has stopped"))?;
        reply_rx
            .await
            .map_err(|_| DesktopError::not_ready("session actor dropped the snapshot"))
    }

    /// Cancels active work, closes the session and terminates the agent
    /// within the shutdown budget, then releases its local model from memory.
    pub async fn stop(&self) -> Result<ExitInfo, DesktopError> {
        let exit = self.send(|reply| Command::Stop { reply }).await?;
        if let Some((address, model)) = self.local_model.clone() {
            // The process must be gone before unloading, so an in-flight
            // request cannot load the model straight back into memory.
            let result = tokio::task::spawn_blocking(move || {
                crate::agents::local::ollama::Ollama::new(&address).unload(&model)
            }).await;
            match result {
                Ok(Ok(())) => {},
                error => tracing::warn!(?error, "session stopped but its local model could not be unloaded"),
            }
        }
        Ok(exit)
    }
}

struct QuotaAttempt {
    id: String,
    wanted: Wanted,
    account: AccountKey,
    blocks: Vec<Value>,
    retried: bool,
    activity: bool,
    stream_intact: bool,
    signal: Option<RateLimit>,
}

impl QuotaAttempt {
    fn can_retry(&self, typed_refusal: bool, cancelling: bool) -> bool {
        typed_refusal && !self.retried && !self.activity && self.stream_intact && !cancelling
    }
}

enum QuotaResult {
    Unchanged,
    Retrying,
    Failed { error: DesktopError, handoff: Option<AccountKey>, retry_safe: bool },
}

struct PendingQuotaPrompt {
    session_id: String,
    id: String,
    blocks: Vec<Value>,
    reply: Option<Reply<SubmissionOutcome>>,
    retried: bool,
}

struct Rotation {
    prompt: PendingQuotaPrompt,
    from_account: String,
    switch: Switch,
    transcript: String,
    previous: PreviousAttachment,
}

struct PreviousAttachment {
    transport: Connection,
    incoming: Option<mpsc::Receiver<Incoming>>,
    launch: AgentLaunch,
    process: ProcessState,
    capabilities: Option<CapabilitySnapshot>,
    config_options: Value,
    commands: Vec<AvailableCommand>,
}

struct ActorState {
    handle: SessionHandle,
    config: SessionActorConfig,
    launch: AgentLaunch,
    transport: Connection,
    events: broadcast::Sender<Arc<EventEnvelope>>,
    internal: mpsc::Sender<Internal>,
    sequence: DecimalId,
    process: ProcessState,
    attachment: AttachmentState,
    capabilities: Option<CapabilitySnapshot>,
    reducer: SessionReducer,
    expected_session_id: String,
    agent_session_id: Option<String>,
    native_id: Arc<RwLock<Option<String>>>,
    quota_attempt: Option<QuotaAttempt>,
    quota_pending: Option<PendingQuotaPrompt>,
    quota_rotation: Option<Rotation>,
    replacement_incoming: Option<mpsc::Receiver<Incoming>>,
    branch_start: DecimalId,
    bootstrap_epoch: u64,
    quota_echo_prefix: Option<String>,
    tool_calls: BTreeMap<String, ToolPatch>,
    detached: BTreeMap<String, DetachedCallState>,
    /// Background commands by task id.
    background: BTreeMap<String, BackgroundTask>,
    background_watches: BTreeMap<String, tokio::task::AbortHandle>,
    config_options: Value,
    available_commands: Vec<AvailableCommand>,
    pending_steers: BTreeSet<String>,
    /// Tool calls of the running turn that have started and not ended.
    open_tools: BTreeSet<String>,
    /// Prompts submitted and not yet written, by request id: what the
    /// transcript shows as the user's message once the agent has it.
    submitted_prompts: BTreeMap<String, Vec<Value>>,
    /// The agent's own echo of the last prompt, which the transcript already
    /// shows (see [`EchoFilter`]).
    /// The agent's late echo of the prompt, swallowed because the transcript
    /// already shows it.
    echo: Option<EchoFilter>,
    /// The same for each steer, from the moment it is sent: an agent may
    /// echo a steer before its reply to the steer arrives.
    steer_echoes: BTreeMap<String, EchoFilter>,
    /// What each steer in flight says, shown once the agent takes it.
    steer_blocks: BTreeMap<String, Vec<Value>>,
    /// The role of the message the agent is streaming without an id of its
    /// own, and the id it was given. Any other update ends the run, so text
    /// either side of a tool call becomes two messages, as it reads.
    message_run: Option<(&'static str, String)>,
    message_serial: u64,
    /// Prompts on their way to the agent's input, by request id, with the
    /// caller waiting on each (none for one the queue sent). Answered when
    /// the prompt reaches the agent's input, or with the failure if it never
    /// does.
    pending_submits: BTreeMap<String, Option<Reply<SubmissionOutcome>>>,
    /// Prompts waiting for the running turn, in sending order.
    queue: VecDeque<QueuedPrompt>,
    queue_paused: Option<String>,
    /// When the last quota this session published said the account comes
    /// back (Unix seconds), while it said the account is spent.
    spent_until: Option<u64>,
    /// The queued prompt being written now, kept until the agent has it so
    /// a refusal puts it back rather than losing it.
    queue_sending: Option<QueuedPrompt>,
    /// "Send now" on an agent that cannot steer cancelled the turn: the
    /// front of the queue goes next whatever that turn ends as.
    queue_jump: bool,
    /// Queued prompts sent into the running turn by "send now", until the
    /// steer is answered; a refused one goes back to the front.
    queue_steers: BTreeMap<String, QueuedPrompt>,
    pending_chunk: Option<SessionUpdate>,
    chunk_deadline: Option<Instant>,
    last_progress: Instant,
    /// Bounded history of emitted envelopes (oldest dropped first).
    history: std::collections::VecDeque<Arc<EventEnvelope>>,
    history_dropped: u64,
    ready: Option<oneshot::Sender<Result<(), DesktopError>>>,
    exit: Option<ExitInfo>,
    exited_emitted: bool,
    stopping: bool,
}

impl ActorState {
    fn emit(&mut self, payload: SessionEvent) {
        if let SessionEvent::Quota(quota) = &payload {
            self.spent_until = quota.available_again_at();
        }
        self.sequence = self.sequence.next();
        let envelope = Arc::new(EventEnvelope::new(self.handle.clone(), self.sequence, payload));
        self.history.push_back(Arc::clone(&envelope));
        while self.history.len() > HISTORY_LIMIT {
            self.history.pop_front();
            self.history_dropped += 1;
        }
        let _ = self.events.send(envelope);
    }

    fn set_process(&mut self, state: ProcessState) {
        if self.process != state {
            self.process = state;
            let pid = self.transport.pid();
            self.emit(SessionEvent::Process { state, pid });
        }
    }

    fn set_attachment(&mut self, state: AttachmentState) {
        if self.attachment != state {
            self.attachment = state;
            let agent_session_id = self.agent_session_id.clone();
            self.emit(SessionEvent::Attachment {
                state,
                agent_session_id,
            });
        }
    }

    fn generation(&self) -> u64 {
        self.handle.attachment_generation.0
    }

    fn flush_chunk(&mut self) {
        self.chunk_deadline = None;
        if let Some(update) = self.pending_chunk.take() {
            self.emit_update(update);
        }
    }

    fn emit_update(&mut self, update: SessionUpdate) {
        let limited = update.limited(limits::PAYLOAD_LIMIT_BYTES, limits::PAYLOAD_PREVIEW_BYTES);
        self.emit(SessionEvent::Update(limited));
    }

    fn enqueue_update(&mut self, update: SessionUpdate) {
        if let (Some(key), Some(text)) = (update.coalescing_key(), update.text_chunk()) {
            let text = text.to_string();
            if let Some(pending) = &self.pending_chunk
                && pending.coalescing_key().as_deref() == Some(key.as_str())
                && let Some(previous) = pending.text_chunk()
            {
                let merged = format!("{previous}{text}");
                self.pending_chunk = Some(pending.replacing_text(merged));
            } else {
                self.flush_chunk();
                self.pending_chunk = Some(update);
            }
            if self.chunk_deadline.is_none() {
                self.chunk_deadline = Some(Instant::now() + limits::TEXT_COALESCE_INTERVAL);
            }
        } else {
            self.flush_chunk();
            self.emit_update(update);
        }
    }

    fn apply_turn(&mut self, input: TurnInput<'_>) {
        let generation = self.generation();
        let effects = self.reducer.apply(generation, input);
        let settled = effects.iter().find_map(|effect| match effect {
            TurnEffect::Settled { kind: TurnKind::Foreground, phase, .. } => Some(*phase),
            _ => None,
        });
        // The queue moves before the settle is published. Whoever else
        // prompts this session (Big Thing) reads the stream in order, and has
        // to see the next prompt on its way in the same breath as the turn
        // ending, or it takes the gap for an idle session and prompts into it.
        let next = settled.and_then(|phase| self.queue_after_turn(phase));
        for effect in effects {
            if matches!(effect, TurnEffect::Ignored { .. }) {
                tracing::debug!(?effect, "turn input ignored");
                continue;
            }
            self.emit(SessionEvent::Turn(effect));
        }
        if let Some(prompt) = next {
            self.send_queued(prompt);
        }
    }

    fn queue_view(&self) -> QueueView {
        QueueView {
            items: self.queue.iter().map(QueuedPrompt::view).collect(),
            paused: self.queue_paused.clone(),
            sending: self.queue_sending.as_ref().map(|prompt| prompt.id.clone()),
        }
    }

    fn emit_queue(&mut self) {
        let view = self.queue_view();
        self.emit(SessionEvent::Queue(view));
    }

    /// Nothing is running or on its way, and the agent can take a prompt.
    fn can_prompt_now(&self) -> bool {
        !self.reducer.foreground().is_active()
            && self.pending_submits.is_empty()
            && self.quota_pending.is_none()
            && self.quota_rotation.is_none()
            && self.queue_sending.is_none()
            && self.attachment == AttachmentState::Attached
            && self.process != ProcessState::Exited
            && !self.stopping
    }

    /// A prompt refused because the account is spent publishes the quota the
    /// refusal names, so the session can say when it comes back: Claude
    /// reports its rate-limit state only after a turn reports usage, which a
    /// refused one never does. A reading that already says when (Codex's
    /// `account/rateLimits/updated`) is kept rather than replaced by one read
    /// from words. Published before the turn settles, so the settle reads it.
    fn note_limit_refusal(&mut self, rpc: &crate::transport::jsonrpc::RpcError) {
        let now = now_unix_ms();
        if self.spent_until.is_some_and(|at| at > now / 1000) {
            return;
        }
        if let Some(quota) = crate::agents::limit_error::quota_from_limit_error(self.launch.provider(), rpc, now) {
            self.emit(SessionEvent::Quota(quota));
        }
    }

    /// What the queue does when a foreground turn settles: send the next
    /// prompt after a turn that succeeded, pause after one that did not. A
    /// prompt typed while a turn ran was written for that turn finishing,
    /// so a cancelled or failed one leaves the decision to the person.
    fn queue_after_turn(&mut self, phase: TurnPhase) -> Option<QueuedPrompt> {
        let jump = std::mem::take(&mut self.queue_jump);
        if self.queue.is_empty() {
            return None;
        }
        let flows = jump || (phase == TurnPhase::Succeeded && self.queue_paused.is_none());
        if flows && self.can_prompt_now() {
            self.queue_paused = None;
            return self.take_next();
        }
        if !flows && self.queue_paused.is_none() {
            let reason = match phase {
                TurnPhase::Cancelled => "the turn was cancelled",
                TurnPhase::Failed => "the turn failed",
                TurnPhase::Unknown => "the agent stopped answering",
                _ => "the turn did not finish",
            };
            self.queue_paused = Some(reason.to_string());
            self.emit_queue();
        }
        None
    }

    /// Marks the front of the queue as on its way, and publishes that.
    fn take_next(&mut self) -> Option<QueuedPrompt> {
        let prompt = self.queue.pop_front()?;
        self.queue_sending = Some(prompt.clone());
        self.emit_queue();
        Some(prompt)
    }

    fn send_queued(&mut self, prompt: QueuedPrompt) {
        match self.require_ready() {
            Ok(session_id) => self.start_prompt(session_id, prompt.id, prompt.blocks, None),
            Err(error) => self.return_to_queue(&prompt.id, &error.message),
        }
    }

    /// A queued prompt that could not be sent goes back to the front, and
    /// the queue waits for the person.
    fn return_to_queue(&mut self, request_id: &str, why: &str) {
        let Some(prompt) = self.queue_sending.take_if(|prompt| prompt.id == request_id) else { return };
        self.queue.push_front(prompt);
        self.queue_paused = Some(format!("could not send: {why}"));
        self.emit_queue();
    }

    fn handle_enqueue(&mut self, prompt: QueuedPrompt) -> Result<EnqueueOutcome, DesktopError> {
        self.require_ready()?;
        if self.queue.len() >= QUEUE_LIMIT {
            return Err(DesktopError::limit_exceeded(format!("the queue already holds {QUEUE_LIMIT} prompts")));
        }
        if self.queue.iter().any(|queued| queued.id == prompt.id) || self.pending_submits.contains_key(&prompt.id) {
            return Err(DesktopError::conflict("this prompt is already queued"));
        }
        if self.queue.is_empty() && self.queue_paused.is_none() && self.can_prompt_now() {
            // The turn ended between the click and here: no reason to wait.
            self.queue.push_back(prompt);
            if let Some(next) = self.take_next() {
                self.send_queued(next);
            }
            return Ok(EnqueueOutcome::Sent);
        }
        self.queue.push_back(prompt);
        self.emit_queue();
        Ok(EnqueueOutcome::Queued { position: self.queue.len() })
    }

    fn handle_queue_op(&mut self, op: QueueOp) -> Result<QueueReply, DesktopError> {
        let position = |queue: &VecDeque<QueuedPrompt>, id: &str| {
            queue.iter().position(|prompt| prompt.id == id).ok_or_else(|| DesktopError::conflict("that prompt is no longer queued"))
        };
        let mut removed = None;
        match op {
            QueueOp::Remove { id } => {
                let index = position(&self.queue, &id)?;
                removed = self.queue.remove(index).map(|prompt| prompt.view());
            }
            QueueOp::Move { id, index } => {
                let from = position(&self.queue, &id)?;
                if let Some(prompt) = self.queue.remove(from) {
                    self.queue.insert(index.min(self.queue.len()), prompt);
                }
            }
            QueueOp::Clear => self.queue.clear(),
            QueueOp::Resume => {
                self.queue_paused = None;
                if self.can_prompt_now()
                    && let Some(next) = self.take_next()
                {
                    self.send_queued(next);
                    return Ok(QueueReply { removed: None, queue: self.queue_view() });
                }
            }
            QueueOp::SendNow { id } => {
                let index = position(&self.queue, &id)?;
                if let Some(prompt) = self.queue.remove(index) {
                    self.queue.push_front(prompt);
                }
                let steerable = self.capabilities.as_ref().is_some_and(|caps| caps.supports_steering);
                if self.reducer.foreground().is_active() {
                    let session_id = self.require_ready()?;
                    if steerable {
                        if let Some(prompt) = self.queue.pop_front() {
                            let message_id = self.start_steer(session_id, prompt.blocks.clone(), None);
                            self.queue_steers.insert(message_id, prompt);
                        }
                    } else {
                        self.queue_jump = true;
                        self.queue_paused = None;
                        self.request_cancel(session_id);
                        // `request_cancel` is fire-and-forget on the wire;
                        // the settle sends the prompt.
                    }
                } else {
                    self.queue_paused = None;
                    if self.can_prompt_now()
                        && let Some(next) = self.take_next()
                    {
                        self.send_queued(next);
                        return Ok(QueueReply { removed: None, queue: self.queue_view() });
                    }
                }
            }
        }
        if self.queue.is_empty() {
            self.queue_paused = None;
        }
        self.emit_queue();
        Ok(QueueReply { removed, queue: self.queue_view() })
    }

    fn set_detached(&mut self, call_id: &str, state: DetachedCallState) {
        let changed = self.detached.get(call_id) != Some(&state);
        self.detached.insert(call_id.to_string(), state);
        if changed {
            self.emit(SessionEvent::DetachedCall {
                call_id: call_id.to_string(),
                state,
            });
        }
    }

    /// Background commands, oldest first.
    fn background_list(&self) -> Vec<BackgroundTask> {
        let mut tasks: Vec<BackgroundTask> = self.background.values().cloned().collect();
        tasks.sort_by_key(|task| task.started_at_unix_ms);
        tasks
    }

    /// Records a command a tool result says it left running, and follows
    /// its output file once the result names it.
    fn note_background(&mut self, tool_call_id: &str, patch: &ToolPatch) {
        let Some((task_id, path)) = background::spawned(patch) else { return };
        let input = |key: &str| patch.raw_input.as_ref().and_then(|input| input.get(key)).and_then(Value::as_str).map(str::to_string);
        let replaying = self.attachment == AttachmentState::Replaying;
        let watch = match self.background.get_mut(&task_id) {
            Some(task) => {
                let before = task.clone();
                task.command = task.command.take().or_else(|| input("command"));
                task.description = task.description.take().or_else(|| input("description"));
                let found = task.output_path.is_none() && path.is_some();
                if found {
                    task.output_path = path.clone();
                }
                let watch = found && !task.native_lifecycle && task.state == BackgroundTaskState::Running;
                if *task != before {
                    let task = task.clone();
                    self.emit(SessionEvent::BackgroundTask(task));
                }
                watch
            }
            None => {
                // A replayed task started when its file was made, not now.
                let started = path.as_deref().filter(|_| replaying).and_then(|path| std::fs::metadata(path).ok()).and_then(|meta| meta.created().or_else(|_| meta.modified()).ok()).map(unix_ms).unwrap_or_else(|| now_unix_ms() as i64);
                let task = BackgroundTask {
                    task_id: task_id.clone(),
                    tool_call_id: tool_call_id.to_string(),
                    command: input("command"),
                    description: input("description"),
                    output_path: path.clone(),
                    can_stop: false,
                    native_lifecycle: false,
                    state: BackgroundTaskState::Running,
                    exit_code: None,
                    ending: None,
                    started_at_unix_ms: started,
                    ended_at_unix_ms: None,
                };
                self.background.insert(task_id.clone(), task.clone());
                self.emit(SessionEvent::BackgroundTask(task));
                path.is_some()
            }
        };
        if watch && let Some(path) = path {
            self.watch_background(task_id, path);
        }
    }

    /// Checks a background command's output file once a second — its size,
    /// and its last line when the size changed — until that line says how
    /// it ended, or the actor is gone.
    fn watch_background(&mut self, task_id: String, path: String) {
        let path = std::path::PathBuf::from(path);
        if !background::possible_task_output(&path) { return; }
        let internal = self.internal.clone();
        let id = task_id.clone();
        let watcher = tokio::spawn(async move {
            let mut seen: Option<u64> = None;
            let mut missing = 0u32;
            while !internal.is_closed() {
                let file = path.clone();
                let read = tokio::task::spawn_blocking(move || -> std::io::Result<(u64, Option<String>, i64)> {
                    let file = file.canonicalize()?;
                    if !background::possible_task_output(&file) {
                        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "not a task output"));
                    }
                    let meta = std::fs::metadata(&file)?;
                    let modified = meta.modified().map(unix_ms).unwrap_or_else(|_| now_unix_ms() as i64);
                    if Some(meta.len()) == seen {
                        return Ok((meta.len(), None, modified));
                    }
                    let (length, tail) = background::read_tail(&file, 512)?;
                    Ok((length, Some(tail), modified))
                })
                .await;
                match read {
                    Ok(Ok((length, tail, modified))) => {
                        missing = 0;
                        seen = Some(length);
                        if let Some((state, exit_code, ending)) = tail.as_deref().and_then(background::ending) {
                            let _ = internal.send(Internal::BackgroundEnded { task_id, state, exit_code, ending, ended_at_unix_ms: modified }).await;
                            return;
                        }
                    }
                    Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                        // A provider may create this file long after reporting its path.
                        // Only its disappearance after a successful read is evidence of a stop.
                        if seen.is_some() { missing += 1; }
                        if missing >= 10 {
                            let ending = "[its output file is gone]".to_string();
                            let _ = internal.send(Internal::BackgroundEnded { task_id, state: BackgroundTaskState::Stopped, exit_code: None, ending, ended_at_unix_ms: now_unix_ms() as i64 }).await;
                            return;
                        }
                    }
                    _ => return,
                }
                time::sleep(Duration::from_secs(1)).await;
            }
        });
        self.background_watches.insert(id, watcher.abort_handle());
    }

    /// Commands still running when the session ends end with it.
    fn end_background(&mut self, ending: &str) {
        for watch in std::mem::take(&mut self.background_watches).into_values() { watch.abort(); }
        let now = now_unix_ms() as i64;
        let running: Vec<String> = self.background.values().filter(|task| task.state == BackgroundTaskState::Running).map(|task| task.task_id.clone()).collect();
        for id in running {
            if let Some(task) = self.background.get_mut(&id) {
                task.state = BackgroundTaskState::Stopped;
                task.ending = Some(ending.to_string());
                task.ended_at_unix_ms = Some(now);
                let task = task.clone();
                self.emit(SessionEvent::BackgroundTask(task));
            }
        }
    }

    /// Config options as the screens should offer them. A local agent runs
    /// Claude Code, whose own model list (Opus, Sonnet…) would all mean the
    /// one local model: it is shown as that model alone, beside the
    /// permission mode; Claude's other options mean nothing to Ollama.
    fn shape_options(&self, options: Value) -> Value {
        shape_local_options(&self.launch, options)
    }

    fn handle_update(&mut self, update: SessionUpdate) {
        if let Some(attempt) = &mut self.quota_attempt {
            match &update {
                SessionUpdate::AgentMessage(message) | SessionUpdate::AgentThought(message) => {
                    attempt.activity |= !message.content.is_empty();
                    if let Some(text) = message.content.iter().find_map(|block| match block {
                        ContentBlock::Text { text } if claude::quota::looks_like_rate_limit(text) => Some(text),
                        _ => None,
                    }) {
                        attempt.signal = Some(text_rate_limit(text));
                    }
                }
                SessionUpdate::ToolCall(_) | SessionUpdate::ToolCallUpdate(_) | SessionUpdate::Unknown(_) => {
                    attempt.activity = true;
                }
                _ => {}
            }
        }
        self.last_progress = Instant::now();
        let update = match update {
            SessionUpdate::ConfigOptions { config_options } => SessionUpdate::ConfigOptions { config_options: self.shape_options(config_options) },
            SessionUpdate::Usage(usage) => SessionUpdate::Usage(local_window(&self.launch, usage)),
            other => other,
        };
        if let SessionUpdate::Unknown(unknown) = &update
            && matches!(unknown.original_kind.as_str(), "async_task_spawned" | "async_task_progress" | "async_task_state_update")
        {
            if let Some(mut task) = background::native_update(&unknown.raw, &self.background, now_unix_ms() as i64) {
                if let Some(watch) = self.background_watches.remove(&task.task_id) { watch.abort(); }
                if let Some(input) = self.tool_calls.get(&task.tool_call_id).and_then(|patch| patch.raw_input.as_ref()) {
                    task.command = task.command.or_else(|| input.get("command").and_then(Value::as_str).map(str::to_string));
                }
                self.background.insert(task.task_id.clone(), task.clone());
                self.emit(SessionEvent::BackgroundTask(task));
            }
            return;
        }
        match &update {
            SessionUpdate::ToolCall(patch) | SessionUpdate::ToolCallUpdate(patch) => {
                if let Some(id) = patch.tool_call_id.clone() {
                    let merged = match self.tool_calls.get(&id) {
                        Some(existing) => existing.merging(patch),
                        None => patch.clone(),
                    };
                    let background = merged.is_background();
                    let status = merged.status.clone();
                    match status.as_deref() {
                        Some("pending") | Some("in_progress") | None if !background => {
                            self.open_tools.insert(id.clone());
                        }
                        _ => {
                            self.open_tools.remove(&id);
                        }
                    }
                    // Subagents are tool calls on this same stream — Claude
                    // Code's `Agent`/`Task`, Codex's `spawnAgent` collab call.
                    // They are translated into the event the projection, the
                    // run monitor and the task owner column already read, so
                    // none of those needs to know which agent it is watching.
                    let model = self.selected_model();
                    let event = match &self.launch {
                        AgentLaunch::Claude(_) => claude::subagents::subagent_event(&merged, model.as_deref(), now_unix_ms()),
                        AgentLaunch::Codex(_) => codex::subagents::subagent_event(&merged, model.as_deref(), now_unix_ms()),
                        AgentLaunch::Gemini(_) => None,
                    };
                    if let Some(event) = event {
                        self.emit(SessionEvent::RuntimeEvent(event));
                    }
                    if matches!(self.launch, AgentLaunch::Claude(_)) {
                        self.note_background(&id, &merged);
                    }
                    self.tool_calls.insert(id.clone(), merged);
                    if background {
                        let state = match status.as_deref() {
                            Some("completed") => DetachedCallState::Completed,
                            Some("failed") => DetachedCallState::Failed,
                            _ => match self.detached.get(&id) {
                                Some(DetachedCallState::CancellationRequested) => {
                                    DetachedCallState::CancellationRequested
                                }
                                _ => DetachedCallState::Active,
                            },
                        };
                        self.set_detached(&id, state);
                    } else if self.detached.contains_key(&id) {
                        // A cleared background flag means the call is no
                        // longer detached; keep its last known state.
                        self.detached.remove(&id);
                    }
                }
            }
            SessionUpdate::State(state) => {
                self.flush_chunk();
                let stop_reason = state.stop_reason.clone();
                let state_name = state.state.clone();
                // Keep the turn owned until the prompt response establishes
                // whether the provider accepted it or refused it.
                if state_name != "idle" || self.quota_attempt.is_none() {
                    self.apply_turn(TurnInput::StateUpdate {
                        state: &state_name,
                        stop_reason: stop_reason.as_deref(),
                    });
                }
            }
            SessionUpdate::ConfigOptions { config_options } => {
                self.config_options = config_options.clone();
            }
            SessionUpdate::AvailableCommands { commands } => {
                self.available_commands = commands.clone();
            }
            SessionUpdate::Usage(usage) => {
                let quota = usage.meta.as_ref().and_then(|meta| {
                    meta.get(codex::bridge::QUOTA_META_KEY)
                        .and_then(|quota| serde_json::from_value(quota.clone()).ok())
                        .or_else(|| claude::quota_from_usage_meta(meta, now_unix_ms()))
                });
                if let Some(quota) = quota {
                    if quota.status == crate::agents::events::QuotaStatus::Rejected
                        && let Some(attempt) = &mut self.quota_attempt
                    {
                        attempt.signal = Some(RateLimit {
                            reset_at_unix_ms: quota.available_again_at().and_then(|seconds| seconds.checked_mul(1000)),
                        });
                    }
                    self.emit(SessionEvent::Quota(quota));
                }
            }
            _ => {}
        }
        if let SessionUpdate::UserMessage(message) = &update
            && message.replace
            && self.pending_steers.remove(&message.message_id)
        {
            self.flush_chunk();
            self.emit(SessionEvent::Steer {
                message_id: message.message_id.clone(),
                state: SteerState::Delivered,
            });
        }
        self.enqueue_update(update);
    }

    async fn handle_incoming(&mut self, incoming: Incoming) {
        if let Some(attempt) = &mut self.quota_attempt {
            match &incoming {
                Incoming::Protocol(_) | Incoming::StdoutOverflow { .. } | Incoming::Exited(_) => attempt.stream_intact = false,
                Incoming::Request { .. } => attempt.activity = true,
                _ => {}
            }
        }
        match incoming {
            Incoming::Notification { method, params } => match method.as_str() {
                "session/update" => {
                    let Some(params) = params else {
                        if let Some(attempt) = &mut self.quota_attempt {
                            attempt.stream_intact = false;
                        }
                        self.emit(SessionEvent::AgentOutput {
                            text: "Ignored session/update without params".into(),
                        });
                        return;
                    };
                    let routed = params.get("sessionId").and_then(Value::as_str);
                    if routed != Some(self.expected_session_id.as_str()) {
                        self.emit(SessionEvent::AgentOutput {
                            text: "Ignored ACP update for another session".into(),
                        });
                        return;
                    }
                    match params.get("update").map(decode_update) {
                        Some(Ok(update)) => {
                            if let SessionUpdate::UserMessage(message) = &update
                                && self.attachment != AttachmentState::Replaying
                                && swallow_echo(self.echo.iter_mut().chain(self.steer_echoes.values_mut()), message)
                            {
                                return;
                            }
                            let update = self.name_message(update);
                            self.handle_update(update)
                        }
                        malformed => {
                            if let Some(attempt) = &mut self.quota_attempt {
                                attempt.stream_intact = false;
                            }
                            let text = match malformed {
                                Some(Err(error)) => format!("Ignored malformed desktop update: {error}"),
                                _ => "Ignored session/update without update".into(),
                            };
                            self.emit(SessionEvent::AgentOutput { text });
                        }
                    }
                }
                "$/cancel_request" | "$/cancelRequest" => {}
                other => self.emit(SessionEvent::AgentOutput {
                    text: format!("Ignored unsupported notification {other}"),
                }),
            },
            Incoming::Request { id, method, params } => match method.as_str() {
                "session/request_permission" => {
                    self.flush_chunk();
                    let title = params
                        .as_ref()
                        .and_then(|p| p.get("title"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    // An agent runs unattended for hours, so a request nobody
                    // answers would end it at its first edit. The stance is
                    // decided once, from the workspace's trust state, and
                    // every decision taken under it is journalled by the
                    // caller that reads these events (§2.2).
                    let (outcome, decision) = match self.launch.permission() {
                        permission if !permission.allows() => (json!({ "outcome": "cancelled" }), "cancelled"),
                        _ => match allow_option(params.as_ref()) {
                            // The adapter names its own options; picking the
                            // first allowing one is the only honest way to
                            // say yes to a menu we did not write.
                            Some(option) => (json!({ "outcome": "selected", "optionId": option }), "allowed"),
                            None => (json!({ "outcome": "cancelled" }), "cancelled"),
                        },
                    };
                    self.emit(SessionEvent::PermissionRequest {
                        request_id: request_id_string(&id),
                        title,
                        decision,
                    });
                    let _ = self.transport.respond(&id, json!({ "outcome": outcome })).await;
                }
                other => {
                    self.emit(SessionEvent::AgentOutput {
                        text: format!("Rejected unsupported client request {other}"),
                    });
                    let _ = self
                        .transport
                        .respond_error(&id, jsonrpc::METHOD_NOT_FOUND, "Client method not supported")
                        .await;
                }
            },
            Incoming::StderrLine(bytes) => {
                self.last_progress = Instant::now();
                let text = String::from_utf8_lossy(&bytes);
                self.emit(SessionEvent::AgentOutput {
                    text: cap_chars(&text, limits::DIAGNOSTIC_LINE_CAP_BYTES),
                });
            }
            Incoming::StderrOverflow { bytes, limit } => self.emit(SessionEvent::Overflow {
                stream: "stderr",
                bytes,
                limit,
                fatal: false,
            }),
            Incoming::StdoutOverflow { bytes, limit } => {
                self.flush_chunk();
                self.emit(SessionEvent::Overflow {
                    stream: "stdout",
                    bytes,
                    limit,
                    fatal: true,
                });
                self.set_process(ProcessState::Degraded);
                self.set_attachment(AttachmentState::Detached);
            }
            Incoming::Protocol(error) => {
                self.emit(SessionEvent::AgentOutput {
                    text: format!("Protocol error on stdout: {error}"),
                });
                self.set_process(ProcessState::Degraded);
            }
            Incoming::LateResponse { id } => self.emit(SessionEvent::AgentOutput {
                text: format!("Late response for request {} was discarded", request_id_string(&id)),
            }),
            Incoming::Exited(info) => self.handle_exit(info),
        }
    }

    fn handle_exit(&mut self, info: ExitInfo) {
        if let Some(rotation) = self.quota_rotation.take() {
            self.abandon_rotation(rotation, DesktopError::not_ready("Replacement agent exited during startup"));
            return;
        }
        self.flush_chunk();
        self.exit = Some(info.clone());
        self.set_process(ProcessState::Exited);
        let loss = self.quota_attempt.as_ref().and_then(|attempt| attempt.signal)
            .map_or(TurnInput::TransportLost, TurnInput::TransportLostWithRateLimit);
        self.apply_turn(loss);
        let active: Vec<String> = self
            .detached
            .iter()
            .filter(|(_, state)| {
                matches!(
                    state,
                    DetachedCallState::Active | DetachedCallState::CancellationRequested
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in active {
            self.set_detached(&id, DetachedCallState::Unknown);
        }
        let steers: Vec<String> = std::mem::take(&mut self.pending_steers).into_iter().collect();
        self.steer_blocks.clear();
        self.steer_echoes.clear();
        for message_id in steers {
            self.emit(SessionEvent::Steer {
                message_id,
                state: SteerState::OutcomeUnknown,
            });
        }
        // Whatever was waiting stays listed, so nothing typed is lost; the
        // interface offers it back for editing.
        if let Some(prompt) = self.queue_sending.take() {
            self.queue.push_front(prompt);
        }
        if !self.queue.is_empty() {
            self.queue_paused = Some("the agent exited".into());
            self.emit_queue();
        }
        self.set_attachment(AttachmentState::Detached);
        self.end_background("[the session ended first]");
        if !self.exited_emitted {
            self.exited_emitted = true;
            self.emit(SessionEvent::Exited(info));
        }
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(Err(DesktopError::io(format!(
                "{} exited during startup (status {:?}, signal {:?})",
                self.launch.provider().label(),
                self.exit.as_ref().and_then(|e| e.status),
                self.exit.as_ref().and_then(|e| e.signal)
            ))));
        }
    }

    /// The model the session is on right now, from its own advertised config.
    ///
    /// Read from `configOptions` rather than from the launch options: the
    /// user can change it from the session's own controls, and a subagent row
    /// that names the model the desktop asked for rather than the one that
    /// ran is evidence of nothing.
    fn selected_model(&self) -> Option<String> {
        self.current_config_value("model")
            .or_else(|| self.launch.deferred_model().map(str::to_string))
    }

    /// Selects the model and permission mode for an agent that takes them as
    /// config options (§2.1, §2.2).
    ///
    /// Awaited rather than fired and forgotten: a session that starts working
    /// before its permission mode lands would ask for permission on its first
    /// edit, and the answer at that point is whatever the default stance is,
    /// not the one the workspace's trust decided.
    async fn apply_session_config(&mut self) {
        let session_id = self.expected_session_id.clone();
        let timeout = self.config.timeouts.control;
        let implicit_effort = match &self.launch {
            AgentLaunch::Gemini(options) if options.native_acp => options.model.as_deref()
                .and_then(|model| crate::agents::gemini::launch::native_model_selection(model, &self.offered_values("model")))
                .and_then(|(_, effort)| effort),
            _ => None,
        };
        // The model is tried with a fallback because the preferred one can be
        // separately exhausted: Fable is billed against usage credits rather
        // than the subscription, so it runs out on its own schedule while the
        // account is otherwise fine. Landing on the fallback is a working run
        // on a cheaper model; refusing to land is no run at all.
        if let Some(model) = self.launch.deferred_model().map(|model| self.offered_model(model)) {
            let fallback = self.launch.deferred_model_fallback().map(|model| self.offered_model(model));
            if !self.select_config_option("model", &model, timeout, &session_id).await
                && let Some(fallback) = fallback
                && fallback != model
            {
                self.emit(SessionEvent::Diagnostic {
                    text: format!("{model} could not be selected; falling back to {fallback}"),
                });
                self.select_config_option("model", &fallback, timeout, &session_id).await;
            }
        }
        let mut wanted: Vec<(&'static str, String)> = Vec::new();
        if let Some(effort) = self.launch.deferred_effort().map(str::to_string).or(implicit_effort) {
            // Native Gemini advertises thought_level; other adapters use
            // effort/reasoning_effort. Respect the returned protocol IDs.
            let id = ["effort", "reasoning_effort", "thought_level"].into_iter()
                .find(|id| self.config_options.as_array().is_some_and(|options| options.iter().any(|option| option["id"] == *id)))
                .unwrap_or("effort");
            wanted.push((id, effort));
        }
        wanted.push(("mode", self.launch.permission_mode_id().to_string()));
        for (id, value) in wanted {
            let params = match errors::set_config_option_params(&session_id, id, &Value::String(value.clone())) {
                Ok(params) => params,
                Err(error) => {
                    self.emit(SessionEvent::Diagnostic { text: format!("Could not build the {id} option: {}", error.message) });
                    continue;
                }
            };
            match self.transport.request("session/set_config_option", params, timeout).await {
                Ok(result) => {
                    if let Some(options) = result.get("configOptions") {
                        self.config_options = self.shape_options(options.clone());
                        self.emit(SessionEvent::Update(SessionUpdate::ConfigOptions { config_options: self.config_options.clone() }));
                    }
                }
                // Not fatal: an agent that will not take the option still
                // runs, and saying so is better than a session that silently
                // is not on the model or the stance the record claims.
                Err(error) => self.emit(SessionEvent::Diagnostic {
                    text: format!("The agent refused to set {id} to {value}: {}", errors::map_transport_error(error).message),
                }),
            }
        }
    }

    /// Sets one config option and reports whether the agent actually took it.
    ///
    /// "Took it" means the option's `currentValue` came back as what was
    /// asked for. An agent that answers the call but quietly leaves the
    /// option where it was has not taken it, and treating that as success is
    /// how a run ends up on a model the record claims it is not on.
    async fn select_config_option(&mut self, id: &str, value: &str, timeout: Duration, session_id: &str) -> bool {
        let params = match errors::set_config_option_params(session_id, id, &Value::String(value.to_string())) {
            Ok(params) => params,
            Err(error) => {
                self.emit(SessionEvent::Diagnostic { text: format!("Could not build the {id} option: {}", error.message) });
                return false;
            }
        };
        match self.transport.request("session/set_config_option", params, timeout).await {
            Ok(result) => {
                if let Some(options) = result.get("configOptions") {
                    self.config_options = self.shape_options(options.clone());
                    self.emit(SessionEvent::Update(SessionUpdate::ConfigOptions { config_options: self.config_options.clone() }));
                }
                let taken = self.current_config_value(id).as_deref() == Some(value);
                if !taken {
                    self.emit(SessionEvent::Diagnostic {
                        text: format!("The agent did not take {id} = {value} (it is on {})", self.current_config_value(id).unwrap_or_else(|| "something else".into())),
                    });
                }
                taken
            }
            Err(error) => {
                self.emit(SessionEvent::Diagnostic {
                    text: format!("The agent refused to set {id} to {value}: {}", errors::map_transport_error(error).message),
                });
                false
            }
        }
    }

    /// The values one advertised select option offers, grouped or flat.
    fn offered_values(&self, id: &str) -> Vec<String> {
        let Some(option) = self.config_options.as_array().and_then(|options| options.iter().find(|option| option.get("id").and_then(Value::as_str) == Some(id))) else {
            return Vec::new();
        };
        let mut values = Vec::new();
        for choice in option.get("options").and_then(Value::as_array).into_iter().flatten() {
            match choice.get("options").and_then(Value::as_array) {
                Some(group) => values.extend(group.iter().filter_map(|inner| inner.get("value").and_then(Value::as_str)).map(str::to_string)),
                None => values.extend(choice.get("value").and_then(Value::as_str).map(str::to_string)),
            }
        }
        values
    }

    /// The model id to ask this adapter for. Adapters rename ids between
    /// releases (claude-agent-acp 0.89 lists Fable as `fable`, 0.84 as
    /// `claude-fable-5-1`), and a choice saved under one must select the
    /// same model under the other rather than silently falling back.
    fn offered_model(&self, wanted: &str) -> String {
        let offered = self.offered_values("model");
        match self.launch.provider() {
            Provider::Claude => claude::launch::offered_model(wanted, &offered).unwrap_or_else(|| wanted.to_string()),
            Provider::Gemini if matches!(&self.launch, AgentLaunch::Gemini(options) if options.native_acp) =>
                crate::agents::gemini::launch::native_model_selection(wanted, &offered).map(|(model, _)| model).unwrap_or_else(|| wanted.to_string()),
            _ => wanted.to_string(),
        }
    }

    /// The current value of one advertised config option.
    fn current_config_value(&self, id: &str) -> Option<String> {
        self.config_options
            .as_array()?
            .iter()
            .find(|option| option.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|option| option.get("currentValue"))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    fn require_ready(&self) -> Result<String, DesktopError> {
        if self.process == ProcessState::Exited {
            return Err(DesktopError::not_ready("The agent process has exited; reopen the session"));
        }
        if self.stopping || self.process == ProcessState::Closing {
            return Err(DesktopError::cancelled("session is stopping"));
        }
        if self.attachment != AttachmentState::Attached {
            return Err(DesktopError::not_ready(format!(
                "session is not attached (state: {:?})",
                self.attachment
            )));
        }
        Ok(self.expected_session_id.clone())
    }

    fn spawn_request(
        &self,
        method: &'static str,
        params: Value,
        timeout: Duration,
        written: Option<oneshot::Sender<()>>,
        wrap: impl FnOnce(Result<Value, TransportError>) -> Internal + Send + 'static,
    ) {
        let transport = self.transport.clone();
        let internal = self.internal.clone();
        tokio::spawn(async move {
            let result = transport
                .request_observed(method, params, timeout, written)
                .await;
            let _ = internal.send(wrap(result)).await;
        });
    }

    /// Writes `session/prompt`. `reply` is the caller waiting on acceptance;
    /// the queue sends with none.
    fn initialize_transport(&mut self) {
        self.process = ProcessState::Starting;
        self.emit(SessionEvent::Process { state: ProcessState::Starting, pid: self.transport.pid() });
        self.set_process(ProcessState::Negotiating);
        let claude_adapter = matches!(&self.launch, AgentLaunch::Claude(options)
            if options.local.as_ref().is_none_or(|local| local.kind == crate::agents::local::LocalKind::Agent));
        let handshake = capabilities::initialize_params(&self.config.client, claude_adapter);
        self.bootstrap_epoch += 1;
        let epoch = self.bootstrap_epoch;
        self.spawn_request("initialize", handshake, self.config.timeouts.control, None, move |result| Internal::InitializeResult(epoch, result));
    }

    fn emit_rejection(&mut self, id: &str, error: &DesktopError) {
        self.emit(SessionEvent::Submission {
            request_id: id.into(), state: SubmissionState::Rejected,
            message: Some(error.message.clone()), rate_limit: error.rate_limit,
        });
    }

    fn reject_quota_prompt(&mut self, prompt: PendingQuotaPrompt, error: DesktopError) {
        self.emit_rejection(&prompt.id, &error);
        self.return_to_queue(&prompt.id, &error.message);
        if !self.reducer.foreground().is_active() {
            self.apply_turn(TurnInput::PromptAccepted);
        }
        if error.code == ErrorCode::Cancelled {
            self.apply_turn(TurnInput::StateUpdate { state: "idle", stop_reason: Some("cancelled") });
        } else {
            self.apply_turn(TurnInput::PromptFailed { error: &error.message, rate_limit: error.rate_limit });
        }
        if let Some(reply) = prompt.reply {
            let _ = reply.send(Ok(SubmissionOutcome::Rejected { error }));
        }
    }

    fn finish_quota_failure(&mut self, id: String, error: DesktopError) {
        self.submitted_prompts.remove(&id);
        let reply = self.pending_submits.remove(&id).flatten();
        if error.code == ErrorCode::OutcomeUnknown {
            self.emit(SessionEvent::Submission {
                request_id: id.clone(), state: SubmissionState::OutcomeUnknown,
                message: Some(error.message.clone()), rate_limit: error.rate_limit,
            });
            self.return_to_queue(&id, &error.message);
            self.apply_turn(TurnInput::PromptOutcomeUnknown { error: &error.message, rate_limit: error.rate_limit });
            if let Some(reply) = reply {
                let _ = reply.send(Ok(SubmissionOutcome::OutcomeUnknown { error }));
            }
            return;
        }
        let prompt = PendingQuotaPrompt {
            session_id: self.expected_session_id.clone(), id, blocks: Vec::new(), reply, retried: false,
        };
        if self.process == ProcessState::Exited {
            self.emit_rejection(&prompt.id, &error);
        } else {
            self.reject_quota_prompt(prompt, error);
        }
    }

    async fn handle_quota_result(
        &mut self, attempt: QuotaAttempt, result: &Result<Value, TransportError>,
    ) -> QuotaResult {
        let Some((quota, _, _)) = self.quota_context() else { return QuotaResult::Unchanged };
        let error = match result {
            Err(TransportError::Remote(rpc)) => Some(errors::map_rpc(rpc)),
            Err(other) if attempt.signal.is_some() => Some(errors::map_transport_error(other.clone())),
            Ok(value) if value["stopReason"] == "refusal" && attempt.signal.is_some() =>
                Some(DesktopError::protocol("The provider refused the turn after reporting its usage limit")),
            _ => None,
        };
        let Some(mut error) = error else { return QuotaResult::Unchanged };
        let typed_refusal = matches!(result, Err(TransportError::Remote(_))) && error.code == ErrorCode::RateLimit;
        let signal = error.rate_limit.filter(|limit| limit.reset_at_unix_ms.is_some()).or(attempt.signal).or(error.rate_limit).or_else(||
            claude::quota::looks_like_rate_limit(&error.message).then(|| text_rate_limit(&error.message))
        );
        let Some(signal) = signal else { return QuotaResult::Unchanged };
        if matches!(result, Err(error) if !matches!(error, TransportError::Remote(_))) {
            error = DesktopError::outcome_unknown(error.message);
        }
        error.rate_limit = Some(signal);
        let now = now_unix_ms();
        quota.record_refusal(&attempt.account, &attempt.wanted, &error, now);
        let retry_safe = attempt.can_retry(typed_refusal, self.reducer.foreground() == TurnPhase::Cancelling)
            && self.process == ProcessState::Ready && self.rotation_idle() && !self.stopping;
        if quota.mode() == QuotaFallbackMode::Ask {
            return QuotaResult::Failed { error, handoff: None, retry_safe };
        }
        let wanted = attempt.wanted.clone();
        let current = attempt.account.clone();
        let tried = current.clone();
        let plan = quota.select(wanted, current, &[tried], now).await;
        match plan {
            Ok(Some(switch)) if retry_safe && quota.mode() == QuotaFallbackMode::Auto => {
                self.submitted_prompts.remove(&attempt.id);
                let reply = self.pending_submits.remove(&attempt.id).flatten();
                let prompt = PendingQuotaPrompt {
                    session_id: self.expected_session_id.clone(), id: attempt.id,
                    blocks: attempt.blocks, reply, retried: true,
                };
                self.rotate(prompt, switch).await;
                QuotaResult::Retrying
            }
            Ok(Some(switch)) => QuotaResult::Failed {
                error, handoff: Some(AccountKey::new(switch.target.provider, &switch.target.account_id)), retry_safe: false,
            },
            Err(exhausted) if error.code != ErrorCode::OutcomeUnknown =>
                QuotaResult::Failed { error: exhausted, handoff: None, retry_safe: false },
            _ => QuotaResult::Failed { error, handoff: None, retry_safe: false },
        }
    }

    async fn rotate(&mut self, prompt: PendingQuotaPrompt, switch: Switch) {
        let launch = chat_quota::fresh_launch(self.launch.clone(), &switch);
        let mut environment = self.config.environment.clone();
        for (name, value) in launch.environment() {
            environment = environment.with_set(name, value);
        }
        if let Some((name, value)) = task_list_switch(&launch) {
            environment = environment.with_set(name, value);
        }
        let spec = launch::launch_spec(&self.config.target, launch.arguments(), launch.root(), &environment, std::env::vars());
        let (transport, incoming) = match Connection::spawn(&launch, spec, self.generation()).await {
            Ok(connection) => connection,
            Err(error) => {
                self.reject_quota_prompt(prompt, errors::map_transport_error(error));
                return;
            }
        };
        let skip = if prompt.retried { format!("prompt-{}", prompt.id) } else { String::new() };
        let transcript = chat_quota::visible_transcript(self.history.iter().map(Arc::as_ref)
            .filter(|event| event.sequence.0 > self.branch_start.0), &skip);
        let previous = PreviousAttachment {
            transport: std::mem::replace(&mut self.transport, transport),
            incoming: None,
            launch: std::mem::replace(&mut self.launch, launch),
            process: self.process,
            capabilities: self.capabilities.take(),
            config_options: std::mem::replace(&mut self.config_options, Value::Array(Vec::new())),
            commands: std::mem::take(&mut self.available_commands),
        };
        self.replacement_incoming = Some(incoming);
        self.quota_rotation = Some(Rotation {
            from_account: self.config.account_id.clone().unwrap_or_default(), prompt, switch, transcript, previous,
        });
        self.config.fork_from = None;
        self.config.fork_at = None;
        self.expected_session_id = self.launch.session_id();
        self.echo = None;
        self.message_run = None;
        self.exit = None;
        self.exited_emitted = false;
        self.set_attachment(AttachmentState::New);
        self.initialize_transport();
    }

    fn stop_replaced_transport(&self, transport: Connection) {
        let budget = self.config.timeouts.shutdown;
        tokio::spawn(async move { transport.shutdown(budget).await; });
    }

    fn abandon_rotation(&mut self, rotation: Rotation, error: DesktopError) {
        let Rotation { prompt, previous, .. } = rotation;
        self.bootstrap_epoch += 1;
        let candidate = std::mem::replace(&mut self.transport, previous.transport);
        self.stop_replaced_transport(candidate);
        self.replacement_incoming = previous.incoming;
        self.launch = previous.launch;
        self.expected_session_id.clone_from(&prompt.session_id);
        self.agent_session_id = Some(prompt.session_id.clone());
        self.capabilities = previous.capabilities;
        if let Some(capabilities) = &self.capabilities {
            self.emit(SessionEvent::Capabilities(Box::new(capabilities.clone())));
        }
        self.config_options = previous.config_options;
        self.emit(SessionEvent::Update(SessionUpdate::ConfigOptions { config_options: self.config_options.clone() }));
        self.available_commands = previous.commands;
        self.emit(SessionEvent::Update(SessionUpdate::AvailableCommands { commands: self.available_commands.clone() }));
        self.set_process(previous.process);
        self.set_attachment(AttachmentState::Attached);
        self.reject_quota_prompt(prompt, error);
    }

    async fn finish_rotation(&mut self, mut rotation: Rotation, native: &str) {
        let switch = &rotation.switch;
        let provider = switch.target.provider;
        let model_preserved = switch.target.model.as_deref().is_some_and(|model| {
            self.current_config_value("model").is_some_and(|actual| actual == self.offered_model(model))
        });
        let effort_preserved = switch.target.effort.as_deref().is_none_or(|effort| {
            ["effort", "reasoning_effort", "thought_level"].into_iter()
                .find_map(|option| self.current_config_value(option)).is_none_or(|actual| actual == effort)
        });
        if !model_preserved || !effort_preserved {
            let error = DesktopError::unsupported("The replacement account did not accept the turn's model and effort");
            self.abandon_rotation(rotation, error);
            return;
        }
        let quota = self.config.chat_quota.clone().expect("rotation requires chat quota context");
        if let Some(error) = quota.recheck(&switch.target, now_unix_ms()) {
            self.abandon_rotation(rotation, error);
            return;
        }
        let root = self.launch.root().to_path_buf();
        let source_native = rotation.prompt.session_id.clone();
        let source_account = rotation.from_account.clone();
        let transcript = std::mem::take(&mut rotation.transcript);
        let target = switch.target.clone();
        let to_native = native.to_owned();
        let handle = self.handle.id.clone();
        let (continuation, brief) = match tokio::task::spawn_blocking(move || {
            let source = ChatBranch { root: &root, provider, account: &source_account, native: &source_native, handle: &handle };
            quota.continuity(&source, &target.account_id, &to_native, &transcript)
                .map(|link| (link, chat_quota::brief(&transcript)))
        }).await {
            Ok(Ok(archive)) => archive,
            error => {
                tracing::warn!(?error, "could not publish chat quota continuation");
                let error = DesktopError::io("Could not save chat quota continuation");
                self.abandon_rotation(rotation, error);
                return;
            }
        };
        let Rotation { mut prompt, from_account, switch, previous, .. } = rotation;
        self.stop_replaced_transport(previous.transport);
        self.config.account_id = Some(switch.target.account_id.clone());
        self.config.quota_continuation = Some(continuation.clone());
        if let Ok(mut id) = self.native_id.write() {
            *id = Some(native.into());
        }
        self.branch_start = self.sequence;
        tracing::info!(provider = provider.as_str(), from_account, to_account = switch.target.account_id, reason = switch.reason, "chat quota account switched");
        self.emit(SessionEvent::QuotaHop {
            request_id: prompt.id.clone(), from_provider: provider, from_account,
            from_agent_session_id: prompt.session_id.clone(), to_provider: provider, to_account: switch.target.account_id,
            to_agent_session_id: native.into(), reason: switch.reason, degraded: false, archive: continuation.archive,
        });
        self.set_attachment(AttachmentState::Attached);
        prompt.session_id = native.into();
        let brief = brief.map(|text| {
            if self.config.leads_team && self.config.quota_continuation.as_ref().is_some_and(|link| link.archive.is_some()) {
                format!("{text}\n\nUse read_continuity to consult the rest of the prior conversation.")
            } else {
                text
            }
        });
        self.write_prompt(prompt, brief);
    }

    fn quota_context(&self) -> Option<(ChatQuota, Wanted, AccountKey)> {
        let quota = self.config.chat_quota.as_ref()
            .filter(|quota| quota.mode() != QuotaFallbackMode::Off && quota.ordinary_chat(&self.expected_session_id))?;
        let provider = self.launch.provider();
        let effort = ["effort", "reasoning_effort", "thought_level"].into_iter()
            .find_map(|option| self.current_config_value(option))
            .or_else(|| self.launch.deferred_effort().map(str::to_string));
        let model = self.selected_model().map(|model| {
            if matches!(&self.launch, AgentLaunch::Gemini(options) if options.native_acp)
                && let Some(level) = &effort
            {
                let cli_model = format!("{model}-{level}");
                if self.offered_model(&cli_model) == model {
                    return cli_model;
                }
            }
            model
        });
        let wanted = Wanted { provider, model, effort, preferred_account: quota.primary_account.clone() };
        let current = AccountKey::new(provider, self.config.account_id.as_deref()?);
        Some((quota.clone(), wanted, current))
    }

    fn rotation_idle(&self) -> bool {
        self.reducer.active_autonomous().is_empty()
            && self.pending_steers.is_empty()
            && self.background.values().all(|task| task.state != BackgroundTaskState::Running)
            && self.detached.values().all(|state| !matches!(state, DetachedCallState::Active | DetachedCallState::CancellationRequested))
            && self.config.chat_quota.as_ref().is_some_and(|quota| quota.can_move(&self.handle.id, &self.expected_session_id))
    }

    fn start_prompt(&mut self, session_id: String, id: String, blocks: Vec<Value>, reply: Option<Reply<SubmissionOutcome>>) {
        let prompt = PendingQuotaPrompt { session_id, id, blocks, reply, retried: false };
        if let Some((quota, wanted, current)) = self.quota_context() {
            if self.quota_pending.is_some() || self.quota_rotation.is_some() || self.quota_attempt.is_some() {
                if let Some(reply) = prompt.reply {
                    let _ = reply.send(Err(DesktopError::conflict("a chat turn is already in progress")));
                }
                return;
            }
            let now = now_unix_ms();
            if quota.mode() == QuotaFallbackMode::Auto && quota.needs_selection(&wanted, &current, now) && self.rotation_idle() {
                let request_id = prompt.id.clone();
                self.quota_pending = Some(prompt);
                let internal = self.internal.clone();
                tokio::spawn(async move {
                    let result = quota.select(wanted, current, &[], now).await;
                    let _ = internal.send(Internal::QuotaSelected { request_id, result }).await;
                });
                return;
            }
        }
        self.write_prompt(prompt, None);
    }

    fn write_prompt(&mut self, prompt: PendingQuotaPrompt, brief: Option<String>) {
        let PendingQuotaPrompt { session_id, id: request_id, mut blocks, reply, retried } = prompt;
        if let Some((_, wanted, account)) = self.quota_context() {
            self.quota_attempt = Some(QuotaAttempt {
                id: request_id.clone(), wanted, account, blocks: blocks.clone(), retried, activity: false,
                stream_intact: self.process == ProcessState::Ready, signal: None,
            });
        }

        self.flush_chunk();
        // The provider can emit tool updates before PromptWritten is handled.
        // Reset before dispatch so accepting the prompt cannot erase live tools.
        self.open_tools.clear();
        self.last_progress = Instant::now();
        self.submitted_prompts.insert(request_id.clone(), blocks.clone());
        self.quota_echo_prefix = brief.map(|brief| {
            let brief = format!("{brief}{}", chat_quota::HANDOFF_SPLIT);
            blocks.insert(0, text_block(&brief));
            brief
        });
        if let AgentLaunch::Gemini(options) = &self.launch
            && let Some(guidance) = options.initial_prompt_prefix.as_deref()
        {
            blocks.insert(0, text_block(guidance));
        }
        self.emit(SessionEvent::Submission {
            request_id: request_id.clone(),
            state: SubmissionState::Queued,
            message: None,
            rate_limit: None,
        });
        let (written_tx, written_rx) = oneshot::channel();
        let internal = self.internal.clone();
        let written_id = request_id.clone();
        let acceptance = tokio::spawn(async move {
            if written_rx.await.is_ok() {
                let _ = internal
                    .send(Internal::PromptWritten {
                        request_id: written_id,
                    })
                    .await;
            }
        });
        // `session/prompt` answers with the finished turn, so it cannot be
        // held to an acceptance deadline: the answer is minutes away by
        // design. The prompt reaching the agent's input is the acceptance
        // (`PromptWritten`), and the request itself gets a turn-length
        // ceiling.
        let timeout = self.config.timeouts.turn;
        self.pending_submits.insert(request_id.clone(), reply);
        let transport = self.transport.clone();
        let internal = self.internal.clone();
        let before_prompt = self.config.before_prompt.clone();
        tokio::spawn(async move {
            let dispatch_started = Instant::now();
            if let Some(BeforePrompt(hook)) = before_prompt {
                let id = session_id.clone();
                let _ = tokio::task::spawn_blocking(move || hook(&id)).await;
            }
            tracing::info!(request_id = %request_id, preparation_ms = dispatch_started.elapsed().as_millis() as u64, "dispatching session prompt");
            let result = transport.request_observed(
                "session/prompt",
                json!({ "sessionId": session_id, "prompt": blocks }),
                timeout,
                Some(written_tx),
            ).await;
            // A fast provider can answer before the write observer is scheduled.
            // Deliver acceptance first so even an immediate refusal settles a turn.
            let _ = acceptance.await;
            let _ = internal.send(Internal::PromptResult { request_id, result }).await;
        });
    }

    /// Sends input into the running turn, and returns the id the desktop
    /// tracks it by: the steering request answers with nothing to name the
    /// input by.
    fn start_steer(&mut self, session_id: String, blocks: Vec<Value>, reply: Option<Reply<SteerOutcome>>) -> String {
        self.flush_chunk();
        let message_id = format!("steer-{}", uuid::Uuid::new_v4().simple());
        self.pending_steers.insert(message_id.clone());
        let content: Vec<ContentBlock> = blocks.iter().filter_map(|block| ContentBlock::from_value(block).ok()).collect();
        self.steer_echoes.insert(message_id.clone(), EchoFilter::new(&content));
        self.steer_blocks.insert(message_id.clone(), blocks.clone());
        self.emit(SessionEvent::Steer {
            message_id: message_id.clone(),
            state: SteerState::Pending,
        });
        let timeout = self.config.timeouts.control;
        let id = message_id.clone();
        self.spawn_request(
            capabilities::STEER_METHOD,
            json!({ "sessionId": session_id, "prompt": blocks }),
            timeout,
            None,
            move |result| Internal::SteerResult { message_id: id, result, reply },
        );
        message_id
    }

    /// Asks the agent to end the running turn without waiting on the wire.
    fn request_cancel(&mut self, session_id: String) {
        self.apply_turn(TurnInput::CancelRequested);
        let transport = self.transport.clone();
        tokio::spawn(async move {
            let _ = transport.notify("session/cancel", json!({ "sessionId": session_id })).await;
        });
    }

    async fn handle_command(&mut self, command: Command) -> bool {
        match command {
            Command::Submit {
                request_id,
                blocks,
                reply,
            } => {
                let session_id = match self.require_ready() {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return true;
                    }
                };
                self.start_prompt(session_id, request_id, blocks, Some(reply));
            }
            Command::Steer { blocks, reply } => {
                let session_id = match self.require_ready() {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return true;
                    }
                };
                let supported = self
                    .capabilities
                    .as_ref()
                    .is_some_and(|caps| caps.supports_steering);
                if !supported {
                    let _ = reply.send(Err(DesktopError::unsupported(
                        "This agent does not advertise steering a running turn. Queue the input for the next turn or cancel and send instead.",
                    )));
                    return true;
                }
                self.start_steer(session_id, blocks, Some(reply));
            }
            Command::Enqueue { prompt, reply } => {
                self.flush_chunk();
                let _ = reply.send(self.handle_enqueue(prompt));
            }
            Command::Queue { op, reply } => {
                self.flush_chunk();
                let _ = reply.send(self.handle_queue_op(op));
            }
            Command::Cancel { reply } => {
                if let Some(prompt) = self.quota_pending.take() {
                    self.reject_quota_prompt(prompt, DesktopError::cancelled("Account selection cancelled"));
                    let _ = reply.send(Ok(()));
                    return true;
                }
                if let Some(rotation) = self.quota_rotation.take() {
                    let error = DesktopError::cancelled("Account switch cancelled");
                    self.abandon_rotation(rotation, error);
                    let _ = reply.send(Ok(()));
                    return true;
                }
                let session_id = match self.require_ready() {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return true;
                    }
                };
                self.flush_chunk();
                self.apply_turn(TurnInput::CancelRequested);
                let result = self
                    .transport
                    .notify("session/cancel", json!({ "sessionId": session_id }))
                    .await
                    .map_err(errors::map_transport_error);
                let _ = reply.send(result);
            }
            Command::SetConfigOption {
                config_id,
                value,
                reply,
            } => {
                let session_id = match self.require_ready() {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return true;
                    }
                };
                // A saved Gemini team may name a CLI model variant. Native
                // ACP needs two options, applied in order off the actor loop.
                if config_id == "model" && matches!(&self.launch, AgentLaunch::Gemini(options) if options.native_acp)
                    && let Some((model, Some(level))) = value.as_str().and_then(|wanted|
                        crate::agents::gemini::launch::native_model_selection(wanted, &self.offered_values("model")))
                {
                    let effort_id = ["thought_level", "effort", "reasoning_effort"].into_iter()
                        .find(|id| !self.offered_values(id).is_empty()).unwrap_or("thought_level");
                    if !self.offered_values(effort_id).contains(&level) {
                        let _ = reply.send(Err(DesktopError::unsupported("This Gemini model does not offer the requested thinking level")));
                        return true;
                    }
                    let transport = self.transport.clone();
                    let internal = self.internal.clone();
                    let timeout = self.config.timeouts.control;
                    tokio::spawn(async move {
                        let result = async {
                            transport.request("session/set_config_option", json!({"sessionId":session_id,"configId":"model","value":model}), timeout).await?;
                            transport.request("session/set_config_option", json!({"sessionId":session_id,"configId":effort_id,"value":level}), timeout).await
                        }.await;
                        let _ = internal.send(Internal::SetConfigResult { result, reply }).await;
                    });
                    return true;
                }
                let params = match errors::set_config_option_params(&session_id, &config_id, &value) {
                    Ok(params) => params,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return true;
                    }
                };
                let timeout = self.config.timeouts.control;
                self.spawn_request(
                    "session/set_config_option",
                    params,
                    timeout,
                    None,
                    move |result| Internal::SetConfigResult { result, reply },
                );
            }
            Command::Snapshot { reply } => {
                let _ = reply.send(self.snapshot());
            }
            Command::StopBackground { task_id, reply } => {
                let Some(task) = self.background.get(&task_id) else {
                    let _ = reply.send(Err(DesktopError::not_ready("no such background task in this session")));
                    return true;
                };
                if task.state != BackgroundTaskState::Running {
                    let _ = reply.send(Ok(()));
                    return true;
                }
                if !task.can_stop {
                    let _ = reply.send(Err(DesktopError::not_ready("Update the Claude provider and reopen this session to stop individual background tasks.")));
                    return true;
                }
                let params = json!({"sessionId": self.expected_session_id, "asyncTaskId": task_id});
                self.spawn_request("_session/async_task/stop", params, self.config.timeouts.control, None,
                    move |result| Internal::StopBackgroundResult { task_id, result, reply });
            }
            Command::BackgroundTasks { reply } => {
                let _ = reply.send(self.background_list());
            }
            Command::History { after, limit, reply } => {
                let events: Vec<Arc<EventEnvelope>> = self
                    .history
                    .iter()
                    .filter(|e| e.sequence.0 > after)
                    .take(limit.clamp(1, HISTORY_LIMIT))
                    .cloned()
                    .collect();
                let _ = reply.send(events);
            }
            Command::Stop { reply } => {
                if self.stopping {
                    let _ = reply.send(Err(DesktopError::cancelled("stop already in progress")));
                    return true;
                }
                self.stopping = true;
                if let Some(rotation) = self.quota_rotation.take() {
                    self.abandon_rotation(rotation, DesktopError::cancelled("Chat attachment closed during account switch"));
                }
                self.flush_chunk();
                if let Some(exit) = self.exit.clone() {
                    let _ = reply.send(Ok(exit));
                    return false;
                }
                self.set_process(ProcessState::Closing);
                let active = self.reducer.is_active();
                let session_id = self.expected_session_id.clone();
                let attached = self.attachment == AttachmentState::Attached;
                let transport = self.transport.clone();
                let internal = self.internal.clone();
                let budget = self.config.timeouts.shutdown;
                tokio::spawn(async move {
                    let start = Instant::now();
                    if attached && active {
                        let _ = transport
                            .notify("session/cancel", json!({ "sessionId": session_id }))
                            .await;
                        time::sleep(limits::ACTIVE_TURN_CANCEL_GRACE).await;
                    }
                    if attached {
                        let _ = transport
                            .request(
                                "session/close",
                                json!({ "sessionId": session_id }),
                                limits::CLOSE_REQUEST_TIMEOUT,
                            )
                            .await;
                    }
                    let remaining = budget.saturating_sub(start.elapsed()).max(Duration::from_secs(1));
                    let exit = transport.shutdown(remaining).await;
                    let _ = internal.send(Internal::Stopped { exit, reply }).await;
                });
            }
        }
        true
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            account_id: self.config.account_id.clone(),
            leads_team: self.config.leads_team,
            handle: self.handle.clone(),
            provider: self.launch.provider(),
            web_available: crate::integrations::member_resources::WEB_SUPPORTED && self.config.builtin_web,
            agent_session_id: self.agent_session_id.clone(),
            quota_continuation: self.config.quota_continuation.clone(),
            process: self.process,
            attachment: self.attachment,
            capabilities: self.capabilities.clone(),
            foreground: self.reducer.foreground(),
            autonomous_turns: self.reducer.active_autonomous(),
            detached_calls: self.detached.clone(),
            tool_calls: self.tool_calls.clone(),
            background_tasks: self.background_list(),
            config_options: self.config_options.clone(),
            available_commands: self.available_commands.clone(),
            pending_steers: self.pending_steers.iter().cloned().collect(),
            queue: self.queue_view(),
            last_sequence: self.sequence,
            history_start: self.history.front().map(|e| e.sequence).unwrap_or(DecimalId(0)),
            history_dropped: self.history_dropped,
            exit: self.exit.clone(),
        }
    }

    async fn fail_bootstrap(&mut self, error: DesktopError) {
        if let Some(rotation) = self.quota_rotation.take() {
            self.abandon_rotation(rotation, error);
            return;
        }
        let locked = error.code == ErrorCode::Locked;
        self.set_attachment(if locked {
            AttachmentState::Locked
        } else {
            AttachmentState::Detached
        });
        self.set_process(ProcessState::Closing);
        let exit = self.transport.shutdown(self.config.timeouts.shutdown).await;
        self.exit = Some(exit.clone());
        self.set_process(ProcessState::Exited);
        self.end_background("[the session ended first]");
        if !self.exited_emitted {
            self.exited_emitted = true;
            self.emit(SessionEvent::Exited(exit));
        }
        if let Some(ready) = self.ready.take() {
            let _ = ready.send(Err(error));
        }
    }

    /// Returns false when the loop should exit.
    async fn handle_internal(&mut self, internal: Internal) -> bool {
        match internal {
            Internal::QuotaSelected { request_id, result } => {
                if let Some(prompt) = self.quota_pending.take_if(|prompt| prompt.id == request_id) {
                    if self.stopping || self.process == ProcessState::Exited {
                        self.reject_quota_prompt(prompt, DesktopError::cancelled("Chat attachment closed during account selection"));
                    } else if self.quota_context().is_none_or(|(quota, _, _)| quota.mode() != QuotaFallbackMode::Auto) {
                        self.write_prompt(prompt, None);
                    } else if !self.rotation_idle() {
                        self.reject_quota_prompt(prompt, DesktopError::conflict("Chat activity changed during account selection"));
                    } else {
                        match result {
                            Ok(Some(switch)) => self.rotate(prompt, switch).await,
                            Ok(None) => self.write_prompt(prompt, None),
                            Err(error) => self.reject_quota_prompt(prompt, error),
                        }
                    }
                }
            }
            Internal::InitializeResult(epoch, result) => {
                if epoch != self.bootstrap_epoch {
                    return true;
                }
                let attach = move |result| Internal::AttachResult(epoch, result);
                let result = match result {
                    Ok(value) => CapabilitySnapshot::from_initialize(&value),
                    Err(error) => Err(errors::map_transport_error(error)),
                };
                // A fork the agent cannot make is refused here, before the
                // session exists, so the caller can fall back to something else.
                let result = result.and_then(|snapshot| match &self.config.fork_from {
                    Some(_) if !snapshot.supports_fork => Err(DesktopError::unsupported(format!("{} cannot copy a session with its context", self.launch.provider().label()))),
                    _ => Ok(snapshot),
                });
                match result {
                    Ok(snapshot) => {
                        self.capabilities = Some(snapshot.clone());
                        self.emit(SessionEvent::Capabilities(Box::new(snapshot)));
                        self.set_process(ProcessState::Ready);
                        let session_id = self.expected_session_id.clone();
                        let cwd = self.launch.root().to_string_lossy().into_owned();
                        let control = self.config.timeouts.control;
                        let mut params = json!({ "cwd": cwd, "mcpServers": self.config.mcp_servers });
                        if let Some(meta) = self.launch.session_meta() {
                            params["_meta"] = meta;
                        }
                        if self.launch.is_resume() {
                            // `session/load` replays the whole session as
                            // updates before it answers. Progress-sensitive
                            // inactivity is enforced by the loop's tick; the
                            // request itself gets a long ceiling so large
                            // replays are not cut.
                            params["sessionId"] = Value::String(session_id);
                            self.set_attachment(AttachmentState::Replaying);
                            self.last_progress = Instant::now();
                            self.spawn_request(
                                "session/load",
                                params,
                                self.config.timeouts.turn,
                                None,
                                attach,
                            );
                        } else if let Some(source) = self.config.fork_from.clone() {
                            // The copy is made from the agent's transcript on
                            // disk, which can take a while for a long session.
                            params["sessionId"] = Value::String(source);
                            if let Some(at) = self.config.fork_at.clone() {
                                fork_point(&mut params, &at);
                            }
                            self.set_attachment(AttachmentState::New);
                            self.spawn_request("session/fork", params, self.config.timeouts.turn, None, attach);
                        } else {
                            self.set_attachment(AttachmentState::New);
                            self.spawn_request("session/new", params, control, None, attach);
                        }
                    }
                    Err(error) => self.fail_bootstrap(error).await,
                }
            }
            Internal::AttachResult(epoch, _) if epoch != self.bootstrap_epoch => {}
            Internal::AttachResult(_, result) => match result {
                Ok(value) => {
                    self.flush_chunk();
                    let returned = value
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let has_native_identity = returned.as_ref().is_some_and(|id| !id.is_empty()) || self.launch.is_resume();
                    if self.quota_rotation.is_some() && !has_native_identity {
                        self.fail_bootstrap(DesktopError::protocol("The replacement did not return a native session ID")).await;
                        return true;
                    }
                    let agent_session_id = returned.unwrap_or_else(|| self.expected_session_id.clone());
                    if self.launch.is_resume()
                        && matches!(&self.launch, AgentLaunch::Gemini(options) if options.native_acp)
                        && agent_session_id != self.expected_session_id
                    {
                        self.fail_bootstrap(DesktopError::not_ready("Antigravity did not load the requested conversation; reopen the original session")).await;
                        return true;
                    }
                    if agent_session_id != self.expected_session_id {
                        // On a new session the reservation was only a
                        // placeholder and the agent's own id is the expected
                        // answer. On a load, a different id back is news.
                        if self.launch.is_resume() {
                            self.emit(SessionEvent::Diagnostic {
                                text: format!(
                                    "{} attached session {agent_session_id} instead of {}",
                                    self.launch.provider().label(),
                                    self.expected_session_id
                                ),
                            });
                        }
                        self.expected_session_id = agent_session_id.clone();
                    }
                    self.agent_session_id = Some(agent_session_id.clone());
                    if let Some(options) = value.get("configOptions") {
                        self.config_options = self.shape_options(options.clone());
                    }
                    if self.quota_rotation.is_none() {
                        self.set_attachment(AttachmentState::Attached);
                    }
                    // The model and the permission mode are config options
                    // set once the session exists, not flags — so they are
                    // set here, and a refusal is reported rather than
                    // silently leaving the session on something else.
                    self.apply_session_config().await;
                    if let Some(rotation) = self.quota_rotation.take() {
                        self.finish_rotation(rotation, &agent_session_id).await;
                    } else if has_native_identity && let Ok(mut native_id) = self.native_id.write() {
                        *native_id = Some(agent_session_id);
                    }
                    if let Some(ready) = self.ready.take() {
                        let _ = ready.send(Ok(()));
                    }
                }
                Err(error) => {
                    self.flush_chunk();
                    let error = errors::map_transport_error(error);
                    self.fail_bootstrap(error).await;
                }
            },
            Internal::PromptWritten { request_id } => {
                // Keep guidance available if dispatch failed before writing.
                if let AgentLaunch::Gemini(options) = &mut self.launch {
                    options.initial_prompt_prefix = None;
                }
                self.emit(SessionEvent::Submission {
                    request_id: request_id.clone(),
                    state: SubmissionState::Writing,
                    message: None,
                    rate_limit: None,
                });
                // The prompt is in the transcript the moment the agent has
                // it. Agents echo it back too, but late — Claude Code after
                // its first tool calls — which put the user's own message
                // below the work it asked for.
                if let Some(blocks) = self.submitted_prompts.remove(&request_id) {
                    let content: Vec<ContentBlock> = blocks.iter().filter_map(|block| ContentBlock::from_value(block).ok()).collect();
                    let mut echo = EchoFilter::new(&content);
                    if let Some(prefix) = self.quota_echo_prefix.take() {
                        echo.expected = collapse(&format!("{prefix}{}", echo.expected));
                    }
                    self.echo = Some(echo);
                    self.steer_echoes.clear();
                    self.flush_chunk();
                    self.message_run = None;
                    self.enqueue_update(SessionUpdate::UserMessage(MessageUpdate {
                        message_id: format!("prompt-{request_id}"),
                        content,
                        replace: true,
                        has_content: true,
                    }));
                    self.flush_chunk();
                }
                // The prompt reaching the agent's input is the acceptance, and
                // waiting for the response would hold the caller for the whole
                // turn. The response still arrives; it is read as the turn's
                // outcome instead (see `PromptResult`).
                if let Some(reply) = self.pending_submits.remove(&request_id) {
                    self.last_progress = Instant::now();
                    self.apply_turn(TurnInput::PromptAccepted);
                    self.emit(SessionEvent::Submission {
                        request_id: request_id.clone(),
                        state: SubmissionState::Accepted,
                        message: None,
                        rate_limit: None,
                    });
                    if let Some(reply) = reply {
                        let _ = reply.send(Ok(SubmissionOutcome::Accepted));
                    }
                    // The queued prompt is the running turn now; the turn's
                    // own start went out above, so nothing reads a gap.
                    if self.queue_sending.take_if(|prompt| prompt.id == request_id).is_some() {
                        self.emit_queue();
                    }
                }
            }
            Internal::PromptResult { request_id, result } => {
                self.flush_chunk();
                if let Some(attempt) = self.quota_attempt.take_if(|attempt| attempt.id == request_id) {
                    match self.handle_quota_result(attempt, &result).await {
                        QuotaResult::Unchanged => {}
                        QuotaResult::Retrying => return true,
                        QuotaResult::Failed { error, handoff, retry_safe } => {
                            self.finish_quota_failure(request_id.clone(), error);
                            if retry_safe {
                                self.emit(SessionEvent::QuotaRetrySafe { request_id });
                            }
                            if let Some(handoff) = handoff {
                                self.emit(SessionEvent::QuotaHandoff { provider: handoff.provider, account_id: handoff.id });
                            }
                            return true;
                        }
                    }
                }
                self.submitted_prompts.remove(&request_id);
                let Some(reply) = self.pending_submits.remove(&request_id) else {
                    // Already answered at the write, so this is the turn's own
                    // outcome arriving — and it is the *only* notice the turn
                    // ever ends.
                    //
                    // ACP v1 has no `state_update`: the response's
                    // `stopReason` is the completion. Treating it as
                    // redundant left a finished turn reported as running for
                    // fifty-one minutes, which also meant the settle never
                    // ran and the agent's reported task moves were never
                    // applied.
                    match result {
                        Ok(value) => {
                            let stop_reason = value.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn").to_string();
                            self.apply_turn(TurnInput::StateUpdate {
                                state: "idle",
                                stop_reason: Some(&stop_reason),
                            });
                        }
                        Err(error) => {
                            let mapped = match error {
                                TransportError::Remote(rpc) => {
                                    self.note_limit_refusal(&rpc);
                                    errors::map_rpc(&rpc)
                                }
                                other => errors::map_transport_error(other),
                            };
                            self.emit(SessionEvent::Submission {
                                request_id,
                                state: SubmissionState::Rejected,
                                message: Some(mapped.message.clone()),
                                rate_limit: mapped.rate_limit,
                            });
                            self.apply_turn(TurnInput::PromptFailed { error: &mapped.message, rate_limit: mapped.rate_limit });
                        }
                    }
                    return true;
                };
                let outcome = match result {
                    Ok(_) => {
                        self.apply_turn(TurnInput::PromptAccepted);
                        self.emit(SessionEvent::Submission {
                            request_id: request_id.clone(),
                            state: SubmissionState::Accepted,
                            message: None,
                            rate_limit: None,
                        });
                        SubmissionOutcome::Accepted
                    }
                    Err(TransportError::Remote(rpc)) => {
                        self.note_limit_refusal(&rpc);
                        let error = errors::map_rpc(&rpc);
                        self.emit(SessionEvent::Submission {
                            request_id: request_id.clone(),
                            state: SubmissionState::Rejected,
                            message: Some(error.message.clone()),
                            rate_limit: error.rate_limit,
                        });
                        SubmissionOutcome::Rejected { error }
                    }
                    Err(other) => {
                        let error = errors::map_transport_error(other);
                        self.emit(SessionEvent::Submission {
                            request_id: request_id.clone(),
                            state: SubmissionState::OutcomeUnknown,
                            message: Some(error.message.clone()),
                            rate_limit: None,
                        });
                        SubmissionOutcome::OutcomeUnknown { error }
                    }
                };
                // A queued prompt the agent never took goes back to the
                // front rather than being lost with the reply nobody reads.
                match &outcome {
                    SubmissionOutcome::Rejected { error } | SubmissionOutcome::OutcomeUnknown { error } => {
                        let message = error.message.clone();
                        self.return_to_queue(&request_id, &message);
                    }
                    SubmissionOutcome::Accepted => {
                        if self.queue_sending.take_if(|prompt| prompt.id == request_id).is_some() {
                            self.emit_queue();
                        }
                    }
                }
                if let Some(reply) = reply {
                    let _ = reply.send(Ok(outcome));
                }
            }
            Internal::SteerResult { message_id, result, reply } => {
                self.flush_chunk();
                // An agent that echoed the steer under its own id has put it
                // in the transcript already.
                let echoed = !self.pending_steers.remove(&message_id);
                let blocks = self.steer_blocks.remove(&message_id);
                let (outcome, state) = match result {
                    // The agent injects the input into the running turn as it
                    // answers, so an answer is delivery.
                    Ok(_) => (SteerOutcome::Accepted { message_id: message_id.clone() }, SteerState::Delivered),
                    Err(TransportError::Remote(rpc)) => (SteerOutcome::Rejected { error: errors::map_rpc(&rpc) }, SteerState::Rejected),
                    Err(other) => (
                        SteerOutcome::OutcomeUnknown { error: errors::map_transport_error(other) },
                        SteerState::OutcomeUnknown,
                    ),
                };
                // "Send now" steered a queued prompt in. If the agent would
                // not take it, it goes back to the front of the queue.
                // A steer the agent took is in the transcript where it went
                // in, as a prompt is; its echo is swallowed. One it did not
                // take was never said, so nothing of it is swallowed either.
                if state != SteerState::Delivered {
                    self.steer_echoes.remove(&message_id);
                }
                if state == SteerState::Delivered
                    && !echoed
                    && let Some(blocks) = blocks
                {
                    let content: Vec<ContentBlock> = blocks.iter().filter_map(|block| ContentBlock::from_value(block).ok()).collect();
                    self.message_run = None;
                    self.enqueue_update(SessionUpdate::UserMessage(MessageUpdate {
                        message_id: message_id.clone(),
                        content,
                        replace: true,
                        has_content: true,
                    }));
                    self.flush_chunk();
                }
                if let Some(prompt) = self.queue_steers.remove(&message_id)
                    && state == SteerState::Rejected
                {
                    self.queue.push_front(prompt);
                    self.emit_queue();
                }
                self.emit(SessionEvent::Steer { message_id, state });
                if let Some(reply) = reply {
                    let _ = reply.send(Ok(outcome));
                }
            }
            Internal::SetConfigResult { result, reply } => {
                let outcome = match result {
                    Ok(value) => {
                        if let Some(options) = value.get("configOptions") {
                            self.config_options = self.shape_options(options.clone());
                            self.emit(SessionEvent::Update(SessionUpdate::ConfigOptions { config_options: self.config_options.clone() }));
                        }
                        Ok(value)
                    }
                    Err(error) => Err(errors::map_transport_error(error)),
                };
                let _ = reply.send(outcome);
            }
            Internal::StopBackgroundResult { task_id, result, reply } => {
                let outcome = match result {
                    Ok(value) if value.get("stopped").and_then(Value::as_bool) == Some(true) => {
                        if let Some(watch) = self.background_watches.remove(&task_id) { watch.abort(); }
                        if let Some(task) = self.background.get_mut(&task_id)
                            && task.state == BackgroundTaskState::Running
                        {
                            task.state = BackgroundTaskState::Stopped;
                            task.ending = Some("[stopped by user]".into());
                            task.ended_at_unix_ms = Some(now_unix_ms() as i64);
                            let task = task.clone();
                            self.emit(SessionEvent::BackgroundTask(task));
                        }
                        Ok(())
                    }
                    Ok(_) if self.background.get(&task_id).is_some_and(|task| task.state != BackgroundTaskState::Running) => Ok(()),
                    Ok(_) => Err(DesktopError::not_ready("The provider could not stop this task. It may no longer be available.")),
                    Err(error) => Err(errors::map_transport_error(error)),
                };
                let _ = reply.send(outcome);
            }
            Internal::BackgroundEnded { task_id, state, exit_code, ending, ended_at_unix_ms } => {
                self.background_watches.remove(&task_id);
                if let Some(task) = self.background.get_mut(&task_id)
                    && !task.native_lifecycle
                    && task.state == BackgroundTaskState::Running
                {
                    task.state = state;
                    task.exit_code = exit_code;
                    task.ending = Some(ending);
                    task.ended_at_unix_ms = Some(ended_at_unix_ms);
                    let task = task.clone();
                    self.emit(SessionEvent::BackgroundTask(task));
                }
            }
            Internal::Stopped { exit, reply } => {
                if self.exit.is_none() {
                    self.handle_exit(exit.clone());
                }
                let _ = reply.send(Ok(exit));
                return false;
            }
        }
        true
    }
}

impl ActorState {
    /// Gives a message the agent streamed without an id one of its own.
    ///
    /// Consecutive chunks of one role are one message; anything else in
    /// between — a tool call, a plan, a message of the other role — starts a
    /// new one. Ids the agent did send are left alone and end the run.
    /// Ends a running turn that has stopped: nothing on the stream and no
    /// tool call in flight for `turn_inactivity`. The agent is asked to
    /// cancel, and the turn settles as failed with the reason, so a session
    /// is never left "running" behind a dead turn. A tool call in flight —
    /// an orchestrator's `await_jobs`, a long build — keeps it alive.
    async fn check_stalled_turn(&mut self) {
        if !self.reducer.foreground().is_active() || !self.open_tools.is_empty() {
            return;
        }
        let quiet = self.last_progress.elapsed();
        if quiet <= self.config.timeouts.turn_inactivity {
            return;
        }
        let minutes = quiet.as_secs() / 60;
        if let Some(session_id) = self.agent_session_id.clone().or_else(|| Some(self.expected_session_id.clone())) {
            let _ = self.transport.notify("session/cancel", json!({ "sessionId": session_id })).await;
        }
        self.last_progress = Instant::now();
        let message = format!("the turn made no progress for {minutes} min and was cancelled");
        self.emit(SessionEvent::Diagnostic { text: message.clone() });
        if let Some(attempt) = &mut self.quota_attempt {
            attempt.stream_intact = false;
        }
        self.apply_turn(TurnInput::PromptFailed { error: &message, rate_limit: None });
    }

    fn name_message(&mut self, update: SessionUpdate) -> SessionUpdate {
        let role = match &update {
            SessionUpdate::UserMessage(_) => "user",
            SessionUpdate::AgentMessage(_) => "agent",
            SessionUpdate::AgentThought(_) => "thought",
            // Usage and config changes arrive mid-message and do not end it.
            SessionUpdate::Usage(_) | SessionUpdate::ConfigOptions { .. } | SessionUpdate::AvailableCommands { .. } => {
                return update;
            }
            _ => {
                self.message_run = None;
                return update;
            }
        };
        if update.message_id().is_some_and(|id| !id.is_empty()) {
            self.message_run = None;
            return update;
        }
        let id = match &self.message_run {
            Some((running, id)) if *running == role => id.clone(),
            _ => {
                self.message_serial += 1;
                let id = format!("{role}-{}-{}", self.generation(), self.message_serial);
                self.message_run = Some((role, id.clone()));
                id
            }
        };
        update.with_message_id(id)
    }
}

/// Recognises the agent's echo of a prompt the transcript already shows.
///
/// The echo may come whole or in chunks, and may carry the prompt's text
/// alone. Text is compared with whitespace collapsed; while everything echoed
/// so far is part of the prompt, it is dropped. Anything else — a steer, a
/// message the agent made up — ends the filter and is shown.
#[derive(Debug)]
struct EchoFilter {
    expected: String,
    seen: String,
    active: bool,
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl EchoFilter {
    fn new(content: &[ContentBlock]) -> Self {
        let text: String = content.iter().filter_map(|block| if let ContentBlock::Text { text } = block { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n");
        Self { expected: collapse(&text), seen: String::new(), active: true }
    }

    /// What the echo has said so far, with this message, if it is still
    /// this filter's echo; `None` when it is something else.
    fn continues(&self, message: &MessageUpdate) -> Option<String> {
        if !self.active {
            return None;
        }
        let text: String = message.content.iter().filter_map(|block| if let ContentBlock::Text { text } = block { Some(text.as_str()) } else { None }).collect();
        let seen = if message.replace { text } else { format!("{}{text}", self.seen) };
        let candidate = collapse(&seen);
        if candidate.is_empty() && message.content.iter().all(|block| !matches!(block, ContentBlock::Text { .. })) {
            // Images or resources only: part of the prompt's own blocks.
            return Some(self.seen.clone());
        }
        (!candidate.is_empty() && self.expected.contains(&candidate)).then_some(seen)
    }
}

/// Whether a user message is the late echo of something already shown. The
/// first filter it continues takes it; one that matches none ends them all,
/// so a real message from the person is never swallowed afterwards.
fn swallow_echo<'a>(echoes: impl Iterator<Item = &'a mut EchoFilter>, message: &MessageUpdate) -> bool {
    let mut echoes: Vec<&mut EchoFilter> = echoes.collect();
    for echo in echoes.iter_mut() {
        if let Some(seen) = echo.continues(message) {
            echo.seen = seen;
            return true;
        }
    }
    for echo in echoes {
        echo.active = false;
    }
    false
}

/// The option id to answer a permission request with, when the policy is to
/// allow it.
///
/// ACP leaves the options to the agent; the adapter's are `allow_once`,
/// `allow_always`, `reject_once`, `reject_always`, each with a `kind`. The
/// `kind` is what is matched, because it is the part ACP defines, and
/// `allow_once` is preferred over `allow_always`: a run that quietly widens
/// what the workspace allows for every future session is not something a
/// permission answer should be able to do.
fn allow_option(params: Option<&Value>) -> Option<String> {
    let options = params?.get("options")?.as_array()?;
    let by_kind = |wanted: &str| {
        options
            .iter()
            .find(|option| option.get("kind").and_then(Value::as_str) == Some(wanted))
            .and_then(|option| option.get("optionId").or_else(|| option.get("id")))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    by_kind("allow_once").or_else(|| by_kind("allow_always"))
}

/// A file time as the milliseconds the interface counts in.
fn unix_ms(time: std::time::SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as i64).unwrap_or(0)
}

pub(super) fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn text_rate_limit(text: &str) -> RateLimit {
    RateLimit {
        reset_at_unix_ms: claude::quota::rate_limit_from_text(text, now_unix_ms() / 1000)
            .reset_at_unix.and_then(|seconds| seconds.checked_mul(1000)),
    }
}

fn request_id_string(id: &RequestId) -> String {
    match id {
        RequestId::Number(number) => number.to_string(),
        RequestId::String(text) => text.clone(),
        RequestId::Null => "null".into(),
    }
}

async fn run_loop(
    mut state: ActorState,
    mut commands: mpsc::Receiver<Command>,
    mut incoming: mpsc::Receiver<Incoming>,
    mut internal: mpsc::Receiver<Internal>,
) {
    state.initialize_transport();
    let mut tick = time::interval(Duration::from_secs(1));
    let mut incoming_open = true;

    loop {
        if let Some(replacement) = state.replacement_incoming.take() {
            let previous = std::mem::replace(&mut incoming, replacement);
            if let Some(rotation) = &mut state.quota_rotation {
                rotation.previous.incoming = Some(previous);
            }
            incoming_open = true;
        }
        // Nobody holds the session and its process is gone, as after a failed
        // start: what it was launched with is let go. `tick` brings it here.
        if state.process == ProcessState::Exited && state.ready.is_none() && commands.is_closed() && commands.is_empty() {
            break;
        }
        let chunk_deadline = state.chunk_deadline;
        tokio::select! {
            biased;

            Some(message) = internal.recv() => {
                // Whatever the agent sent before this reply is handled before
                // it. A reply reaches `internal` through the request's own
                // task, so it can overtake updates already queued on
                // `incoming` — and a turn would then settle before its last
                // message was seen.
                if incoming_open {
                    while let Ok(item) = incoming.try_recv() {
                        state.handle_incoming(item).await;
                        if state.replacement_incoming.is_some() {
                            break;
                        }
                    }
                }
                if !state.handle_internal(message).await {
                    break;
                }
            }
            item = incoming.recv(), if incoming_open => {
                match item {
                    Some(item) => state.handle_incoming(item).await,
                    None => {
                        incoming_open = false;
                        if let Some(attempt) = &mut state.quota_attempt {
                            attempt.stream_intact = false;
                        }
                    }

                }
            }
            Some(command) = commands.recv() => {
                if !state.handle_command(command).await {
                    break;
                }
            }
            _ = async {
                match chunk_deadline {
                    Some(deadline) => time::sleep_until(deadline).await,
                    None => std::future::pending::<()>().await,
                }
            } => {
                state.flush_chunk();
            }
            _ = tick.tick() => {
                state.check_stalled_turn().await;
                if state.attachment == AttachmentState::Replaying
                    && state.ready.is_some()
                    && state.last_progress.elapsed() > state.config.timeouts.resume_inactivity
                {
                    let error = DesktopError::outcome_unknown(format!(
                        "session/load made no progress for {} s",
                        state.config.timeouts.resume_inactivity.as_secs()
                    ));
                    state.fail_bootstrap(error).await;
                    break;
                }
            }
            else => break,
        }
    }
    state.flush_chunk();
    // Commands that arrive after the loop ended see a closed channel and
    // resolve with NOT_READY through `SessionActor::send`.
}

/// Converts user text and optional media into ACP prompt blocks. Media is
/// validated by the attachment service before reaching here.
pub fn text_block(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

pub fn content_blocks_to_values(blocks: &[ContentBlock]) -> Vec<Value> {
    blocks
        .iter()
        .map(|block| serde_json::to_value(block).expect("content blocks serialize"))
        .collect()
}

/// A local agent's context size is the window ThingMaker served the model
/// with. Claude Code does not know a local model and reports a guess.
fn local_window(launch: &AgentLaunch, mut usage: crate::acp::updates::UsageUpdate) -> crate::acp::updates::UsageUpdate {
    if let AgentLaunch::Claude(launch) = launch
        && let Some(local) = launch.local.as_ref()
    {
        usage.size = Some(local.window);
    }
    usage
}

fn shape_local_options(launch: &AgentLaunch, options: Value) -> Value {
    let AgentLaunch::Claude(launch) = launch else { return options };
    let Some(local) = launch.local.as_ref().filter(|local| local.kind == crate::agents::local::LocalKind::Agent) else { return options };
    let Value::Array(list) = options else { return options };
    Value::Array(
        list.into_iter()
            .filter_map(|option| {
                let id = option.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
                let category = option.get("category").and_then(Value::as_str).unwrap_or_default().to_string();
                if id == "model" || category == "model" {
                    Some(serde_json::json!({
                        "id": id, "name": "Model", "category": "model", "type": "select",
                        "currentValue": local.model,
                        "options": [{ "value": local.model, "name": local.model, "description": "Local agent" }]
                    }))
                } else if id == "mode" {
                    Some(option)
                } else {
                    // Effort, Fast mode, Ultracode and the rest are Claude's
                    // own and mean nothing to Ollama.
                    None
                }
            })
            .collect(),
    )
}

/// Claude Code leaves its task-list tools (TaskCreate, TaskUpdate, TaskList)
/// out of SDK sessions unless this is set. With them, the agent keeps a list
/// of steps for longer work, which `claude-agent-acp` reports as the session's
/// plan: the checklist above the composer and the office's whiteboard.
fn task_list_switch(launch: &AgentLaunch) -> Option<(&'static str, &'static str)> {
    matches!(launch, AgentLaunch::Claude(_)).then_some(("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1"))
}

/// Where a `session/fork` copy ends: the message as the agent named it,
/// under the `_meta` key `claude-agent-acp` reads (JetBrains AIR's fork
/// point), kept beside whatever `_meta` the launch already sends.
fn fork_point(params: &mut Value, message_id: &str) {
    if !params.get("_meta").is_some_and(Value::is_object) {
        params["_meta"] = json!({});
    }
    params["_meta"]["jetbrains"] = json!({ "air": { "fork": { "version": 1, "messageId": message_id } } });
}

#[cfg(test)]
mod task_list_tests {
    use super::*;

    #[test]
    fn claude_sessions_get_their_task_list_tools_and_others_are_left_alone() {
        let claude = AgentLaunch::Claude(claude::ClaudeLaunchOptions::new("/work", "/usr/bin/node", vec!["adapter.js".into()]));
        assert_eq!(task_list_switch(&claude), Some(("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")));
        let codex = AgentLaunch::Codex(codex::CodexLaunchOptions::new("/work", "/usr/bin/codex"));
        assert_eq!(task_list_switch(&codex), None);
    }

    #[test]
    fn a_local_agent_offers_its_own_model_and_not_claudes() {
        use crate::agents::local::{LocalKind, LocalTarget};
        let mut options = crate::agents::claude::launch::ClaudeLaunchOptions::new("/w", "/usr/bin/node", vec!["adapter.js".into()]);
        options.local = Some(LocalTarget { kind: LocalKind::Agent, model: "qwen3:8b".into(), served: "qwen3:8b-thingmaker-16k".into(), window: 16384, home: "/d".into() });
        let local = AgentLaunch::Claude(options);
        let advertised = json!([
            { "id": "mode", "category": "mode", "currentValue": "acceptEdits", "options": [] },
            { "id": "model", "category": "model", "currentValue": "default", "options": [{ "value": "opus" }, { "value": "sonnet" }] },
            { "id": "effort", "category": "thought_level", "currentValue": "high", "options": [] },
            { "id": "ultracode", "category": "other", "currentValue": "off", "options": [] }
        ]);
        let shaped = shape_local_options(&local, advertised.clone());
        let ids: Vec<&str> = shaped.as_array().unwrap().iter().filter_map(|o| o["id"].as_str()).collect();
        assert_eq!(ids, ["mode", "model"]);
        assert_eq!(shaped[1]["currentValue"], json!("qwen3:8b"));
        let claude = AgentLaunch::Claude(crate::agents::claude::launch::ClaudeLaunchOptions::new("/w", "/usr/bin/node", vec!["adapter.js".into()]));
        assert_eq!(shape_local_options(&claude, advertised.clone()), advertised, "Claude's own sessions are untouched");
    }

    #[test]
    fn a_local_agents_context_size_is_the_window_it_was_served_with() {
        use crate::acp::updates::UsageUpdate;
        use crate::agents::local::{LocalKind, LocalTarget};
        let mut options = crate::agents::claude::launch::ClaudeLaunchOptions::new("/w", "/usr/bin/node", vec!["adapter.js".into()]);
        options.local = Some(LocalTarget { kind: LocalKind::Agent, model: "qwen3:8b".into(), served: "qwen3:8b-thingmaker-16k".into(), window: 16384, home: "/d".into() });
        let reported = UsageUpdate { used: Some(9000), size: Some(200_000), meta: None };
        assert_eq!(local_window(&AgentLaunch::Claude(options), reported.clone()).size, Some(16384));
        let claude = AgentLaunch::Claude(crate::agents::claude::launch::ClaudeLaunchOptions::new("/w", "/usr/bin/node", vec!["adapter.js".into()]));
        assert_eq!(local_window(&claude, reported).size, Some(200_000), "Claude's own sessions keep what they report");
    }
}
