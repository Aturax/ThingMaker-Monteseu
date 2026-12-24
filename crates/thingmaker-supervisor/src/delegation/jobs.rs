//! Jobs: tasks an orchestrator handed to a worker, and the service that runs
//! them.
//!
//! A job is one turn of a worker session. The worker is an ordinary session
//! actor on whichever provider the combo named, opened by the host (which
//! knows how to find and launch each provider) through [`WorkerLauncher`].
//! The service submits the task, watches the worker's stream until the turn
//! settles, and keeps the worker's last message as the job's result. The
//! worker stays open, so a follow-up (`continue_job`) keeps its context.
//!
//! Everything is asynchronous on purpose: `delegate` answers with a job id at
//! once and `await_jobs` waits under a bound, because an MCP client gives up
//! on a tool call long before real work is done.

pub mod chat;
mod quota_choice;

pub use quota_choice::{QuotaChoice, QuotaChoiceScope, QuotaPickerAccount, QuotaTargetModelView, QuotaTargetView};
use quota_choice::{ChoiceOutcome, ScopedChoice};

use std::{
    collections::HashMap,
    future::Future,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::{combo::{AccountKey, Combo, QuotaBook, Route, WorkerSlot, route_with}, start::{StartBlock, start_block}};
use crate::quota_fallback::{Candidate, QuotaFallbackMode, Resolution, Wanted, resolve};
use crate::{
    DesktopError,
    acp::updates::{ContentBlock, SessionUpdate},
    agents::{Provider, events::QuotaSnapshot},
    supervisor::{SessionActor, SessionEvent, SubmissionOutcome, TurnEffect, TurnPhase},
};

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// Running jobs one orchestrator may have at once. More would be several
/// agent processes on one machine competing for the same files.
pub const MAX_RUNNING_JOBS: usize = 6;
/// The longest `await_jobs` blocks, whatever it is asked for. Below the tool
/// timeouts the providers are launched with.
pub const MAX_AWAIT: Duration = Duration::from_secs(20 * 60);
pub const DEFAULT_AWAIT: Duration = Duration::from_secs(5 * 60);
/// A result is the worker's report, not its transcript.
pub const RESULT_CHARS: usize = 24_000;
/// Jobs one worker session takes before it is closed and a fresh one opened:
/// reuse saves a start and keeps the provider's prompt cache warm, but each
/// job adds to the context the next one pays for.
pub const MAX_WORKER_REUSE: usize = 4;
/// How long a worker with nothing to do stays open for the next job.
pub const WORKER_IDLE: Duration = Duration::from_secs(5 * 60);
const TASK_CHARS: usize = 40_000;
/// The project brief an orchestrator keeps for its workers; attached to
/// every first task a worker gets, so it starts knowing the project.
pub const BRIEF_PATH: &str = "docs/big-thing/BRIEF.md";
/// How much of the brief rides along with a task.
const BRIEF_CHARS: usize = 8_000;

/// The project's brief, when the orchestrator has written one.
pub fn read_brief(root: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(BRIEF_PATH)).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| cap(text, BRIEF_CHARS))
}

/// What a job does when its worker hits a temporary limit — Codex's image
/// limit, an account window, an overloaded server: wait, then try again in
/// the same worker session, which keeps its context.
///
/// The wait is the provider's own reset time when it names one within
/// `max_wait_secs`, else `first_delay_secs`, growing by `step_secs` each try
/// up to `max_delay_secs`. After `max_attempts`, or once the job has waited
/// `max_wait_secs` in all, it fails and says why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RetryPolicy {
    pub enabled: bool,
    pub first_delay_secs: u64,
    pub step_secs: u64,
    pub max_delay_secs: u64,
    pub max_attempts: u32,
    pub max_wait_secs: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { enabled: true, first_delay_secs: 300, step_secs: 300, max_delay_secs: 900, max_attempts: 6, max_wait_secs: 2 * 3600 }
    }
}

impl RetryPolicy {
    /// The wait before try `attempt` (1-based) when the provider names no reset.
    pub fn delay(&self, attempt: u32) -> Duration {
        let secs = self.first_delay_secs.saturating_add(self.step_secs.saturating_mul(u64::from(attempt.saturating_sub(1))));
        Duration::from_secs(secs.min(self.max_delay_secs.max(self.first_delay_secs)))
    }
}

/// A temporary limit a turn ran into, and when the provider says it lifts.
#[derive(Debug, Clone, PartialEq)]
struct Limit {
    reason: String,
    resets_at_unix_ms: Option<u64>,
    /// The capability it is a limit on (`image`), when it is not the account.
    capability: Option<&'static str>,
    /// A usage limit (the account's or a capability's), as against a
    /// temporary error: the only kind an orchestrator on autopilot waits out
    /// for as long as it takes.
    quota: bool,
}

/// A wait the job is about to go through.
#[derive(Debug, Clone)]
struct Wait {
    limit: Limit,
    /// What the worker said before it stopped, kept if the job gives up.
    partial: Option<String>,
}

/// How often a job asks again whether its worker can start, when that could
/// not be checked, and the longest it waits before each.
const START_CHECK_RETRIES: u32 = 6;
const START_CHECK_DELAY: Duration = Duration::from_secs(20);

/// Why waiting ended without a retry.
enum Stop {
    Cancelled,
    GiveUp(String),
    Ask,
}


/// What the host is asked to open for a job.
#[derive(Debug, Clone)]
pub struct WorkerSpec {
    /// The orchestrator's attachment handle.
    pub orchestrator: String,
    pub root: PathBuf,
    pub slot: WorkerSlot,
    pub account: AccountKey,
    pub job_id: String,
    /// A name for the worker's session in the sidebar.
    pub title: String,
    /// The token the worker's own reduced `team` server authenticates with
    /// (memory and board, no delegation), for a provider that can load one.
    pub mcp_token: Option<String>,
    pub resume: Option<String>,
    /// Revision recorded for a conversation being reopened.
    pub resume_revision: Option<String>,
}

/// Who is calling the `team` server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    Orchestrator { session: String, provider: Provider, root: PathBuf },
    Worker { orchestrator: String, provider: Provider, root: PathBuf, name: String, job_id: String },
}

impl Caller {
    pub fn root(&self) -> &std::path::Path {
        match self {
            Self::Orchestrator { root, .. } | Self::Worker { root, .. } => root,
        }
    }

    /// The orchestrator session the call belongs to.
    pub fn orchestrator(&self) -> &str {
        match self {
            Self::Orchestrator { session, .. } => session,
            Self::Worker { orchestrator, .. } => orchestrator,
        }
    }

    pub fn provider(&self) -> Provider {
        match self {
            Self::Orchestrator { provider, .. } | Self::Worker { provider, .. } => *provider,
        }
    }

    /// How the caller signs what it writes: `claude`, or `codex · luna`.
    pub fn author(&self) -> String {
        match self {
            Self::Orchestrator { provider, .. } => format!("{} · orchestrator", provider.as_str()),
            Self::Worker { provider, name, .. } => format!("{} · {name}", provider.as_str()),
        }
    }
}

/// Tools another service answers on the same `team` server: Big Thing's
/// protocol, the shared memory and the board (ADR-010).
pub trait TeamExtension: Send + Sync {
    fn tools(&self, caller: &Caller) -> Vec<serde_json::Value>;
    /// Extra lines for the server's instructions.
    fn instructions(&self, caller: &Caller) -> Option<String>;
    /// The tool's result, or `None` when the tool is not this extension's.
    fn call(&self, caller: &Caller, name: &str, arguments: &serde_json::Value) -> Option<BoxFuture<serde_json::Value>>;
}

/// The host's side: opening a worker session, and forgetting one.
pub trait WorkerLauncher: Send + Sync {
    fn quota_fallback_enabled(&self) -> bool { false }

    fn quota_fallback_mode(&self) -> QuotaFallbackMode {
        QuotaFallbackMode::from_legacy(Some(self.quota_fallback_enabled()))
    }

    fn quota_picker_accounts(&self) -> BoxFuture<Vec<QuotaPickerAccount>> {
        Box::pin(async { Vec::new() })
    }

    fn quota_candidates(&self, _wanted: &Wanted) -> BoxFuture<Vec<Candidate>> {
        Box::pin(async { Vec::new() })
    }

    fn quota_switch_candidates(&self, wanted: &Wanted) -> BoxFuture<Vec<Candidate>> {
        self.quota_candidates(wanted)
    }

    fn account(&self, _orchestrator: &str, slot: &WorkerSlot) -> AccountKey {
        AccountKey::for_slot(slot)
    }

    /// Identity of account/configuration and resolved resources. A changed
    /// revision must never reuse a conversation with the old tool context.
    /// `orchestrator` is the leader's attachment handle: the account a
    /// worker runs on can follow its leader's.
    fn revision(&self, _orchestrator: &str, _root: &std::path::Path, slot: &WorkerSlot) -> Result<Option<String>, DesktopError> {
        Ok(Some(serde_json::json!([slot.account_id, slot.resources]).to_string()))
    }
    /// Whether `slot`, with the account it resolves to, can start with the
    /// configuration saved for it. Asked when the team is listed and again
    /// before a worker is chosen, so a member that would only fail at launch is
    /// not offered. Free of side effects, and never asked under the state lock:
    /// it may read the disk, but runs no process and uses no network. A host
    /// with more to check overrides it.
    fn can_start(&self, _orchestrator: &str, _root: &std::path::Path, slot: &WorkerSlot) -> Result<(), StartBlock> {
        start_block(slot.provider, slot.model.as_deref(), slot.account_id.as_deref(), slot.resources.as_ref()).map_or(Ok(()), Err)
    }
    /// Does now whatever `can_start` needs an answer from that takes a process
    /// to find out, for any of `slots`. Its answers are kept, so it is cheap to
    /// ask again.
    fn refresh_start_checks(&self, _slots: Vec<WorkerSlot>) -> BoxFuture<()> {
        Box::pin(async {})
    }
    /// Opens a worker for `spec`. The actor is registered with the host like
    /// any other attachment, so the user can watch it.
    fn launch(&self, spec: WorkerSpec) -> BoxFuture<Result<SessionActor, DesktopError>>;
    /// Opens a worker and says the revision it opened with. A host that
    /// resolves the member's resources to launch it overrides this, so they
    /// are resolved once rather than once for the revision and again to launch.
    fn launch_with_revision(&self, spec: WorkerSpec) -> BoxFuture<Result<(SessionActor, Option<String>), DesktopError>> {
        let mut resolved = spec.slot.clone();
        resolved.account_id = Some(spec.account.id.clone());
        let revision = self.revision(&spec.orchestrator, &spec.root, &resolved);
        let launch = self.launch(spec);
        Box::pin(async move {
            let revision = revision?;
            Ok((launch.await?, revision))
        })
    }
    /// A worker the service has stopped; the host drops its registration.
    fn released(&self, worker_handle: &str);
    /// Whether the host already has a live attachment on this conversation,
    /// by the id its provider keeps it under. A closed worker's conversation
    /// is an ordinary session the person can open; reopening it for a chat
    /// message then would start a second process writing the same transcript.
    fn attached(&self, _agent_session_id: &str) -> bool {
        false
    }
    /// Reads an account's quota now, without spending a model turn, so the
    /// team lists it before any job has run there. `Ok(None)` when it cannot
    /// be read at the moment; a host without a reader says that for all.
    fn read_quota(&self, _account: &AccountKey) -> BoxFuture<Result<Option<QuotaSnapshot>, String>> {
        Box::pin(async { Ok(None) })
    }
}

/// How old a quota reading may be before `list_workers` reads it again.
const QUOTA_FRESH_FOR: Duration = Duration::from_secs(120);
/// How long `list_workers` waits for the readings it asked for.
const QUOTA_READ_TIMEOUT: Duration = Duration::from_secs(25);

/// What a message says when its recipient's conversation is open elsewhere.
pub const WORKER_OPEN_ELSEWHERE: &str = "This worker's conversation is open in another ThingMaker session, so it was not reopened. Close that session, or write to the worker there.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Starting,
    Running,
    /// Stopped by a temporary limit; tried again at `retry_at_unix_ms`.
    Waiting,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    /// Holding a worker process busy now (a waiting job is not).
    pub fn is_active(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }
}

/// A job as the orchestrator and the UI see it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: String,
    /// The orchestrator's attachment handle.
    pub orchestrator: String,
    pub worker: String,
    pub provider: Provider,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub task: String,
    pub status: JobStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The worker asked for, when another one took the task, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rerouted_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<JobFallback>,
    /// The job this one follows up, in the same worker session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continues: Option<String>,
    /// The worker's attachment handle, once it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker_session: Option<String>,
    /// The id the worker's provider keeps its transcript under.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_session_id: Option<String>,
    pub tool_calls: u32,
    /// Retries after a temporary limit, so far.
    pub attempts: u32,
    /// What the job is waiting out, while it waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_quota_choice: Option<PendingQuotaChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_at_unix_ms: Option<u64>,
    pub started_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at_unix_ms: Option<u64>,
    /// The worker's session was closed: idle too long, or its orchestrator ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worker_closed: bool,
    /// Taken by a worker that had already done an earlier job, keeping its context.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub warm: bool,
    /// Started by a message from another agent, not by the orchestrator's
    /// `delegate`: it takes none of the orchestrator's job slots and is not
    /// among the jobs it awaits by default.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chat: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobFallback {
    pub from_account: String,
    pub to_account: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingQuotaChoice {
    pub id: String,
    pub provider: Provider,
    pub account_id: String,
    pub pool: super::combo::CooldownPool,
    pub resets_at_unix_ms: Option<u64>,
    pub reason: String,
}

/// Why a job ended when its session was closed under it: the work itself was
/// neither finished nor called off.
pub const SESSION_ENDED: &str = "the orchestrator session ended";
/// ...and why when it was called off by name: by the person or its orchestrator.
pub const CALLED_OFF: &str = "cancelled";
/// ...and when only its worker's turn was: stopped in the worker's own
/// session, or because that session was closing.
pub const TURN_INTERRUPTED: &str = "the worker's turn was interrupted";

/// What `delegate` takes. Serialised too: the host keeps the request of an
/// unfinished job, so it can be given out again after a restart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DelegateArgs {
    pub task: String,
    #[serde(default)]
    pub worker: Option<String>,
    #[serde(default)]
    pub capability: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    /// A finished job whose worker should take this as a follow-up.
    #[serde(default)]
    pub continue_job: Option<String>,
    /// Only the named worker may take the job: a limit is waited out rather
    /// than the job moving to another worker. Set by ThingMaker's own
    /// services (Ultra-Review's reviewers), never by an agent's tool call.
    #[serde(skip)]
    pub pinned: bool,
}

/// The team a job routes against: for a pinned job, its own worker alone, so
/// the router has nobody to move it to. A local lead's team is its local
/// helpers only: a private session's work never leaves the computer.
fn team_for(combo: &Combo, args: &DelegateArgs, lead: Provider) -> Combo {
    let mut team = match args.worker.as_deref().filter(|_| args.pinned).and_then(|name| combo.worker(name)) {
        Some(named) => Combo { workers: vec![named.clone()], ..combo.clone() },
        None => combo.clone(),
    };
    if lead == Provider::Local {
        team.workers.retain(|worker| worker.provider == Provider::Local);
    }
    team
}

/// The number in a `job-<n>` id.
pub fn job_number(id: &str) -> Option<u64> {
    id.strip_prefix("job-")?.parse().ok()
}

struct Orchestrator {
    chat: chat::Room,
    provider: Provider,
    root: PathBuf,
    combo: Combo,
    token: String,
}

struct JobRecord {
    /// What it was asked for, whole: the view's task is cut short.
    request: DelegateArgs,
    account: AccountKey,
    address: String,
    chat_message: Option<usize>,
    view: JobView,
    slot: WorkerSlot,
    revision: Option<String>,
    substitute: bool,
    quota_answer: Option<QuotaChoice>,
    quota_switch_from: Option<WorkerSlot>,
    actor: Option<SessionActor>,
    /// The worker's own MCP token, while its session is open.
    token: Option<String>,
}

struct WorkerIdentity {
    orchestrator: String,
    provider: Provider,
    root: PathBuf,
    name: String,
    job_id: String,
}

#[derive(Default)]
struct State {
    orchestrators: HashMap<String, Orchestrator>,
    tokens: HashMap<String, String>,
    worker_tokens: HashMap<String, WorkerIdentity>,
    jobs: HashMap<String, JobRecord>,
    /// Job ids per orchestrator, oldest first.
    order: HashMap<String, Vec<String>>,
    serial: u64,
    /// The last job number a previous run of ThingMaker is known to have used.
    earlier: u64,
    quota_redirects: HashMap<(AccountKey, super::combo::CooldownPool), ScopedChoice>,
    retry: RetryPolicy,
    /// Orchestrators on autopilot: their jobs wait out a usage limit until
    /// it resets, past the policy's patience and its number of tries.
    patient: std::collections::HashSet<String>,
}

struct Inner {
    launcher: Arc<dyn WorkerLauncher>,
    on_change: Box<dyn Fn(&JobView) + Send + Sync>,
    state: Mutex<State>,
    quotas: Mutex<QuotaBook>,
    changed: watch::Sender<u64>,
    extensions: std::sync::RwLock<Vec<Arc<dyn TeamExtension>>>,
    reaper: std::sync::atomic::AtomicBool,
    idle: Mutex<Duration>,
    /// Local models share this computer's GPU, so one local job runs at a
    /// time; two side by side would each crawl.
    local_gate: Arc<tokio::sync::Semaphore>,
    /// Who hears what happens in the sessions' chats.
    chat_listener: std::sync::RwLock<Option<chat::ChatListener>>,
    /// How long a chat message waits for its recipient.
    chat_expiry: Mutex<Duration>,
}

/// What a local job waiting its turn says.
pub const LOCAL_WAIT_REASON: &str = "Waiting for the local model: one local job runs at a time";

/// The delegation service. Cloning shares it.
#[derive(Clone)]
pub struct Delegation {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Delegation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delegation").finish_non_exhaustive()
    }
}

pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn cap(text: &str, chars: usize) -> String {
    if text.chars().count() <= chars {
        return text.to_string();
    }
    let head: String = text.chars().take(chars).collect();
    format!("{head}\n… [cut at {chars} characters]")
}

impl Delegation {
    /// `on_change` hears every change to every job, for the UI.
    pub fn new(launcher: Arc<dyn WorkerLauncher>, on_change: impl Fn(&JobView) + Send + Sync + 'static) -> Self {
        Self::with_quota_book(launcher, on_change, QuotaBook::default())
    }

    pub fn with_quota_book(launcher: Arc<dyn WorkerLauncher>, on_change: impl Fn(&JobView) + Send + Sync + 'static, quotas: QuotaBook) -> Self {
        let (changed, _) = watch::channel(0);
        Self {
            inner: Arc::new(Inner {
                launcher,
                on_change: Box::new(on_change),
                state: Mutex::new(State::default()),
                quotas: Mutex::new(quotas),
                changed,
                extensions: std::sync::RwLock::new(Vec::new()),
                reaper: std::sync::atomic::AtomicBool::new(false),
                idle: Mutex::new(WORKER_IDLE),
                local_gate: Arc::new(tokio::sync::Semaphore::new(1)),
                chat_listener: std::sync::RwLock::new(None),
                chat_expiry: Mutex::new(chat::DELIVERY_EXPIRY),
            }),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn quotas(&self) -> std::sync::MutexGuard<'_, QuotaBook> {
        self.inner.quotas.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Accesses the live quota book under its own lock. Gather account and
    /// settings inputs before calling this method.
    pub fn with_quotas<T>(&self, f: impl FnOnce(&mut QuotaBook) -> T) -> T {
        f(&mut self.quotas())
    }

    pub(crate) fn quota_fallback_enabled(&self) -> bool {
        self.quota_fallback_mode() == QuotaFallbackMode::Auto
    }

    fn quota_fallback_mode(&self) -> QuotaFallbackMode {
        self.inner.launcher.quota_fallback_mode()
    }

    pub(crate) async fn quota_candidates(&self, wanted: &Wanted) -> Vec<Candidate> {
        self.inner.launcher.quota_candidates(wanted).await
    }

    /// Makes `session` an orchestrator with `combo`, and returns the token
    /// its ThingMaker MCP server authenticates with. Registering again keeps the
    /// token and replaces the combo.
    pub fn register(&self, session: &str, provider: Provider, root: PathBuf, combo: Combo) -> String {
        let mut state = self.state();
        if let Some(existing) = state.orchestrators.get_mut(session) {
            existing.combo = combo.normalized();
            existing.provider = provider;
            existing.root = root;
            return existing.token.clone();
        }
        let token = uuid::Uuid::new_v4().simple().to_string();
        state.tokens.insert(token.clone(), session.to_string());
        state.orchestrators.insert(session.to_string(), Orchestrator { chat: chat::Room::default(), provider, root, combo: combo.normalized(), token: token.clone() });
        token
    }

    /// The orchestrator a token belongs to.
    pub fn session_for_token(&self, token: &str) -> Option<String> {
        self.state().tokens.get(token).cloned()
    }

    /// Who a token belongs to: an orchestrator, or one of its workers.
    pub fn caller_for_token(&self, token: &str) -> Option<Caller> {
        let state = self.state();
        if let Some(session) = state.tokens.get(token) {
            let orchestrator = state.orchestrators.get(session)?;
            return Some(Caller::Orchestrator { session: session.clone(), provider: orchestrator.provider, root: orchestrator.root.clone() });
        }
        let worker = state.worker_tokens.get(token)?;
        Some(Caller::Worker { orchestrator: worker.orchestrator.clone(), provider: worker.provider, root: worker.root.clone(), name: worker.name.clone(), job_id: worker.job_id.clone() })
    }

    /// Adds another service's tools to every `team` server.
    /// Adds tools to the team server: Big Thing's, the phone's. Each is
    /// asked in the order it was added.
    pub fn add_extension(&self, extension: Arc<dyn TeamExtension>) {
        self.inner.extensions.write().unwrap_or_else(|poisoned| poisoned.into_inner()).push(extension);
    }

    pub fn extensions(&self) -> Vec<Arc<dyn TeamExtension>> {
        self.inner.extensions.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// The orchestrator's workspace root and provider.
    pub fn orchestrator_of(&self, session: &str) -> Option<(Provider, PathBuf)> {
        self.state().orchestrators.get(session).map(|orchestrator| (orchestrator.provider, orchestrator.root.clone()))
    }

    pub fn combo(&self, session: &str) -> Option<Combo> {
        self.state().orchestrators.get(session).map(|orchestrator| orchestrator.combo.clone())
    }

    /// Changes the team mid-session. The next `delegate` uses it; running
    /// jobs keep the worker they have.
    pub fn set_combo(&self, session: &str, combo: Combo) -> Result<Combo, DesktopError> {
        let mut state = self.state();
        let orchestrator = state.orchestrators.get_mut(session).ok_or_else(|| DesktopError::not_ready("this session has no team"))?;
        orchestrator.combo = combo.normalized();
        Ok(orchestrator.combo.clone())
    }

    /// The session is gone: its workers are stopped and its jobs forgotten.
    pub async fn release(&self, session: &str) {
        let (actors, finished) = {
            let mut state = self.state();
            let Some(orchestrator) = state.orchestrators.remove(session) else { return };
            state.tokens.remove(&orchestrator.token);
            state.worker_tokens.retain(|_, worker| worker.orchestrator != session);
            let ids = state.order.remove(session).unwrap_or_default();
            let mut actors = Vec::new();
            let mut finished = Vec::new();
            for id in ids {
                if let Some(mut record) = state.jobs.remove(&id) {
                    if !record.view.status.is_finished() {
                        record.view.status = JobStatus::Cancelled;
                        record.view.error = Some(SESSION_ENDED.into());
                        record.view.finished_at_unix_ms = Some(now_unix_ms());
                        finished.push(record.view.clone());
                    }
                    actors.extend(record.actor.take());
                }
            }
            (actors, finished)
        };
        for view in &finished {
            (self.inner.on_change)(view);
        }
        self.bump();
        let mut seen = std::collections::HashSet::new();
        for actor in actors {
            if seen.insert(actor.handle().id.clone()) {
                let _ = actor.stop().await;
                self.inner.launcher.released(&actor.handle().id);
            }
        }
    }

    pub fn note_account_quota(&self, account: AccountKey, snapshot: QuotaSnapshot) {
        if account.provider == snapshot.provider {
            self.quotas().note(account, snapshot);
        }
    }

    pub fn note_account_refusal(&self, account: &AccountKey) {
        self.note_account_refusal_for_model(account, None);
    }

    pub fn note_account_refusal_for_model(&self, account: &AccountKey, model: Option<&str>) {
        self.note_account_refusal_with_reset(account, model, None);
    }

    fn note_account_refusal_with_reset(&self, account: &AccountKey, model: Option<&str>, reset: Option<u64>) {
        let observed_at = now_unix_ms();
        self.quotas().note_refusal_with_reset(account, model, reset, observed_at);
    }

    pub fn quota(&self, account: &AccountKey) -> Option<QuotaSnapshot> {
        self.quotas().get(account).cloned()
    }

    /// Whether this account is currently out of quota.
    pub fn is_spent(&self, account: &AccountKey) -> bool {
        self.quotas().is_spent(account, now_unix_ms())
    }

    /// Jobs not finished, across every orchestrator: running, starting, or
    /// waiting for a limit to reset. What keeps the Mac awake.
    pub fn open_job_count(&self) -> usize {
        self.state().jobs.values().filter(|record| !record.view.status.is_finished()).count()
    }

    /// What a job was asked for, whole.
    pub fn request(&self, id: &str) -> Option<DelegateArgs> {
        self.state().jobs.get(id).map(|record| record.request.clone())
    }

    /// Numbers new jobs after `last`, the highest number a previous run used:
    /// a conversation that remembers `job-3` must not find somebody else's
    /// work under that name.
    pub fn number_jobs_after(&self, last: u64) {
        let mut state = self.state();
        state.serial = state.serial.max(last);
        state.earlier = state.earlier.max(last);
    }

    /// The session's jobs, oldest first.
    pub fn jobs(&self, session: &str) -> Vec<JobView> {
        let state = self.state();
        state.order.get(session).into_iter().flatten().filter_map(|id| state.jobs.get(id)).map(|record| record.view.clone()).collect()
    }

    pub fn job(&self, session: &str, id: &str) -> Result<JobView, String> {
        let state = self.state();
        match state.jobs.get(id) {
            Some(record) if record.view.orchestrator == session => Ok(record.view.clone()),
            _ if job_number(id).is_some_and(|number| number <= state.earlier) => Err(format!(
                "Job {id} was given out before ThingMaker was last closed, and its worker is gone. What it left in the workspace is still there: check it before giving the rest out again. The user is also offered to relaunch unfinished jobs."
            )),
            _ => Err(format!("No job {id:?} in this session.")),
        }
    }

    fn bump(&self) {
        self.inner.changed.send_modify(|value| *value = value.wrapping_add(1));
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut JobRecord)) -> bool {
        let view = {
            let mut state = self.state();
            let Some(record) = state.jobs.get_mut(id) else { return false };
            change(record);
            record.view.clone()
        };
        (self.inner.on_change)(&view);
        self.bump();
        true
    }

    /// The revision of each member a job for `args` could go to, worked out
    /// without the state lock held.
    fn candidate_revisions(&self, session: &str, args: &DelegateArgs) -> Revisions {
        let (team, follow_up) = {
            let state = self.state();
            let follow_up = args.continue_job.as_deref().and_then(|id| state.jobs.get(id)).map(|record| {
                (record.slot.name.clone(), record.substitute.then(|| record.account.clone()), record.quota_switch_from.as_ref().map(|_| record.slot.clone()))
            });
            (state.orchestrators.get(session).map(|orchestrator| (orchestrator.root.clone(), team_for(&orchestrator.combo, args, orchestrator.provider))), follow_up)
        };
        let Some((root, team)) = team else { return Revisions::default() };
        // A follow-up stays with its own worker; a new job may go to anyone.
        let members = team.workers.iter().filter(|slot| follow_up.as_ref().is_none_or(|(name, _, _)| *name == slot.name)).cloned().map(|slot| {
            let account = follow_up.as_ref().and_then(|(_, account, _)| account.clone()).unwrap_or_else(|| self.inner.launcher.account(session, &slot));
            let mut resolved = follow_up.as_ref().and_then(|(_, _, selected)| selected.clone()).unwrap_or_else(|| slot.clone());
            resolved.account_id = Some(account.id.clone());
            let block = self.inner.launcher.can_start(session, &root, &resolved).err().map(|block| block.reason());
            let revision = match &block {
                Some(reason) => Err(reason.clone()),
                None => self.inner.launcher.revision(session, &root, &resolved).map_err(|error| error.message),
            };
            MemberState { slot, account, block, revision }
        });
        Revisions { members: members.collect(), root, team }
    }

    /// The members of `combo` that cannot start, as `(name, reason)`. Asked of
    /// the host without the state lock held.
    fn blocked_members(&self, session: &str, root: &std::path::Path, combo: &Combo) -> Vec<(String, StartBlock)> {
        let blocked = |slot: &WorkerSlot| {
            let resolved = WorkerSlot { account_id: Some(self.inner.launcher.account(session, slot).id), ..slot.clone() };
            self.inner.launcher.can_start(session, root, &resolved).err().map(|block| (slot.name.clone(), block))
        };
        combo.workers.iter().filter_map(blocked).collect()
    }

    fn team_of(&self, session: &str) -> Option<(PathBuf, Combo)> {
        self.state().orchestrators.get(session).map(|orchestrator| (orchestrator.root.clone(), orchestrator.combo.clone()))
    }

    /// The members of `session`'s team that cannot start, as `(name, reason)`.
    pub fn blocked(&self, session: &str) -> Vec<(String, String)> {
        self.team_of(session).map(|(root, combo)| reasons(self.blocked_members(session, &root, &combo))).unwrap_or_default()
    }

    /// Settles, before a member is listed or chosen, what
    /// [`WorkerLauncher::can_start`] may only read.
    pub async fn refresh_start_checks(&self, session: &str) {
        if let Some((_, combo)) = self.team_of(session) {
            self.inner.launcher.refresh_start_checks(combo.workers).await;
        }
    }

    /// Starts a job and answers at once with its view.
    pub fn delegate(&self, session: &str, args: DelegateArgs) -> Result<JobView, String> {
        self.delegate_inner(session, args, None)
    }

    fn delegate_inner(&self, session: &str, args: DelegateArgs, chat_message: Option<usize>) -> Result<JobView, String> {
        let task = args.task.trim();
        if task.is_empty() {
            return Err("The task is empty. Describe the work the worker should do.".into());
        }
        // What the jobs list and the worker's title say of a job a chat
        // message started: the message, not the wrapper it travels in.
        let shown = chat_message.and_then(|id| self.state().orchestrators.get(session).and_then(|team| team.chat.summary(id)));
        let shown = shown.as_deref().unwrap_or(task);
        let now = now_unix_ms();
        let mode = self.quota_fallback_mode();
        let fallback_enabled = mode == QuotaFallbackMode::Auto;
        let mut queued: Option<(Wait, u64)>;
        let mut attempt = 0;
        let (view, slot, account, reuse, root, orchestrator_provider, resume, resume_revision) = loop {
            attempt += 1;
            queued = None;
            // Worked out before the lock: resolving a member's resources reads
            // the disk, and other delegation calls must not wait on that. A
            // team edited in between is read again.
            let revisions = self.candidate_revisions(session, &args);
            let quotas = self.quotas().routing_snapshot(mode == QuotaFallbackMode::Ask);
            let mut state = self.state();
            let Some(orchestrator) = state.orchestrators.get(session) else {
                return Err("This session is not an orchestrator in ThingMaker.".into());
            };
            let root = orchestrator.root.clone();
            let orchestrator_provider = orchestrator.provider;
            let combo = team_for(&orchestrator.combo, &args, orchestrator.provider);
            if revisions.root != root || revisions.team != combo {
                if attempt < 3 { continue }
                return Err(TEAM_CHANGED.into());
            }
            let account_for = |slot: &WorkerSlot| revisions.account(slot);
            let blocked = revisions.blocked();
            // The orchestrator's slots are for the work it gave out. A job a
            // chat message started has a smaller allowance of its own.
            let running = state
                .order
                .get(session)
                .into_iter()
                .flatten()
                .filter(|id| state.jobs.get(*id).is_some_and(|record| record.view.status.is_active() && record.view.chat == chat_message.is_some()))
                .count();
            if chat_message.is_some() {
                if running >= chat::MAX_CHAT_JOBS {
                    return Err(format!("{running} workers are already answering chat messages."));
                }
            } else if running >= MAX_RUNNING_JOBS {
                return Err(format!("{running} jobs are already running; await some before delegating more."));
            }
            let mut resume = None;
            let mut resume_revision = None;
            let mut substitute = false;
            let mut quota_switch_from = None;
            let mut follow_up_member = None;
            let (route, reuse) = match args.continue_job.as_deref().filter(|id| !id.trim().is_empty()) {
                Some(previous) => {
                    let Some(record) = state.jobs.get(previous).filter(|record| record.view.orchestrator == session) else {
                        return Err(format!("No job {previous:?} to continue in this session."));
                    };
                    if !record.view.status.is_finished() {
                        return Err(format!("Job {previous} is still running; await it first."));
                    }
                    let current = combo.worker(&record.slot.name).ok_or_else(|| "The previous worker is no longer on this team. Delegate a new job.".to_string())?;
                    if let Some((_, reason)) = blocked.iter().find(|(name, _)| *name == current.name) {
                        return Err(format!("{} cannot take a follow-up: it cannot start. {reason}", current.name));
                    }
                    let Some(revision) = revisions.of(&root, current) else {
                        if attempt < 3 { continue }
                        return Err(TEAM_CHANGED.into());
                    };
                    if !same_abilities(current, record.quota_switch_from.as_ref().unwrap_or(&record.slot))
                        || record.account != account_for(current) || revision? != record.revision
                    {
                        return Err("This worker's configuration changed. Delegate a new job to start a fresh session with its current resources.".into());
                    }
                    follow_up_member = Some(current);
                    quota_switch_from = record.quota_switch_from.clone();
                    let mut slot = current.clone();
                    if quota_switch_from.is_some() {
                        slot.provider = record.slot.provider;
                        slot.account_id = record.slot.account_id.clone();
                        slot.model = record.slot.model.clone();
                        slot.effort = record.slot.effort.clone();
                    }
                    let route = Route { account: account_for(current), slot, rerouted_from: None };
                    substitute = record.substitute;
                    if state.jobs.values().any(|other| other.view.orchestrator == session && other.address == record.address && !other.view.status.is_finished()) {
                        return Err(format!("Job {previous}'s worker is busy with another follow-up."));
                    }
                    if let Some(actor) = record.actor.clone() {
                        (route, Some((previous.to_string(), actor)))
                    } else if chat_message.is_some() && record.view.worker_closed {
                        if orchestrator.chat.closing.contains(&record.address) {
                            return Err("The worker is finishing its idle shutdown.".into());
                        }
                        if route.slot.provider == Provider::Gemini && route.slot.resources.is_some() {
                            return Err(StartBlock::ReopenUnsupported.reason());
                        }
                        resume = Some(record.view.agent_session_id.clone().ok_or("The worker has no saved conversation.")?);
                        resume_revision = record.revision.clone();
                        (route, None)
                    } else {
                        return Err(format!("Job {previous}'s worker is no longer open; delegate a new job instead."));
                    }
                }
                None => match initial_route(&combo, &args, &quotas, &blocked, now, fallback_enabled || mode == QuotaFallbackMode::Ask, account_for) {
                    Ok(route) => (route, None),
                    Err(error) => {
                        // Only limits in the way: the job is queued to wait
                        // them out rather than refused. A member that cannot
                        // start is never waited for.
                        let patient = state.patient.contains(session);
                        let open = route_with(&combo, args.worker.as_deref(), args.capability.as_deref(), &QuotaBook::default(), &[], &blocked, now, account_for).ok();
                        let Some(open) = open else { return Err(error) };
                        let account_reset = quotas.spent_for(&open.account, open.slot.model.as_deref(), now).flatten();
                        let capability_reset = args.capability.as_deref().and_then(|capability| quotas.capability_blocked(&open.account, capability, now));
                        let resets = account_reset.or(capability_reset);
                        let asks = mode == QuotaFallbackMode::Ask
                            && (quotas.spent_for(&open.account, open.slot.model.as_deref(), now).is_some()
                                || quotas.cooldown_for(&open.account, open.slot.model.as_deref(), now).is_some());
                        if !asks && !state.retry.enabled && !patient { return Err(error) }
                        let capability = (account_reset.is_none() && capability_reset.is_some()).then_some("image");
                        let limit = Limit { reason: error, resets_at_unix_ms: resets, capability, quota: true };
                        // Planned now, so the caller hears of a wait that is
                        // longer than the policy allows before a job exists.
                        let retry_at = if asks { 0 } else { plan_wait(&state.retry, 1, &limit, now, now, patient)? };
                        queued = Some((Wait { limit, partial: None }, retry_at));
                        (open, None)
                    }
                },
            };
            // A worker that finished an earlier job on the same slot and has
            // nothing to do takes this one: no start, and a warm cache.
            // The snapshot is keyed by the team member even when its follow-up
            // runs on a different provider, account or model.
            let Some(revision) = revisions.of(&root, follow_up_member.unwrap_or(&route.slot)) else {
                if attempt < 3 { continue }
                return Err(TEAM_CHANGED.into());
            };
            let revision = revision?;
            let pending_quota_choice = (mode == QuotaFallbackMode::Ask).then(|| {
                let model = route.slot.model.as_deref();
                let reset = quotas.cooldown_for(&route.account, model, now).map(|cooldown| Some(cooldown.until_unix_ms))
                    .or_else(|| quotas.spent_for(&route.account, model, now))?;
                Some(PendingQuotaChoice::new(&route.account, model, reset, format!("{} is out of quota", route.account.provider.label())))
            }).flatten();
            let warm = if pending_quota_choice.is_none() && reuse.is_none() && resume.is_none() && queued.is_none() { warm_worker(&state, session, &route.slot, &route.account, &revision) } else { None };
            let reuse = reuse.or_else(|| warm.clone().map(|actor| (String::new(), actor)));
            state.serial += 1;
            let id = format!("job-{}", state.serial);
            let view = JobView {
                id: id.clone(),
                orchestrator: session.to_string(),
                worker: route.slot.name.clone(),
                provider: route.slot.provider,
                model: route.slot.model.clone(),
                effort: route.slot.effort.clone(),
                task: cap(shown, 2_000),
                status: if queued.is_some() || pending_quota_choice.is_some() { JobStatus::Waiting } else { JobStatus::Starting },
                result: None,
                error: None,
                rerouted_from: route.rerouted_from.clone(),
                fallback: None,
                // Only a job that really follows another: an agent that fills
                // in `continue_job: ""` is starting a fresh worker, which
                // needs the brief and its standing instructions.
                continues: args.continue_job.as_deref().map(str::trim).filter(|previous| !previous.is_empty()).map(str::to_string),
                worker_session: reuse.as_ref().map(|(_, actor)| actor.handle().id.clone()),
                agent_session_id: resume.clone(),
                tool_calls: 0,
                attempts: 0,
                waiting_reason: pending_quota_choice.as_ref().map(|choice| choice.reason.clone())
                    .or_else(|| queued.as_ref().map(|(wait, _)| wait.limit.reason.clone())),
                retry_at_unix_ms: queued.as_ref().map(|(_, at)| *at).filter(|at| *at != 0 && pending_quota_choice.is_none()),
                pending_quota_choice,
                started_at_unix_ms: now,
                finished_at_unix_ms: None,
                worker_closed: resume.is_some(),
                warm: warm.is_some(),
                chat: chat_message.is_some(),
            };
            let token = reuse.is_none().then(|| uuid::Uuid::new_v4().simple().to_string());
            if let Some(token) = &token {
                state.worker_tokens.insert(
                    token.clone(),
                    WorkerIdentity { orchestrator: session.to_string(), provider: route.slot.provider, root: root.clone(), name: route.slot.name.clone(), job_id: id.clone() },
                );
            }
            let address = args.continue_job.as_ref().and_then(|id| state.jobs.get(id)).or_else(|| {
                let handle = view.worker_session.as_ref()?;
                state.jobs.values().find(|r| r.view.orchestrator == session && r.view.worker_session.as_ref() == Some(handle))
            }).map(|record| record.address.clone()).unwrap_or_else(|| id.clone());
            state.jobs.insert(id.clone(), JobRecord { request: args.clone(), account: route.account.clone(), address, chat_message, view: view.clone(), slot: route.slot.clone(), revision, substitute, quota_answer: None, quota_switch_from, actor: reuse.as_ref().map(|(_, actor)| actor.clone()), token });
            state.order.entry(session.to_string()).or_default().push(id);
            break (view, route.slot, route.account, reuse.map(|(_, actor)| actor), root, orchestrator_provider, resume, resume_revision);
        };
        (self.inner.on_change)(&view);
        self.bump();
        // A worker that already did a task here has read the brief.
        let brief = if view.continues.is_some() || view.warm { None } else { read_brief(&root) };
        let mut prompt = worker_prompt(task, &args.files, orchestrator_provider, view.continues.is_some(), brief.as_deref(), slot.prompt.as_deref());
        if view.warm {
            prompt = format!("Your previous task is finished. This is a new one: treat it on its own, using what you learned only where it applies.\n\n{prompt}");
        }
        if chat_message.is_some() {
            prompt = task.to_string();
        }
        let caller = Caller::Worker { orchestrator: session.into(), root: root.clone(), name: slot.name.clone(), provider: slot.provider, job_id: view.id.clone() };
        // A worker without the team server has no chat tools: it is told
        // how to write a message in its reply instead.
        if !slot.provider.worker_team_server() && !slot.is_local_image() && self.chat_open_to(&caller) {
            let members = serde_json::Value::Array(self.chat_members(&caller));
            prompt.push_str(&format!("\nTeam chat addresses: {members}. To send or reply, finish with a line TEAM_CHAT followed by a JSON object with string fields to and text, and optional numeric reply_to."));
            // It has no tool call to hear this through.
            let undelivered = self.chat_undelivered(&caller);
            if !undelivered.is_empty() {
                prompt.push_str(&format!("\nTeam chat messages of yours that were not delivered: {}.", serde_json::Value::Array(undelivered)));
            }
        }
        self.ensure_reaper();
        let service = self.clone();
        let job_id = view.id.clone();
        let summary: String = shown.lines().next().unwrap_or(shown).chars().take(60).collect();
        let title = format!("{} · {summary}", slot.name);
        let mcp_token = self.state().jobs.get(&job_id).and_then(|record| record.token.clone());
        let spec = WorkerSpec { orchestrator: session.to_string(), root, slot, account, job_id: job_id.clone(), title, mcp_token, resume, resume_revision };
        let queued = queued.map(|(wait, _)| wait);
        tokio::spawn(async move { service.run(spec, prompt, reuse, args, queued).await });
        Ok(view)
    }

    /// The team a job for `args` may go to now, with its members that cannot start.
    fn team_now(&self, session: &str, args: &DelegateArgs) -> Option<(Combo, Vec<(String, StartBlock)>)> {
        let (root, team) = {
            let state = self.state();
            let orchestrator = state.orchestrators.get(session)?;
            (orchestrator.root.clone(), team_for(&orchestrator.combo, args, orchestrator.provider))
        };
        let blocked = self.blocked_members(session, &root, &team);
        Some((team, blocked))
    }

    /// `refused` is the worker the job is leaving. When the router is given its
    /// name it is only the reference capabilities are matched against, not a
    /// request for it: were it unable to start by now, that must not stop the
    /// job from moving to one that can.
    fn route_current(&self, session: &str, args: &DelegateArgs, named: Option<&str>, refused: Option<&str>, excluded: &[AccountKey]) -> Option<Result<Route, String>> {
        let (team, mut blocked) = self.team_now(session, args)?;
        blocked.retain(|(name, _)| Some(name.as_str()) != refused);
        let blocked = reasons(blocked);
        let accounts: Vec<_> = team.workers.iter().map(|slot| (slot, self.inner.launcher.account(session, slot))).collect();
        let quotas = self.quotas();
        Some(route_with(&team, named, args.capability.as_deref(), &quotas, excluded, &blocked, now_unix_ms(), |slot| {
            accounts.iter().find(|(member, _)| *member == slot).map(|(_, account)| account.clone()).unwrap_or_else(|| AccountKey::for_slot(slot))
        }))
    }

    /// Why no wait can help a job for `args`: it could be met but for members
    /// that cannot start. A team that changed in some other way says nothing here.
    /// The second value says whether one of them may be able to in a moment.
    fn only_blocked(&self, session: &str, args: &DelegateArgs) -> Option<(String, bool)> {
        let (team, blocked) = self.team_now(session, args)?;
        let fits = |blocked: &[(String, String)]| route_with(&team, args.worker.as_deref(), args.capability.as_deref(), &QuotaBook::default(), &[], blocked, now_unix_ms(), AccountKey::for_slot);
        fits(&[]).ok()?;
        let lasting = reasons(blocked.iter().filter(|(_, block)| !block.is_temporary()).cloned().collect());
        Some((fits(&reasons(blocked)).err()?, fits(&lasting).is_ok()))
    }

    /// Whether `spec`'s worker cannot start only for now.
    fn blocked_for_now(&self, spec: &WorkerSpec) -> bool {
        let slot = WorkerSlot { account_id: Some(spec.account.id.clone()), ..spec.slot.clone() };
        self.inner.launcher.can_start(&spec.orchestrator, &spec.root, &slot).is_err_and(|block| block.is_temporary())
    }

    /// Parks a job whose worker could not be checked, until it is worth asking
    /// again. Not a limit: the retry policy and autopilot have no say, and
    /// after [`START_CHECK_RETRIES`] the job ends with `why`.
    async fn wait_for_start_check(&self, job_id: &str, checks: &mut u32, why: &str) -> Result<(), Stop> {
        *checks += 1;
        if *checks > START_CHECK_RETRIES { return Err(Stop::GiveUp(why.to_string())) }
        let mut changed = self.inner.changed.subscribe();
        let due = now_unix_ms() + self.retry_policy().delay(1).min(START_CHECK_DELAY).as_millis() as u64;
        self.update(job_id, |record| {
            if record.view.status == JobStatus::Cancelled { return }
            record.view.status = JobStatus::Waiting;
            record.view.waiting_reason = Some(why.to_string());
            record.view.retry_at_unix_ms = Some(due);
        });
        loop {
            // Read again each time: `retry_now` moves it.
            let due = match self.state().jobs.get(job_id) {
                Some(record) if record.view.status != JobStatus::Cancelled => record.view.retry_at_unix_ms.unwrap_or(0),
                _ => return Err(Stop::Cancelled),
            };
            let now = now_unix_ms();
            if now >= due { break }
            let _ = tokio::time::timeout(Duration::from_millis((due - now).min(1000)), changed.changed()).await;
        }
        self.update(job_id, |record| {
            if record.view.status == JobStatus::Waiting { record.view.status = JobStatus::Starting; }
            record.view.waiting_reason = None;
            record.view.retry_at_unix_ms = None;
        });
        Ok(())
    }

    async fn quota_recovery(&self, spec: &WorkerSpec, args: &DelegateArgs, visited: &[AccountKey], refused: bool) -> Result<(Route, Option<JobFallback>), Limit> {
        let wanted = Wanted {
            provider: spec.account.provider, preferred_account: spec.account.id.clone(),
            model: spec.slot.model.clone(), effort: spec.slot.effort.clone(),
        };
        let mut candidates = self.quota_candidates(&wanted).await;
        self.refresh_start_checks(&spec.orchestrator).await;
        // An account the same member could not start on is no substitute.
        candidates.retain(|candidate| {
            let slot = WorkerSlot { account_id: Some(candidate.account.id.clone()), ..spec.slot.clone() };
            candidate.account == spec.account || self.inner.launcher.can_start(&spec.orchestrator, &spec.root, &slot).is_ok()
        });
        let (resolution, reset) = self.with_quotas(|book| {
            let now = now_unix_ms();
            if let Some(capability) = args.capability.as_deref() {
                candidates.retain(|candidate| book.capability_blocked(&candidate.account, capability.trim(), now).is_none());
            }
            let reset = book.cooldown_for(&spec.account, wanted.model.as_deref(), now).map(|cooldown| cooldown.until_unix_ms);
            (resolve(&wanted, &candidates, book, now, visited), reset)
        });
        if !refused && reset.is_none() {
            return Ok((Route { slot: spec.slot.clone(), account: spec.account.clone(), rerouted_from: None }, None));
        }
        let earliest = match resolution {
            Resolution::Resolved { target, hop: Some(hop) } => {
                let fallback = JobFallback { from_account: hop.from, to_account: hop.to, reason: hop.reason };
                let route = Route {
                    slot: spec.slot.clone(), account: AccountKey::new(target.provider, target.account_id),
                    rerouted_from: Some(format!("{} ({}: {})", spec.slot.name, fallback.from_account, fallback.reason)),
                };
                return Ok((route, Some(fallback)));
            }
            Resolution::Exhausted { earliest_reset_unix_ms } => earliest_reset_unix_ms,
            Resolution::Resolved { .. } => None,
        };
        let named = args.capability.is_none().then_some(spec.slot.name.as_str());
        if let Some(Ok(route)) = self.route_current(&spec.orchestrator, args, named, Some(&spec.slot.name), visited) {
            return Ok((route, None));
        }
        let resets_at_unix_ms = earliest.into_iter().chain(reset).min();
        let mut reason = format!("{}'s eligible accounts are exhausted", spec.slot.provider.label());
        if let Some(reset) = resets_at_unix_ms {
            reason.push_str(&format!("; earliest quota reset is {}", super::combo::format_reset(reset / 1000)));
        }
        Err(Limit { reason, resets_at_unix_ms, capability: None, quota: true })
    }

    fn replace_worker(&self, spec: &mut WorkerSpec, route: Route, fallback: Option<JobFallback>) -> bool {
        let view = {
            let mut state = self.state();
            let Some(record) = state.jobs.get_mut(&spec.job_id) else { return false };
            if record.view.status.is_finished() { return false }
            let token = uuid::Uuid::new_v4().simple().to_string();
            let old_token = record.token.replace(token.clone());
            record.slot = route.slot.clone();
            record.account = route.account.clone();
            record.revision = None;
            record.substitute = fallback.is_some();
            record.quota_answer = None;
            record.actor = None;
            record.view.worker = route.slot.name.clone();
            record.view.provider = route.slot.provider;
            record.view.model = route.slot.model.clone();
            record.view.effort = route.slot.effort.clone();
            record.view.rerouted_from = route.rerouted_from;
            if fallback.is_some() { record.view.fallback = fallback; }
            record.view.status = JobStatus::Starting;
            record.view.worker_session = None;
            record.view.agent_session_id = None;
            record.view.worker_closed = false;
            record.view.warm = false;
            let view = record.view.clone();
            if let Some(old) = old_token { state.worker_tokens.remove(&old); }
            state.worker_tokens.insert(token.clone(), WorkerIdentity {
                orchestrator: spec.orchestrator.clone(), provider: route.slot.provider,
                root: spec.root.clone(), name: route.slot.name.clone(), job_id: spec.job_id.clone(),
            });
            spec.mcp_token = Some(token);
            view
        };
        spec.account = route.account;
        spec.slot = route.slot;
        spec.resume = None;
        spec.resume_revision = None;
        (self.inner.on_change)(&view);
        self.bump();
        true
    }

    async fn run(&self, spec: WorkerSpec, prompt: String, reuse: Option<SessionActor>, args: DelegateArgs, queued: Option<Wait>) {
        let mut spec = spec;
        let job_id = spec.job_id.clone();
        let can_rotate = args.continue_job.as_deref().is_none_or(|id| id.trim().is_empty());
        let mut excluded: Vec<AccountKey> = Vec::new();
        let mut actor = reuse;
        let mut wait = queued;
        let mut attempt = 0u32;
        let mut next_prompt = prompt.clone();
        let mut refused = false;
        let mut work_possible = false;
        let mut chosen = None;
        let mut explicit_retry = false;
        let mut checks = 0u32;
        // Held until the job ends, for a job on a local model.
        let mut local_turn: Option<tokio::sync::OwnedSemaphorePermit> = None;
        loop {
            if self.cancelled(&job_id) { return }
            if let Some((next, fallback)) = chosen.take() {
                if let Some(worker) = actor.take() {
                    self.release_worker(&job_id, &worker).await;
                }
                self.update(&job_id, |record| {
                    record.quota_switch_from.get_or_insert_with(|| spec.slot.clone());
                });
                if !self.replace_worker(&mut spec, next, Some(fallback)) { return }
                let provider = self.orchestrator_of(&spec.orchestrator).map_or(spec.slot.provider, |(provider, _)| provider);
                let brief = read_brief(&spec.root);
                next_prompt = worker_prompt(args.task.trim(), &args.files, provider, false, brief.as_deref(), spec.slot.prompt.as_deref());
                if work_possible || args.continue_job.as_deref().is_some_and(|id| !id.trim().is_empty()) {
                    next_prompt = format!("Inspect the existing workspace state and any previous changes first. Work may already have been done. Continue from what you find, and never blindly repeat earlier actions.\n\n{next_prompt}");
                }
                excluded.clear();
                wait = None;
                refused = false;
            }
            let mode = self.quota_fallback_mode();
            let fallback_enabled = mode == QuotaFallbackMode::Auto;
            let rotates = fallback_enabled && can_rotate && !work_possible;
            let initial_choice = self.state().jobs.get(&job_id).and_then(|record| record.view.pending_quota_choice.clone());
            if (mode == QuotaFallbackMode::Ask || initial_choice.is_some()) && !std::mem::take(&mut explicit_retry)
                && (!work_possible || wait.as_ref().is_some_and(|wait| wait.limit.quota && wait.limit.capability.is_none()))
            {
                let spent = initial_choice.map(|choice| choice.resets_at_unix_ms)
                    .or_else(|| self.quota_spent(&spec.account, spec.slot.model.as_deref()));
                if let Some(reset) = spent {
                    let reason = format!("{} is out of quota", spec.slot.provider.label());
                    match self.pause_for_quota(&spec, reset, &reason).await {
                        ChoiceOutcome::Mode(QuotaFallbackMode::Auto) if can_rotate && !work_possible => {
                            wait = None;
                            refused = true;
                        }
                        ChoiceOutcome::Mode(QuotaFallbackMode::Off) if !work_possible => {
                            if !can_rotate {
                                wait = None;
                            } else if let Some(Ok(next)) = self.route_current(&spec.orchestrator, &args, args.worker.as_deref(), None, &excluded) {
                                if next.account != spec.account || next.slot != spec.slot {
                                    if let Some(worker) = actor.take() { self.release_worker(&job_id, &worker).await; }
                                    if !next.slot.is_local_image() {
                                        let provider = self.orchestrator_of(&spec.orchestrator).map_or(spec.slot.provider, |(provider, _)| provider);
                                        let brief = read_brief(&spec.root);
                                        next_prompt = worker_prompt(args.task.trim(), &args.files, provider, false, brief.as_deref(), next.slot.prompt.as_deref());
                                    }
                                    if !self.replace_worker(&mut spec, next, None) { return }
                                }
                                wait = None;
                            } else {
                                wait = Some(Wait { limit: Limit { reason, resets_at_unix_ms: reset, capability: None, quota: true }, partial: None });
                            }
                        }
                        ChoiceOutcome::Mode(_) => {
                            if work_possible { next_prompt = resume_prompt(&reason); }
                            wait = Some(Wait { limit: Limit { reason, resets_at_unix_ms: reset, capability: None, quota: true }, partial: None });
                        }
                        ChoiceOutcome::Switch(route, fallback) => chosen = Some((route, fallback)),
                        ChoiceOutcome::Retry => {
                            wait = None;
                            explicit_retry = true;
                            if work_possible { next_prompt = resume_prompt(&reason); }
                        }
                        ChoiceOutcome::Stop => return,
                    }
                    continue;
                }
            }
            if let Some(pending) = wait.take() {
                attempt += 1;
                match self.wait_for_retry(&spec, attempt, &pending.limit).await {
                    Ok(()) => {}
                    Err(Stop::Ask) => {
                        attempt -= 1;
                        wait = Some(pending);
                        continue;
                    }
                    Err(Stop::Cancelled) => return,
                    Err(Stop::GiveUp(why)) => {
                        self.finish(&job_id, JobStatus::Failed, pending.partial, Some(why));
                        return;
                    }
                }
                // After a usage limit's wait any account may be back, so the
                // ones already tried count again.
                if rotates && pending.limit.quota {
                    excluded.clear();
                }
                // Nothing open yet (the job was queued): the team and the
                // limits may have changed while it waited, so route again.
                if actor.is_none() && !rotates {
                    let routed = loop {
                        self.refresh_start_checks(&spec.orchestrator).await;
                        let routed = self.route_current(&spec.orchestrator, &args, args.worker.as_deref(), None, &excluded);
                        // A member that became unable to start while the job
                        // waited is a reason to stop, not another limit to wait
                        // out, unless it only could not be checked.
                        if !matches!(routed, Some(Err(_))) { break routed }
                        let Some((why, for_now)) = self.only_blocked(&spec.orchestrator, &args) else { break routed };
                        let stop = if for_now { self.wait_for_start_check(&job_id, &mut checks, &why).await } else { Err(Stop::GiveUp(why)) };
                        match stop {
                            Ok(()) => {}
                            Err(Stop::GiveUp(why)) => {
                                self.finish(&job_id, JobStatus::Failed, pending.partial, Some(why));
                                return;
                            }
                            Err(_) => return,
                        }
                    };
                    match routed {
                        Some(Ok(next)) => {
                            spec.slot = next.slot.clone();
                            spec.account = next.account.clone();
                            self.update(&job_id, |record| {
                                record.slot = next.slot.clone();
                                record.account = next.account.clone();
                                record.view.worker = next.slot.name.clone();
                                record.view.provider = next.slot.provider;
                                record.view.model = next.slot.model.clone();
                                record.view.effort = next.slot.effort.clone();
                            });
                        }
                        Some(Err(reason)) => {
                            let resets = {
                                let quotas = self.quotas();
                                let now = now_unix_ms();
                                quotas.spent_for(&spec.account, spec.slot.model.as_deref(), now).flatten().or_else(|| {
                                    args.capability.as_deref().and_then(|capability| quotas.capability_blocked(&spec.account, capability, now))
                                })
                            };
                            wait = Some(Wait { limit: Limit { reason, resets_at_unix_ms: resets, capability: None, quota: true }, partial: None });
                            continue;
                        }
                        None => {
                            self.finish(&job_id, JobStatus::Cancelled, None, Some(SESSION_ENDED.into()));
                            return;
                        }
                    }
                }
            }
            if rotates && (refused || self.quotas().cooldown_for(&spec.account, spec.slot.model.as_deref(), now_unix_ms()).is_some()) {
                let mut visited = excluded.clone();
                if !visited.contains(&spec.account) { visited.push(spec.account.clone()); }
                let recovery = self.quota_recovery(&spec, &args, &visited, refused).await;
                refused = false;
                match recovery {
                    Ok((next, _)) if next.account == spec.account => {}
                    Ok((next, fallback)) => {
                        excluded = visited;
                        if let Ok(view) = self.job(&spec.orchestrator, &job_id)
                            && !view.chat && (view.warm || next.slot != spec.slot)
                        {
                            let provider = self.orchestrator_of(&spec.orchestrator).map_or(spec.slot.provider, |(provider, _)| provider);
                            let brief = read_brief(&spec.root);
                            next_prompt = worker_prompt(args.task.trim(), &args.files, provider, false, brief.as_deref(), next.slot.prompt.as_deref());
                        }
                        if let Some(worker) = actor.take() {
                            self.release_worker(&job_id, &worker).await;
                        }
                        if !self.replace_worker(&mut spec, next, fallback) { return }
                        // Revalidate after releasing the old session and publishing the hop.
                        continue;
                    }
                    Err(limit) if self.state().retry.enabled || self.waits_out_limits(&job_id) => {
                        wait = Some(Wait { limit, partial: None });
                        continue;
                    }
                    Err(limit) => {
                        self.finish(&job_id, JobStatus::Failed, None, Some(limit.reason));
                        return;
                    }
                }
            }
            if fallback_enabled && self.cancelled(&job_id) { return }
            if spec.slot.provider == Provider::Local && local_turn.is_none() {
                match self.wait_for_local_model(&job_id).await {
                    Some(permit) => local_turn = Some(permit),
                    None => return,
                }
            }
            let worker = match actor.take() {
                Some(worker) => worker,
                None => {
                    if spec.resume.as_deref().is_some_and(|conversation| self.inner.launcher.attached(conversation)) {
                        self.finish(&job_id, JobStatus::Failed, None, Some(WORKER_OPEN_ELSEWHERE.into()));
                        return;
                    }
                    // A queued/rerouted job may now use a different account or
                    // config than when it was accepted. Record the launch's
                    // revision, not the stale scheduling-time revision.
                    let launched = loop {
                        let launched = self.inner.launcher.launch_with_revision(spec.clone()).await;
                        let Err(error) = &launched else { break launched };
                        if !self.blocked_for_now(&spec) { break launched }
                        match self.wait_for_start_check(&job_id, &mut checks, &error.message).await {
                            Ok(()) => {}
                            Err(Stop::GiveUp(_)) => break launched,
                            Err(_) => return,
                        }
                    };
                    match launched {
                        Ok((worker, revision)) => {
                            self.update(&job_id, |record| record.revision = revision);
                            worker
                        }
                        Err(error) => {
                            let mode = self.quota_fallback_mode();
                            let can_recover = (mode == QuotaFallbackMode::Auto && can_rotate && !work_possible)
                                || mode == QuotaFallbackMode::Ask;
                            if can_recover && error.code != crate::ErrorCode::OutcomeUnknown
                                && (error.code == crate::ErrorCode::RateLimit || looks_rate_limited(&error.message))
                            {
                                let reset = error.rate_limit.and_then(|limit| limit.reset_at_unix_ms);
                                if mode == QuotaFallbackMode::Ask {
                                    self.note_ask_refusal(&spec, reset);
                                    match self.pause_for_quota(&spec, reset, &error.message).await {
                                        ChoiceOutcome::Mode(QuotaFallbackMode::Auto) if can_rotate && !work_possible => {}
                                        ChoiceOutcome::Mode(_) => {
                                            self.finish(&job_id, JobStatus::Failed, None, Some(format!("{} could not start: {}", spec.slot.describe(), error.message)));
                                            return;
                                        }
                                        ChoiceOutcome::Switch(route, fallback) => {
                                            chosen = Some((route, fallback));
                                            continue;
                                        }
                                        ChoiceOutcome::Retry => {
                                            explicit_retry = true;
                                            continue;
                                        }
                                        ChoiceOutcome::Stop => return,
                                    }
                                } else {
                                    self.note_account_refusal_with_reset(&spec.account, spec.slot.model.as_deref(), reset);
                                }
                                refused = true;
                                continue;
                            }
                            self.finish(&job_id, JobStatus::Failed, None, Some(format!("{} could not start: {}", spec.slot.describe(), error.message)));
                            return;
                        }
                    }
                }
            };
            let handle = worker.handle().id.clone();
            let agent_session_id = worker.snapshot().await.ok().and_then(|snapshot| snapshot.agent_session_id);
            if spec.resume.is_some() && agent_session_id != spec.resume {
                let _ = worker.stop().await;
                self.inner.launcher.released(&handle);
                self.finish(&job_id, JobStatus::Failed, None, Some("The provider did not restore the original conversation.".into()));
                return;
            }
            if !self.update(&job_id, |record| {
                record.view.worker_closed = false;
                record.actor = Some(worker.clone());
                record.view.worker_session = Some(handle.clone());
                record.view.agent_session_id = agent_session_id.clone();
                if record.view.status != JobStatus::Cancelled {
                    record.view.status = JobStatus::Running;
                }
            }) {
                let _ = worker.stop().await;
                self.inner.launcher.released(&handle);
                return;
            }
            if self.cancelled(&job_id) {
                let _ = worker.cancel().await;
                return;
            }
            // An image model reads its whole prompt as the picture to make,
            // so it gets the task alone, whichever worker the job began on.
            let sent = if spec.slot.is_local_image() { image_prompt(&args.task, &args.files, spec.slot.prompt.as_deref()) } else { next_prompt.clone() };
            let outcome = self.turn(&job_id, &worker, &spec.account, &sent, mode != QuotaFallbackMode::Off).await;
            match outcome {
                TurnOutcome::Done { text, limited: None } => {
                    if !spec.slot.provider.worker_team_server() {
                        self.gemini_messages(&spec, &text);
                    }
                    self.finish(&job_id, JobStatus::Succeeded, Some(text), None);
                    return;
                }
                TurnOutcome::Done { text, limited: Some(limit) } => {
                    work_possible = true;
                    // The turn ended, but what it was for did not happen: the
                    // image tool's own limit. New jobs that need it wait too.
                    let policy = self.state().retry;
                    if let Some(capability) = limit.capability {
                        let until = limit.resets_at_unix_ms.unwrap_or_else(|| now_unix_ms() + policy.delay(attempt + 1).as_millis() as u64);
                        self.quotas().block_capability(&spec.account, capability, until);
                    }
                    if !policy.enabled && !self.waits_out_limits(&job_id) {
                        self.finish(&job_id, JobStatus::Failed, Some(text), Some(limit.reason));
                        return;
                    }
                    actor = Some(worker);
                    next_prompt = resume_prompt(&limit.reason);
                    wait = Some(Wait { limit, partial: Some(text) });
                }
                TurnOutcome::Cancelled => {
                    self.finish(&job_id, JobStatus::Cancelled, None, Some(TURN_INTERRUPTED.into()));
                    return;
                }
                TurnOutcome::Failed { error, rate_limited, reset, produced, transient } => {
                    work_possible |= produced;
                    let mode = self.quota_fallback_mode();
                    let asked = rate_limited && mode == QuotaFallbackMode::Ask;
                    let mode = if asked {
                        self.note_ask_refusal(&spec, reset);
                        match self.pause_for_quota(&spec, reset, &error).await {
                            ChoiceOutcome::Mode(mode) => mode,
                            ChoiceOutcome::Switch(route, fallback) => {
                                actor = Some(worker);
                                chosen = Some((route, fallback));
                                continue;
                            }
                            ChoiceOutcome::Retry => {
                                actor = Some(worker);
                                explicit_retry = true;
                                if work_possible { next_prompt = resume_prompt(&error); }
                                continue;
                            }
                            ChoiceOutcome::Stop => return,
                        }
                    } else { mode };
                    let fallback_enabled = mode == QuotaFallbackMode::Auto;
                    let rotates = fallback_enabled && can_rotate && !work_possible;
                    let patient = rate_limited && self.waits_out_limits(&job_id);
                    if rate_limited {
                        self.note_account_refusal_with_reset(&spec.account, spec.slot.model.as_deref(), reset);
                        if rotates && !produced {
                            actor = Some(worker);
                            refused = true;
                            continue;
                        }
                        // Work may have been done: never sent again elsewhere. On
                        // autopilot this same worker waits and carries on.
                        if fallback_enabled && work_possible && !patient {
                            self.finish(&job_id, JobStatus::Failed, None, Some(error));
                            return;
                        }
                    }
                    // A refusal before any work moves the job to another
                    // worker that fits, once per account. A follow-up stays:
                    // its context is in this worker.
                    if !fallback_enabled && rate_limited && !produced && (!asked || !work_possible) && args.continue_job.is_none() {
                        excluded.push(spec.account.clone());
                        let named = args.capability.is_none().then_some(spec.slot.name.as_str());
                        self.refresh_start_checks(&spec.orchestrator).await;
                        let next = self.route_current(&spec.orchestrator, &args, named, Some(&spec.slot.name), &excluded);
                        if let Some(Ok(next)) = next {
                            let from = format!("{} ({} refused: {})", spec.slot.name, spec.slot.provider.label(), cap(&error, 200));
                            self.release_worker(&job_id, &worker).await;
                            spec.slot = next.slot.clone();
                            spec.account = next.account.clone();
                            self.update(&job_id, |record| {
                                record.slot = next.slot.clone();
                                record.account = next.account.clone();
                                record.view.worker = next.slot.name.clone();
                                record.view.provider = next.slot.provider;
                                record.view.model = next.slot.model.clone();
                                record.view.effort = next.slot.effort.clone();
                                record.view.rerouted_from = Some(from);
                                record.view.status = JobStatus::Starting;
                                record.view.worker_session = None;
                                record.view.agent_session_id = None;
                            });
                            continue;
                        }
                        // Nobody else can take it: this worker waits the
                        // limit out instead.
                        excluded.retain(|account| *account != spec.account);
                    }
                    if (rate_limited || transient) && (self.state().retry.enabled || patient) {
                        let resets = if rate_limited {
                            let book = self.quotas();
                            let now = now_unix_ms();
                            let pooled = (fallback_enabled || asked).then(|| book.cooldown_for(&spec.account, spec.slot.model.as_deref(), now)).flatten();
                            pooled.map(|cooldown| cooldown.until_unix_ms).or_else(|| book.available_again_ms(&spec.account, now))
                        } else { None };
                        let reason = if rate_limited {
                            format!("{} is out of quota", spec.slot.provider.label())
                        } else {
                            format!("{} had a temporary error ({})", spec.slot.provider.label(), cap(&error, 160))
                        };
                        actor = Some(worker);
                        next_prompt = if produced || ((fallback_enabled || asked) && work_possible) { resume_prompt(&reason) } else { prompt.clone() };
                        wait = Some(Wait { limit: Limit { reason, resets_at_unix_ms: resets, capability: None, quota: rate_limited }, partial: None });
                        continue;
                    }
                    self.finish(&job_id, JobStatus::Failed, None, Some(error));
                    return;
                }
            }
        }
    }

    pub fn quota_mode_changed(&self) {
        if self.quota_fallback_mode() != QuotaFallbackMode::Ask { self.state().quota_redirects.clear(); }
        self.bump();
    }

    /// Parks a job until its retry time, or until it is cancelled or retried
    /// now. Fails it when the policy says waiting is over.
    async fn wait_for_retry(&self, spec: &WorkerSpec, attempt: u32, limit: &Limit) -> Result<(), Stop> {
        let job_id = &spec.job_id;
        let mut changed = self.inner.changed.subscribe();
        let asks = || limit.quota && limit.capability.is_none() && self.quota_fallback_mode() == QuotaFallbackMode::Ask
            && self.quota_spent(&spec.account, spec.slot.model.as_deref()).is_some();
        if asks() { return Err(Stop::Ask) }
        let (policy, started) = {
            let state = self.state();
            let started = state.jobs.get(job_id).map(|record| record.view.started_at_unix_ms).unwrap_or_else(now_unix_ms);
            (state.retry, started)
        };
        let patient = limit.quota && self.waits_out_limits(job_id);
        // Whether the policy alone would have stopped here: the wait then
        // lasts only while the orchestrator stays on autopilot.
        let beyond_policy = !policy.enabled || attempt > policy.max_attempts || plan_wait(&policy, attempt, limit, started, now_unix_ms(), false).is_err();
        if !policy.enabled && !patient {
            return Err(Stop::GiveUp(format!("{}; waiting and retrying is turned off", limit.reason)));
        }
        if attempt > policy.max_attempts && !patient {
            return Err(Stop::GiveUp(format!("{}; gave up after {} retries", limit.reason, policy.max_attempts)));
        }
        let retry_at = plan_wait(&policy, attempt, limit, started, now_unix_ms(), patient).map_err(Stop::GiveUp)?;
        self.update(job_id, |record| {
            if record.view.status == JobStatus::Cancelled {
                return;
            }
            record.view.status = JobStatus::Waiting;
            record.view.attempts = attempt;
            record.view.waiting_reason = Some(limit.reason.clone());
            // A queued job already planned this wait; keep the time it was told.
            record.view.retry_at_unix_ms = Some(record.view.retry_at_unix_ms.filter(|_| attempt == 1).unwrap_or(retry_at));
        });
        loop {
            let (status, due) = {
                let state = self.state();
                match state.jobs.get(job_id) {
                    Some(record) => (record.view.status, record.view.retry_at_unix_ms.unwrap_or(0)),
                    None => return Err(Stop::Cancelled),
                }
            };
            if status == JobStatus::Cancelled {
                return Err(Stop::Cancelled);
            }
            if asks() { return Err(Stop::Ask) }
            if beyond_policy && !self.waits_out_limits(job_id) {
                return Err(Stop::GiveUp(format!("{}; stopped waiting when autopilot was turned off", limit.reason)));
            }
            let now = now_unix_ms();
            if now >= due {
                break;
            }
            let _ = tokio::time::timeout(Duration::from_millis((due - now).min(1000)), changed.changed()).await;
        }
        self.update(job_id, |record| {
            if record.view.status == JobStatus::Waiting {
                record.view.status = JobStatus::Starting;
            }
            record.view.waiting_reason = None;
            record.view.retry_at_unix_ms = None;
        });
        Ok(())
    }

    /// Ends a job's wait now (the user knows the limit has lifted).
    pub fn retry_now(&self, session: &str, id: &str) -> Result<JobView, String> {
        let view = self.job(session, id)?;
        if view.status != JobStatus::Waiting || view.pending_quota_choice.is_some() {
            return Err(format!("Job {id} is not waiting."));
        }
        self.update(id, |record| {
            if record.view.status == JobStatus::Waiting && record.view.pending_quota_choice.is_none() {
                record.view.retry_at_unix_ms = Some(now_unix_ms());
            }
        });
        self.job(session, id)
    }

    pub fn retry_policy(&self) -> RetryPolicy {
        self.state().retry
    }

    pub fn set_retry_policy(&self, policy: RetryPolicy) {
        self.state().retry = policy;
    }

    /// Autopilot for one orchestrator's helpers: while on, a job stopped by a
    /// usage limit waits until that provider resets and carries on, however
    /// long that is. Turning it off ends the waits that only it allowed.
    pub fn set_wait_out_limits(&self, orchestrator: &str, on: bool) {
        // A waiting job reads this every second.
        let mut state = self.state();
        if on {
            state.patient.insert(orchestrator.to_string());
        } else {
            state.patient.remove(orchestrator);
        }
    }

    /// Whether this job's orchestrator is on autopilot.
    fn waits_out_limits(&self, job_id: &str) -> bool {
        let state = self.state();
        state.jobs.get(job_id).is_some_and(|record| state.patient.contains(&record.view.orchestrator))
    }

    /// How long an idle worker stays open (tests shorten it).
    pub fn set_worker_idle(&self, idle: Duration) {
        *self.inner.idle.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = idle;
    }

    /// Starts the loop that closes idle workers, once.
    fn ensure_reaper(&self) {
        use std::sync::atomic::Ordering;
        if self.inner.reaper.swap(true, Ordering::SeqCst) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        tokio::spawn(async move {
            loop {
                let pause = weak.upgrade().map(|inner| (*inner.idle.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) / 4).clamp(Duration::from_millis(200), Duration::from_secs(30)));
                let Some(pause) = pause else { break };
                tokio::time::sleep(pause).await;
                let Some(inner) = weak.upgrade() else { break };
                Delegation { inner }.reap_idle().await;
            }
        });
    }

    /// Closes the workers that have had nothing to do for longer than the
    /// idle time. A closed worker's jobs keep their reports; a follow-up to one
    /// of them starts a new worker.
    pub async fn reap_idle(&self) {
        let idle = *self.inner.idle.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = now_unix_ms();
        let (closing, views, closing_addresses) = {
            let mut state = self.state();
            let mut handles: HashMap<String, (SessionActor, u64, bool)> = HashMap::new();
            for record in state.jobs.values() {
                let (Some(handle), Some(actor)) = (record.view.worker_session.clone(), record.actor.clone()) else { continue };
                let entry = handles.entry(handle).or_insert((actor, 0, false));
                entry.1 = entry.1.max(record.view.finished_at_unix_ms.unwrap_or(now));
                entry.2 |= !record.view.status.is_finished();
            }
            // A worker another unfinished job points at is in use, whether
            // or not that record holds the actor.
            let busy: Vec<String> = state.jobs.values().filter(|record| !record.view.status.is_finished()).filter_map(|record| record.view.worker_session.clone()).collect();
            let closing: Vec<(String, SessionActor)> = handles
                .into_iter()
                .filter(|(handle, (_, finished, active))| !active && !busy.contains(handle) && now.saturating_sub(*finished) >= idle.as_millis() as u64)
                .map(|(handle, (actor, _, _))| (handle, actor))
                .collect();
            let mut views = Vec::new();
            let mut closing_addresses = Vec::new();
            for (handle, _) in &closing {
                let mut tokens = Vec::new();
                for record in state.jobs.values_mut() {
                    if record.view.worker_session.as_deref() == Some(handle.as_str()) {
                        record.actor = None;
                        record.view.worker_closed = true;
                        closing_addresses.push((record.view.orchestrator.clone(), record.address.clone()));
                        tokens.extend(record.token.take());
                        views.push(record.view.clone());
                    }
                }
                for token in tokens {
                    state.worker_tokens.remove(&token);
                }
            }
            for (session, address) in &closing_addresses {
                if let Some(team) = state.orchestrators.get_mut(session) {
                    team.chat.closing.insert(address.clone());
                }
            }
            (closing, views, closing_addresses)
        };
        for (handle, actor) in closing {
            let _ = actor.stop().await;
            self.inner.launcher.released(&handle);
        }
        {
            let mut state = self.state();
            for (session, address) in closing_addresses {
                if let Some(team) = state.orchestrators.get_mut(&session) {
                    team.chat.closing.remove(&address);
                }
            }
        }
        for view in views {
            (self.inner.on_change)(&view);
        }
        self.bump();
    }

    async fn release_worker(&self, job_id: &str, worker: &SessionActor) {
        let token = {
            let mut state = self.state();
            let token = state.jobs.values_mut().find(|record| record.actor.as_ref().is_some_and(|actor| actor.handle().id == worker.handle().id) && record.token.is_some()).and_then(|record| record.token.take());
            if let Some(token) = &token {
                state.worker_tokens.remove(token);
            }
            token
        };
        let _ = token;
        // Every job that held this worker lets go of it, so none hands a
        // stopped session to the next one.
        {
            let mut state = self.state();
            for record in state.jobs.values_mut() {
                if record.actor.as_ref().is_some_and(|actor| actor.handle().id == worker.handle().id) {
                    record.actor = None;
                }
            }
        }
        self.update(job_id, |record| record.actor = None);
        let _ = worker.stop().await;
        self.inner.launcher.released(&worker.handle().id);
    }

    /// Waits until no other local job is running, showing why. `None` when
    /// the job was cancelled while it waited.
    async fn wait_for_local_model(&self, job_id: &str) -> Option<tokio::sync::OwnedSemaphorePermit> {
        if let Ok(permit) = Arc::clone(&self.inner.local_gate).try_acquire_owned() {
            return Some(permit);
        }
        self.update(job_id, |record| {
            if record.view.status != JobStatus::Cancelled {
                record.view.status = JobStatus::Waiting;
                record.view.waiting_reason = Some(LOCAL_WAIT_REASON.into());
                record.view.retry_at_unix_ms = None;
            }
        });
        loop {
            if self.cancelled(job_id) {
                return None;
            }
            if let Ok(permit) = Arc::clone(&self.inner.local_gate).try_acquire_owned() {
                self.update(job_id, |record| {
                    if record.view.status == JobStatus::Waiting {
                        record.view.status = JobStatus::Starting;
                        record.view.waiting_reason = None;
                    }
                });
                return Some(permit);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    fn cancelled(&self, job_id: &str) -> bool {
        self.state().jobs.get(job_id).is_some_and(|record| record.view.status == JobStatus::Cancelled)
    }

    fn finish(&self, job_id: &str, status: JobStatus, result: Option<String>, error: Option<String>) {
        self.update(job_id, |record| {
            // A cancel that arrived first stands.
            if record.view.status == JobStatus::Cancelled {
                return;
            }
            record.view.status = status;
            record.view.result = result.map(|text| cap(&text, RESULT_CHARS));
            record.view.error = error;
            record.view.finished_at_unix_ms = Some(now_unix_ms());
        });
    }

    /// One worker turn: submit, then read the stream until it settles.
    async fn turn(&self, job_id: &str, worker: &SessionActor, account: &AccountKey, prompt: &str, fallback_enabled: bool) -> TurnOutcome {
        let mut subscription = worker.subscribe();
        // A job a chat message started: the transcript is told whose prompt
        // this is before it is written.
        if let Some(receipt) = self.chat_receipt(job_id) {
            self.chat_event(chat::ChatEvent::Receiving { recipient: worker.handle().id.clone(), receipt });
        }
        match worker.submit_text(format!("{job_id}-{}", now_unix_ms()), prompt).await {
            Ok(SubmissionOutcome::Accepted) => self.chat_accepted(job_id),
            Ok(SubmissionOutcome::Rejected { error, .. }) => {
                let fallback_enabled = fallback_enabled || self.quota_fallback_mode() != QuotaFallbackMode::Off;
                let rate_limited = (!fallback_enabled || error.code != crate::ErrorCode::OutcomeUnknown)
                    && ((fallback_enabled && error.code == crate::ErrorCode::RateLimit) || looks_rate_limited(&error.message));
                let reset = error.rate_limit.filter(|_| fallback_enabled).and_then(|limit| limit.reset_at_unix_ms);
                return TurnOutcome::Failed { rate_limited, reset, error: format!("the worker did not take the task: {}", error.message), produced: false, transient: false };
            }
            Ok(SubmissionOutcome::OutcomeUnknown { error }) | Err(error) => {
                return TurnOutcome::Failed { rate_limited: !fallback_enabled && looks_rate_limited(&error.message), reset: None, error: format!("the worker did not take the task: {}", error.message), produced: false, transient: false };
            }
        }
        let mut messages: Vec<(String, String)> = Vec::new();
        let mut tool_calls = std::collections::HashSet::new();
        let mut image_limit: Option<Limit> = None;
        let mut image_made = false;
        let mut execution_possible = false;
        while let Some(event) = subscription.recv().await {
            match &event.payload {
                SessionEvent::Update(SessionUpdate::AgentMessage(message)) => {
                    execution_possible |= !message.content.is_empty();
                    let text: String = message.content.iter().filter_map(|block| if let ContentBlock::Text { text } = block { Some(text.as_str()) } else { None }).collect();
                    match messages.iter_mut().find(|(id, _)| *id == message.message_id) {
                        Some((_, existing)) if message.replace => *existing = text,
                        Some((_, existing)) => existing.push_str(&text),
                        None => messages.push((message.message_id.clone(), text)),
                    }
                }
                SessionEvent::Update(SessionUpdate::ToolCall(patch)) | SessionEvent::Update(SessionUpdate::ToolCallUpdate(patch)) => {
                    execution_possible = true;
                    match image_outcome(patch.raw_output.as_ref()) {
                        Some(ImageOutcome::Made) => image_made = true,
                        Some(ImageOutcome::Limited(limit)) => image_limit = Some(limit),
                        None => {}
                    }
                    if let Some(id) = &patch.tool_call_id
                        && tool_calls.insert(id.clone())
                    {
                        let count = tool_calls.len() as u32;
                        self.update(job_id, |record| record.view.tool_calls = count);
                    }
                }
                SessionEvent::Quota(snapshot) => self.note_account_quota(account.clone(), snapshot.clone()),
                SessionEvent::Turn(TurnEffect::Settled { phase, error, stop_reason, rate_limit, .. }) => {
                    let text = messages.iter().rev().map(|(_, text)| text.trim()).find(|text| !text.is_empty()).unwrap_or("").to_string();
                    let fallback_enabled = fallback_enabled || self.quota_fallback_mode() != QuotaFallbackMode::Off;
                    let produced = !text.is_empty() || !tool_calls.is_empty() || (fallback_enabled && execution_possible);
                    // An image the tool refused for its limit, and none made
                    // since: what the task was for did not happen.
                    let limited = if image_made { None } else { image_limit.clone() };
                    return match phase {
                        TurnPhase::Succeeded => TurnOutcome::Done { text: if text.is_empty() { "(the worker finished without a report)".into() } else { text }, limited },
                        TurnPhase::Cancelled => TurnOutcome::Cancelled,
                        _ => {
                            let error = error.clone().or_else(|| stop_reason.clone()).unwrap_or_else(|| format!("the turn ended as {phase:?}"));
                            let rate_limited = (!fallback_enabled || *phase == TurnPhase::Failed)
                                && ((fallback_enabled && rate_limit.is_some()) || looks_rate_limited(&error));
                            let reset = rate_limit.filter(|_| fallback_enabled).and_then(|limit| limit.reset_at_unix_ms);
                            let transient = !rate_limited && looks_transient(&error);
                            TurnOutcome::Failed { error, rate_limited, reset, produced, transient }
                        }
                    };
                }
                SessionEvent::SnapshotNeeded { .. } => {
                    execution_possible = true;
                    // Lagged past the settle, perhaps: the actor knows.
                    if let Ok(snapshot) = worker.snapshot().await
                        && !snapshot.foreground.is_active()
                        && snapshot.foreground != TurnPhase::Idle
                    {
                        let text = messages.iter().rev().map(|(_, text)| text.trim()).find(|text| !text.is_empty()).unwrap_or("").to_string();
                        return match snapshot.foreground {
                            TurnPhase::Succeeded => TurnOutcome::Done { text, limited: if image_made { None } else { image_limit.clone() } },
                            TurnPhase::Cancelled => TurnOutcome::Cancelled,
                            phase => TurnOutcome::Failed { error: format!("the turn ended as {phase:?}"), rate_limited: false, reset: None, produced: !text.is_empty(), transient: false },
                        };
                    }
                }
                SessionEvent::Exited(_) => {
                    return TurnOutcome::Failed { error: "the worker's process exited".into(), rate_limited: false, reset: None, produced: !messages.is_empty(), transient: false };
                }
                _ => {}
            }
        }
        TurnOutcome::Failed { error: "the worker's event stream closed".into(), rate_limited: false, reset: None, produced: !messages.is_empty(), transient: false }
    }

    /// Cancels a job; its worker's turn is interrupted.
    pub async fn cancel(&self, session: &str, id: &str) -> Result<JobView, String> {
        let view = self.job(session, id)?;
        if view.status.is_finished() {
            return Ok(view);
        }
        let actor = self.state().jobs.get(id).and_then(|record| record.actor.clone());
        self.update(id, |record| {
            record.view.status = JobStatus::Cancelled;
            record.view.pending_quota_choice = None;
            record.view.error = Some(CALLED_OFF.into());
            record.view.finished_at_unix_ms = Some(now_unix_ms());
        });
        if let Some(actor) = actor {
            let _ = actor.cancel().await;
        }
        self.job(session, id)
    }

    /// Waits until the jobs are finished (all of them, or any one with
    /// `any`), or `timeout` passes, and returns them as they are then. No ids
    /// means every unfinished job in the session.
    pub async fn await_jobs(&self, session: &str, ids: &[String], timeout: Duration, any: bool) -> Result<Vec<JobView>, String> {
        self.await_job_views(session, ids, timeout, any, false).await
    }

    pub(super) async fn await_jobs_for_model(&self, session: &str, ids: &[String], timeout: Duration, any: bool) -> Result<Vec<JobView>, String> {
        self.await_job_views(session, ids, timeout, any, true).await
    }

    async fn await_job_views(&self, session: &str, ids: &[String], timeout: Duration, any: bool, report_choices: bool) -> Result<Vec<JobView>, String> {
        let ids: Vec<String> = if ids.is_empty() {
            // The jobs the orchestrator gave out: one a chat message started
            // is not its to wait for.
            self.jobs(session).into_iter().filter(|job| !job.status.is_finished() && !job.chat).map(|job| job.id).collect()
        } else {
            for id in ids {
                self.job(session, id)?;
            }
            ids.to_vec()
        };
        let deadline = tokio::time::Instant::now() + timeout.min(MAX_AWAIT);
        let mut changed = self.inner.changed.subscribe();
        loop {
            let views: Vec<JobView> = ids.iter().filter_map(|id| self.job(session, id).ok()).collect();
            let finished = views.iter().filter(|job| job.status.is_finished()).count();
            let done = if any { finished > 0 || views.is_empty() } else { finished == views.len() };
            if done || (report_choices && views.iter().any(|job| job.pending_quota_choice.is_some())) {
                return Ok(views);
            }
            match tokio::time::timeout_at(deadline, changed.changed()).await {
                Ok(Ok(())) => {}
                _ => return Ok(views),
            }
        }
    }

    /// Reads now the quota of each account the team runs on that has no
    /// recent reading, in parallel, and records what comes back.
    async fn refresh_quotas(&self, accounts: Vec<AccountKey>) {
        let now = now_unix_ms();
        let stale: Vec<AccountKey> = {
            let quotas = self.quotas();
            let mut stale: Vec<AccountKey> = Vec::new();
            for account in accounts {
                let fresh = quotas.get(&account).is_some_and(|quota| now.saturating_sub(quota.observed_at_unix_ms) < QUOTA_FRESH_FOR.as_millis() as u64);
                if account.provider != Provider::Local && !fresh && !stale.contains(&account) {
                    stale.push(account);
                }
            }
            stale
        };
        let reads: Vec<_> = stale
            .into_iter()
            .map(|account| {
                let read = self.inner.launcher.read_quota(&account);
                tokio::spawn(async move { (account, tokio::time::timeout(QUOTA_READ_TIMEOUT, read).await) })
            })
            .collect();
        for read in reads {
            if let Ok((account, Ok(Ok(Some(snapshot))))) = read.await {
                self.note_account_quota(account, snapshot);
            }
        }
    }

    /// The team as the orchestrator reads it, with each worker's headroom,
    /// read now for any account without a recent reading.
    pub async fn list_workers(&self, session: &str) -> Result<serde_json::Value, String> {
        let accounts: Vec<AccountKey> = {
            let combo = self.combo(session).ok_or_else(|| "This session is not an orchestrator in ThingMaker.".to_string())?;
            combo.workers.iter().map(|slot| self.inner.launcher.account(session, slot)).collect()
        };
        tokio::join!(self.refresh_quotas(accounts), self.refresh_start_checks(session));
        let (root, combo, provider, running) = {
            let state = self.state();
            let Some(orchestrator) = state.orchestrators.get(session) else {
                return Err("This session is not an orchestrator in ThingMaker.".into());
            };
            let running = state.order.get(session).into_iter().flatten().filter(|id| state.jobs.get(*id).is_some_and(|record| !record.view.status.is_finished() && !record.view.chat)).count();
            (orchestrator.root.clone(), orchestrator.combo.clone(), orchestrator.provider, running)
        };
        let blocked = reasons(self.blocked_members(session, &root, &combo));
        let quotas = self.quotas().routing_snapshot(false);
        let now = now_unix_ms();
        let workers: Vec<serde_json::Value> = combo
            .workers
            .iter()
            .map(|slot| {
                let account = self.inner.launcher.account(session, slot);
                let model = slot.model.as_deref();
                let quota = if quotas.spent_for(&account, model, now).is_some() {
                    super::combo::spent_detail(&quotas, &account, slot, now)
                } else if slot.provider == Provider::Local {
                    "available (local model, no quota)".to_string()
                } else {
                    match quotas.get(&account) {
                        Some(_) => format!("available ({:.0}% of the tightest window used)", quotas.pressure_for(&account, model)),
                        None => "quota unknown: ThingMaker could not read this account's quota just now, so a job there may have to wait for a reset".to_string(),
                    }
                };
                // A member that cannot start is not available whatever its
                // quota says: the orchestrator reads `availability` to choose.
                let block = blocked.iter().find(|(name, _)| *name == slot.name).map(|(_, reason)| reason.as_str());
                let availability = block.map_or_else(|| quota.clone(), |reason| format!("cannot start: {reason}"));
                serde_json::json!({
                    "name": slot.name,
                    "provider": slot.provider.as_str(),
                    "model": slot.model,
                    "effort": slot.effort,
                    "capabilities": slot.capabilities,
                    "note": slot.note,
                    "availability": availability,
                    "quota": quota,
                    "startable": block.is_none(),
                    "blocked": block,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "orchestrator": provider.as_str(),
            "workers": workers,
            "runningJobs": running,
            "maxRunningJobs": MAX_RUNNING_JOBS,
        }))
    }
}

enum TurnOutcome {
    /// The turn ended. `limited` is set when it ended without doing what it
    /// was for because of a limit of its own (Codex's image tool).
    Done { text: String, limited: Option<Limit> },
    Cancelled,
    /// `transient`: a server-side hiccup worth waiting out (overloaded,
    /// dropped stream), as opposed to the account's limit (`rate_limited`).
    Failed { error: String, rate_limited: bool, reset: Option<u64>, produced: bool, transient: bool },
}

enum ImageOutcome {
    Made,
    Limited(Limit),
}

/// What an image tool call came to, from Codex's `imageGeneration` item as
/// the bridge reports it: a `savedPath`, or a `failure` of type
/// `usageLimitExceeded` with the time it resets.
fn image_outcome(output: Option<&serde_json::Value>) -> Option<ImageOutcome> {
    let output = output?;
    if output.get("savedPath").and_then(serde_json::Value::as_str).is_some_and(|path| !path.is_empty()) {
        return Some(ImageOutcome::Made);
    }
    let failure = output.get("failure").filter(|failure| failure.is_object())?;
    if failure.get("type").and_then(serde_json::Value::as_str) != Some("usageLimitExceeded") {
        return None;
    }
    let resets = failure.get("resetsAt").and_then(serde_json::Value::as_u64).map(|seconds| seconds.saturating_mul(1000));
    Some(ImageOutcome::Limited(Limit { reason: "Codex's image generation limit is spent".into(), resets_at_unix_ms: resets, capability: Some("image"), quota: true }))
}

/// When to try again: the provider's reset (with a minute's margin) when it
/// names one within the policy's patience, else the policy's delay for this
/// attempt. An error when the reset is further off than that, or the job has
/// already waited as long as the policy allows.
///
/// An orchestrator on autopilot (`patient`) waits out a usage limit for as
/// long as the provider says, with no deadline.
fn plan_wait(policy: &RetryPolicy, attempt: u32, limit: &Limit, started_unix_ms: u64, now_unix_ms: u64, patient: bool) -> Result<u64, String> {
    let patient = patient && limit.quota;
    let deadline = if patient { u64::MAX } else { started_unix_ms.saturating_add(policy.max_wait_secs.saturating_mul(1000)) };
    if now_unix_ms >= deadline {
        return Err(format!("{}; gave up after waiting {} min", limit.reason, policy.max_wait_secs / 60));
    }
    let retry_at = match limit.resets_at_unix_ms {
        // A minute past the reset, or the first delay when that is shorter.
        Some(reset) if reset > now_unix_ms => reset.saturating_add(60_000.min(policy.first_delay_secs.saturating_mul(1000))),
        _ => now_unix_ms.saturating_add(policy.delay(attempt).as_millis() as u64),
    };
    if retry_at > deadline {
        // The reset the provider named, not the retry a minute after it.
        let reason = limit.reason.trim_end().trim_end_matches(['.', ';', ',']);
        let when = match limit.resets_at_unix_ms.filter(|reset| *reset > now_unix_ms) {
            Some(reset) => format!("The quota resets at {}", super::combo::format_reset(reset / 1000)),
            None => format!("The next try would be at {}", super::combo::format_reset(retry_at / 1000)),
        };
        return Err(format!("{reason}. {when}, later than the {} min a job may wait.", policy.max_wait_secs / 60));
    }
    Ok(retry_at)
}

/// What a worker is told when it is woken after a limit.
fn resume_prompt(reason: &str) -> String {
    format!(
        "You were stopped by a temporary limit ({reason}). It should have lifted now: carry on with the task where you left off and finish it. \
As before, end with your report: what you did, the files you created or changed, and anything to check."
    )
}

/// A failure worth waiting out that is not the account's limit.
pub fn looks_transient(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["serveroverloaded", "overloaded", "responsetoomanyfailedattempts", "responsestreamdisconnected", "httpconnectionfailed", "responsestreamconnectionfailed", "internalservererror"]
        .iter()
        .any(|needle| lower.contains(needle))
}


/// Whether a failed turn was the account's limit rather than the work: the
/// Codex bridge says `rate_limit`, Claude Code says it in words.
pub fn looks_rate_limited(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["rate_limit", "rate limit", "usage limit", "hit your", "quota", "limit reached", "usagelimitexceeded"].iter().any(|needle| lower.contains(needle))
}

/// Blocked members as the router and the team list take them.
fn reasons(blocked: Vec<(String, StartBlock)>) -> Vec<(String, String)> {
    blocked.into_iter().map(|(name, block)| (name, block.reason())).collect()
}

/// Members' revisions, taken before the state lock, for one delegation.
#[derive(Default)]
struct Revisions {
    root: PathBuf,
    team: Combo,
    members: Vec<MemberState>,
}

struct MemberState {
    slot: WorkerSlot,
    account: AccountKey,
    /// Why it cannot start, when it cannot.
    block: Option<String>,
    revision: Result<Option<String>, String>,
}

impl Revisions {
    fn account(&self, slot: &WorkerSlot) -> AccountKey {
        self.members.iter().find(|member| member.slot == *slot).map(|member| member.account.clone()).unwrap_or_else(|| AccountKey::for_slot(slot))
    }

    /// `None` when the team changed since they were taken.
    fn of(&self, root: &std::path::Path, slot: &WorkerSlot) -> Option<Result<Option<String>, String>> {
        if self.root != root {
            return None;
        }
        self.members.iter().find(|member| member.slot == *slot).map(|member| member.revision.clone())
    }

    /// The members that cannot start, as `(name, reason)` for the router.
    fn blocked(&self) -> Vec<(String, String)> {
        self.members.iter().filter_map(|member| Some((member.slot.name.clone(), member.block.clone()?))).collect()
    }
}

const TEAM_CHANGED: &str = "The team kept changing while this job was being delegated. Try again.";

/// Whether an open worker can take on work meant for `slot`: what it can do
/// is the same. Its note and capabilities only guide the orchestrator, and its
/// standing instructions go with each new task, so editing those keeps it.
fn same_abilities(open: &WorkerSlot, slot: &WorkerSlot) -> bool {
    open.name == slot.name && open.provider == slot.provider && open.account_id == slot.account_id && open.model == slot.model && open.effort == slot.effort && open.resources == slot.resources
}

#[allow(clippy::too_many_arguments)]
fn initial_route(combo: &Combo, args: &DelegateArgs, quotas: &QuotaBook, blocked: &[(String, String)], now: u64, fallback_enabled: bool, account_for: impl Fn(&WorkerSlot) -> AccountKey) -> Result<Route, String> {
    let standard = || route_with(combo, args.worker.as_deref(), args.capability.as_deref(), quotas, &[], blocked, now, &account_for);
    if !fallback_enabled { return standard() }
    let without_account_limits = || route_with(combo, args.worker.as_deref(), args.capability.as_deref(), &QuotaBook::default(), &[], blocked, now, &account_for);
    if args.worker.as_deref().is_some_and(|name| !name.trim().is_empty())
        && let Ok(named) = without_account_limits()
        && args.capability.as_deref().is_none_or(|capability| quotas.capability_blocked(&named.account, capability.trim(), now).is_none())
    {
        return Ok(named);
    }
    standard().or_else(|error| {
        without_account_limits().ok().filter(|next| {
            args.capability.as_deref().is_none_or(|capability| quotas.capability_blocked(&next.account, capability.trim(), now).is_none())
        }).ok_or(error)
    })
}

/// What a worker is told. It has none of the orchestrator's conversation, so
/// the task has to stand alone; and its last message is its report, so it is
/// asked to make that message one.
/// A worker that finished an earlier job on this slot, is free, and has not
/// taken its share of jobs yet.
fn warm_worker(state: &State, session: &str, slot: &WorkerSlot, account: &AccountKey, revision: &Option<String>) -> Option<SessionActor> {
    let ids = state.order.get(session)?;
    for id in ids.iter().rev() {
        let Some(record) = state.jobs.get(id) else { continue };
        if record.view.status != JobStatus::Succeeded || record.view.worker_closed {
            continue;
        }
        let Some(actor) = &record.actor else { continue };
        if !same_abilities(&record.slot, slot) || &record.account != account || &record.revision != revision {
            continue;
        }
        let handle = actor.handle().id.as_str();
        let uses = state.jobs.values().filter(|other| other.view.worker_session.as_deref() == Some(handle));
        let mut count = 0;
        let mut busy = false;
        for other in uses {
            count += 1;
            busy |= !other.view.status.is_finished();
        }
        if busy || count >= MAX_WORKER_REUSE {
            continue;
        }
        return Some(actor.clone());
    }
    None
}

/// A task for a local image model: the orchestrator's description, the
/// helper's standing instructions as part of it (a house style, say), and
/// the task's picture files as references. Nothing else: the model would
/// draw any preamble.
pub fn image_prompt(task: &str, files: &[String], standing: Option<&str>) -> String {
    let mut prompt = cap(task.trim(), TASK_CHARS);
    if let Some(standing) = standing.map(str::trim).filter(|text| !text.is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(standing);
    }
    let pictures = files.iter().map(|file| file.trim()).filter(|file| {
        let lower = file.to_ascii_lowercase();
        [".png", ".jpg", ".jpeg", ".webp"].iter().any(|extension| lower.ends_with(extension))
    });
    for file in pictures.take(4) {
        prompt.push_str("\nReference: ");
        prompt.push_str(file);
    }
    prompt
}

pub fn worker_prompt(task: &str, files: &[String], orchestrator: Provider, follow_up: bool, brief: Option<&str>, standing: Option<&str>) -> String {
    let mut prompt = String::new();
    if follow_up {
        prompt.push_str("Follow-up from the orchestrator on the task you just did:\n\n");
    } else {
        prompt.push_str(&format!(
            "You are a worker on a team in ThingMaker, the user's desktop for several AI providers. The orchestrator ({}) delegated this task to you. You share its workspace and files but not its conversation. \
Do the task completely without asking questions: where something is ambiguous, make a reasonable choice and say so. \
Check your work with the narrowest command that proves it — the one test file, type check or script for what you changed. Do not run the full build, the whole test suite, end-to-end or smoke tests, or take screenshots unless the task asks for them: the milestone's own check runs those once for everyone, and other workers are changing the same files right now, so a full run would fail on their unfinished work. Do not wait in sleep loops; if something has to happen first, say so in your report. \
End with a short report as your final message, a few lines at most: what you did, the files you created or changed (paths), and anything the orchestrator should check. It can read the files itself, so do not paste their contents.\n\n",
            orchestrator.label()
        ));
        if let Some(standing) = standing.map(str::trim).filter(|text| !text.is_empty()) {
            prompt.push_str(&format!("The user's own instructions for you, for every task you are given:\n\n{standing}\n\n"));
        }
        if let Some(brief) = brief {
            prompt.push_str(&format!("Project brief ({BRIEF_PATH}, kept by the orchestrator) — start from this instead of exploring the codebase; open only the files the task needs:\n\n{brief}\n\n"));
        }
        prompt.push_str("Task:\n");
    }
    prompt.push_str(&cap(task, TASK_CHARS));
    let files: Vec<&str> = files.iter().map(|file| file.trim()).filter(|file| !file.is_empty()).take(50).collect();
    if !files.is_empty() {
        prompt.push_str("\n\nFiles to start from:\n");
        for file in files {
            prompt.push_str("- ");
            prompt.push_str(file);
            prompt.push('\n');
        }
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::{super::combo::route, *};

    #[test]
    fn a_pinned_job_routes_against_its_own_worker_alone() {
        let slot = |name: &str, provider| WorkerSlot { name: name.into(), provider, account_id: None, model: None, effort: None, capabilities: Vec::new(), note: None, prompt: None, resources: None };
        let combo = Combo { workers: vec![slot("Reviewer A", Provider::Claude), slot("Reviewer B", Provider::Codex)], native_subagents: false, ..Default::default() };
        let pinned = DelegateArgs { task: "review".into(), worker: Some("Reviewer A".into()), pinned: true, ..DelegateArgs::default() };
        assert_eq!(team_for(&combo, &pinned, Provider::Claude).workers.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Reviewer A"]);
        // With Claude spent, the router has nobody to move it to: it waits.
        let mut quotas = QuotaBook::default();
        quotas.note_refusal(&AccountKey::new(Provider::Claude, "default"), 1_000);
        assert!(route(&team_for(&combo, &pinned, Provider::Claude), Some("Reviewer A"), None, &quotas, &[], 1_000, AccountKey::for_slot).is_err());
        assert!(route(&combo, Some("Reviewer A"), None, &quotas, &[], 1_000, AccountKey::for_slot).unwrap().rerouted_from.is_some(), "unpinned, it would move");
        let free = DelegateArgs { pinned: false, ..pinned };
        assert_eq!(team_for(&combo, &free, Provider::Claude).workers.len(), 2);
    }

    #[test]
    fn a_local_lead_hires_only_local_helpers() {
        let slot = |name: &str, provider| WorkerSlot { name: name.into(), provider, account_id: None, model: None, effort: None, capabilities: Vec::new(), note: None, prompt: None, resources: None };
        let combo = Combo { workers: vec![slot("Cloud", Provider::Claude), slot("Coder", Provider::Local)], native_subagents: false, ..Default::default() };
        let args = DelegateArgs { task: "edit".into(), ..DelegateArgs::default() };
        let team = team_for(&combo, &args, Provider::Local);
        assert_eq!(team.workers.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Coder"]);
        let named_cloud = DelegateArgs { worker: Some("Cloud".into()), ..args.clone() };
        assert!(route(&team_for(&combo, &named_cloud, Provider::Local), Some("Cloud"), None, &QuotaBook::default(), &[], 1_000, AccountKey::for_slot).is_err(), "asking for a cloud helper by name fails");
        assert_eq!(team_for(&combo, &args, Provider::Claude).workers.len(), 2, "a cloud lead may hire a local helper");
    }

    #[test]
    fn a_worker_is_told_the_task_stands_alone_and_its_last_message_is_the_report() {
        let prompt = worker_prompt("Draw the app icon", &["assets/".into(), " ".into()], Provider::Claude, false, Some("# Brief\nRust + React."), Some("Flat pastel style, no gradients."));
        assert!(prompt.contains("The user's own instructions for you, for every task you are given:\n\nFlat pastel style, no gradients."));
        assert!(prompt.find("Flat pastel style") < prompt.find("Draw the app icon"), "the instructions come before the task");
        assert!(prompt.contains("narrowest command that proves it"), "a worker checks its own change, not the whole project");
        assert!(prompt.contains("Project brief (docs/big-thing/BRIEF.md") && prompt.contains("Rust + React.") && prompt.find("Rust + React.") < prompt.find("Draw the app icon"));
        assert!(prompt.contains("orchestrator (Claude Code)"));
        assert!(prompt.contains("final message"));
        assert!(prompt.ends_with("Files to start from:\n- assets/\n"));
        let follow = worker_prompt("Make it blue", &[], Provider::Codex, true, Some("ignored"), Some("also ignored"));
        assert!(!follow.contains("also ignored"), "a follow-up has the instructions already");
        assert!(!follow.contains("ignored"), "a follow-up has the brief already");
        assert!(follow.starts_with("Follow-up"));
        assert!(!follow.contains("worker on a team in ThingMaker"));
    }

    #[test]
    fn an_image_helper_gets_only_the_picture_its_style_and_references() {
        let prompt = image_prompt("  A knight sprite, side view\nSize: 512  ", &["art/ref.PNG".into(), "src/main.rs".into()], Some("Pixel art, 32 colours."));
        assert_eq!(prompt, "A knight sprite, side view\nSize: 512\n\nPixel art, 32 colours.\nReference: art/ref.PNG");
        let slot = |model: &str| WorkerSlot { name: "Local Artist".into(), provider: Provider::Local, account_id: None, model: Some(model.into()), effort: None, capabilities: vec!["image".into()], note: None, prompt: None, resources: None };
        assert!(slot("@image/flux2-klein-4b").is_local_image());
        assert!(!slot("@agent/qwen3:8b").is_local_image());
        assert!(!WorkerSlot { provider: Provider::Codex, ..slot("@image/x") }.is_local_image(), "only a local model is an image model");
    }

    #[test]
    fn a_refusal_reads_as_a_rate_limit_in_either_providers_words() {
        assert!(looks_rate_limited("rate_limit: You've hit your usage limit. Try again in 2 hours."));
        assert!(looks_rate_limited("Claude AI usage limit reached|1790785099"));
        assert!(looks_rate_limited("You've hit your session limit"));
        assert!(!looks_rate_limited("the tests failed"));
    }
}
