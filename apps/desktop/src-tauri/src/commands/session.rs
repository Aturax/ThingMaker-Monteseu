//! Session lifecycle commands (spec section 8, 20.1).
//!
//! Opening requires an explicit trusted-local decision (UX-02): an agent
//! starts the project's configured MCP servers and runs its tools, so
//! launching one is executing project configuration. Submissions are recorded
//! in the durable outbox before the frame is written. Quota fallback may
//! retry the same request only after positive evidence of a refusal before execution.

use std::{path::{Path, PathBuf}, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{State, ipc::Channel};
use thingmaker_supervisor::{
    DecimalId, DesktopError, SessionHandle,
    acp::{LaunchTarget, SessionId},
    delegation::Combo,
    integrations::member_resources::ResourceSelection,
    agents::{
        PermissionStance, Provider,
        claude::launch::{CLAUDE_ORCHESTRATOR_EFFORT, CLAUDE_ORCHESTRATOR_FALLBACK, CLAUDE_ORCHESTRATOR_MODEL, ClaudeLaunchOptions},
        codex::CodexLaunchOptions,
        gemini::GeminiLaunchOptions,
        usage::TranscriptUsage,
    },
    security::EnvironmentProfile,
    storage::{
        Storage, content_hash,
        workspaces::{ArchiveState, SESSION_ACCOUNT, SessionOrigin, SessionRecord, TrustState, WorkspaceRecord},
    },
    supervisor::{
        AgentLaunch, EnqueueOutcome, EventEnvelope, QueueOp, QueueReply, QueuedPrompt, SessionActor, SessionActorConfig,
        Snapshot, SteerOutcome, SubmissionOutcome, SubmissionState,
        chat_quota::{ChatQuota, StoredContinuation, stored_continuation}, session_actor::QUEUE_RESTORE_LIMIT_BYTES,
    },
};

use super::{CommandResult, storage_error};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OpenRequestMode {
    New,
    Resume { session_id: String },
    /// A copy of the agent's session `session_id`, with its whole
    /// conversation as context: a side session of it.
    Fork { session_id: String },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkSource {
    workspace_id: String,
    agent_session_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    /// For both native and summary forks, including copies into another worktree.
    pub fork_source: Option<ForkSource>,
    pub workspace_id: String,
    pub mode: OpenRequestMode,
    /// Which provider to launch. On a resume the session's own record wins:
    /// its transcript was written by that provider.
    #[serde(default)]
    pub provider: Option<Provider>,
    /// The account to pin this session to, independently of the provider's
    /// active one. It is kept with the session: a later resume without one
    /// runs on it again. Desktop only; the phone's requests have it removed
    /// (`remote::dispatch`).
    #[serde(default)]
    pub account_id: Option<String>,
    /// A team assignment stays fixed even when it names the active account.
    #[serde(default)]
    pub fixed_account: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    pub resources: Option<ResourceSelection>,
    /// The team this session starts with. `None` keeps the one it had, or
    /// the user's default.
    #[serde(default)]
    pub combo: Option<Combo>,
    /// The attachment handle of the main session this one is a side session
    /// of. Its run tools then act on the main session's goal.
    #[serde(default)]
    pub side_of: Option<String>,
    /// For a fork: the agent's message the copy ends at. Absent copies the
    /// whole conversation.
    #[serde(default)]
    pub fork_at: Option<String>,
}


#[derive(Debug, Serialize, Deserialize)]
pub(super) struct LocalSessionSetup {
    pub model: String,
    pub resources: Option<ResourceSelection>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenResponse {
    pub handle: SessionHandle,
    pub desktop_session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    local_setup: Option<LocalSessionSetup>,
    pub snapshot: Snapshot,
}

fn trusted_workspace(state: &AppState, workspace_id: &str) -> CommandResult<thingmaker_supervisor::storage::workspaces::WorkspaceRecord> {
    let record = state
        .with_storage(|storage| storage.workspace_get(workspace_id))
        .map_err(storage_error)?
        .ok_or_else(|| DesktopError::not_ready("workspace not found"))?;
    // Every workspace is trusted (see `workspace::ensure_trusted`).
    super::workspace::ensure_trusted(state, record)
}

/// What an agent may do without asking
/// (docs/plans/odyssey-second-orchestrator.md §2.2).
///
/// The same gate a desktop-run check passes. A trusted workspace has already
/// been agreed to be one where this machine runs the project's code, so an
/// unattended run accepting its own edits is inside that agreement; anything
/// else is not, and the run plans rather than acts.
fn permission_for(record: &WorkspaceRecord) -> PermissionStance {
    match record.trust_state {
        TrustState::TrustedLocal => PermissionStance::AcceptEdits,
        _ => PermissionStance::ReadOnly,
    }
}

/// Whether the provider has a transcript for `session_id`, which is what a
/// resume replays.
fn transcript_exists(state: &AppState, provider: Provider, root: &Path, session_id: &str) -> bool {
    let Some(home) = state.home.clone() else { return true };
    match provider {
        Provider::Claude => thingmaker_supervisor::agents::claude::transcript_usage::transcript_path(&home, root, session_id).is_file(),
        Provider::Codex => {
            let codex_home = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
            thingmaker_supervisor::agents::codex::transcript_usage::find_rollout(&codex_home, session_id).is_some()
        }
        Provider::Gemini => {
            use thingmaker_supervisor::agents::{accounts, gemini::launch::conversation_path};
            conversation_path(&home, session_id).is_file() || state.accounts().iter().filter(|a| a.provider == Provider::Gemini)
                .any(|a| conversation_path(&accounts::account_folder(&state.data_dir, a.provider, &a.id), session_id).is_file())
        }
        Provider::Local => thingmaker_supervisor::agents::local::conversation_exists(&thingmaker_supervisor::agents::local::local_home(&state.data_dir), root, session_id),
    }
}

/// Resume history must be present in the selected CLI profile.
fn account_transcript_exists(state: &AppState, provider: Provider, account: &str, root: &Path, id: &str) -> CommandResult<bool> {
    let folder = state.try_account_folder(provider, Some(account))?;
    Ok(match provider {
        Provider::Claude => folder.as_ref().map(|dir| thingmaker_supervisor::agents::claude::transcript_usage::transcript_path_in(dir, root, id).is_file())
            .unwrap_or_else(|| transcript_exists(state, provider, root, id)),
        Provider::Codex => folder.as_ref().map(|dir| thingmaker_supervisor::agents::codex::transcript_usage::find_rollout(dir, id).is_some())
            .unwrap_or_else(|| transcript_exists(state, provider, root, id)),
        Provider::Gemini => folder.as_ref().or(state.home.as_ref())
            .is_some_and(|home| thingmaker_supervisor::agents::gemini::launch::conversation_path(home, id).is_file()),
        Provider::Local => transcript_exists(state, provider, root, id),
    })
}

/// For a fork into another folder (a worktree of the project): Claude Code
/// keeps a session's transcript under its folder, and copies one only from
/// there, so the source's transcript is put beside this folder's sessions
/// first. Codex keeps its threads in one place, and needs nothing.
fn bring_transcript(state: &AppState, provider: Provider, record: &WorkspaceRecord, session_id: &str, source: Option<&SessionRecord>) -> bool {
    if provider != Provider::Claude {
        return false;
    }
    let Some(home) = state.home.clone() else { return false };
    let Some(source) = source else { return false };
    let Ok(Some(workspace)) = state.with_storage(|storage| storage.workspace_get(&source.workspace_id)) else { return false };
    let from = thingmaker_supervisor::agents::claude::transcript_usage::transcript_path(&home, Path::new(&workspace.canonical_root), session_id);
    let to = thingmaker_supervisor::agents::claude::transcript_usage::transcript_path(&home, Path::new(&record.canonical_root), session_id);
    if !from.is_file() || to.exists() {
        return to.is_file();
    }
    let copied = to.parent().is_some_and(|folder| std::fs::create_dir_all(folder).is_ok()) && std::fs::copy(&from, &to).is_ok();
    if !copied {
        tracing::warn!(from = %from.display(), to = %to.display(), "could not bring a transcript over for a fork");
    }
    copied
}

/// [`build_launch_for_account`] on the provider's active account.
#[cfg(test)]
pub(crate) fn build_launch(
    state: &AppState,
    record: &WorkspaceRecord,
    provider: Provider,
    model: Option<String>,
    effort: Option<String>,
    resume: Option<String>,
    reserved: SessionId,
) -> CommandResult<(LaunchTarget, AgentLaunch)> {
    let account_id = state.session_account_id(provider, None)?;
    build_launch_for_account(state, record, provider, model, effort, resume, reserved, &account_id)
}

/// A provider's launch for a session in `record` on the account named, used
/// for the user's sessions and for workers alike: the program found, the
/// workspace's trust as the permission stance, and the model and effort as
/// given. The account is the provider's active one, or the one a session
/// (or a worker's leader) is pinned to.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_launch_for_account(
    state: &AppState,
    record: &WorkspaceRecord,
    provider: Provider,
    model: Option<String>,
    effort: Option<String>,
    resume: Option<String>,
    reserved: SessionId,
    account_id: &str,
) -> CommandResult<(LaunchTarget, AgentLaunch)> {
    // Resolve the pinned account before provider discovery; invalid selection
    // must never fall back to another provider account or its credentials.
    let account_folder = state.try_account_folder(provider, Some(account_id))?;
    let root = Path::new(&record.canonical_root);
    // A local launch finds what it runs for itself; an image model does not
    // need Ollama at all.
    if provider == Provider::Local {
        if !model.as_deref().is_some_and(thingmaker_supervisor::agents::local::images::is_image_model) {
            state.resolve_provider(provider)?;
        }
        return local_launch(state, root, record, model, effort, resume, reserved);
    }
    let resolved = state.resolve_provider(provider)?;
    Ok(match provider {
        Provider::Claude => {
            let mut options = ClaudeLaunchOptions::new(root, resolved.program.clone(), resolved.prefix_args.clone());
            // The same reservation the caller vetted, so the actor's handle
            // is the id it checked for a duplicate attachment.
            options.reserved = reserved;
            options.model = model;
            options.model_fallback = Some(CLAUDE_ORCHESTRATOR_FALLBACK.to_string());
            options.effort = effort;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            // The selected account's profile, with its own sign-in.
            options.config_dir = account_folder;
            (LaunchTarget::executable(resolved.program), AgentLaunch::Claude(options))
        }
        Provider::Codex => {
            let mut options = CodexLaunchOptions::new(root, resolved.program.clone());
            options.reserved = reserved;
            options.model = model;
            options.effort = effort;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            options.codex_home = account_folder;
            (LaunchTarget::executable(resolved.program), AgentLaunch::Codex(options))
        }
        Provider::Gemini => {
            let mut options = GeminiLaunchOptions::new(root, resolved.program.clone());
            options.account_home = account_folder;
            if let Some(folder) = options.account_home.as_deref() {
                thingmaker_supervisor::agents::gemini::launch::require_isolated_token(folder).map_err(DesktopError::unsupported)?;
            }
            options.reserved = reserved;
            options.model = model;
            options.effort = effort;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            (LaunchTarget::executable(resolved.program), AgentLaunch::Gemini(options))
        }
        Provider::Local => unreachable!("a local launch returns above"),
    })
}

/// The `node_modules` folder an adapter script lives in, so its package and
/// the Claude Code binary it ships are granted together.
pub(super) fn adapter_package_root(script: &Path) -> Option<PathBuf> {
    script.ancestors().find(|dir| dir.file_name().is_some_and(|name| name == "node_modules")).map(Path::to_path_buf).or_else(|| script.parent().map(Path::to_path_buf))
}

/// The agent's own program, whose folder joins PATH: for a sandboxed local
/// agent that is Node, not the `sandbox-exec` that starts it.
pub(crate) fn program_of(target: &LaunchTarget, launch: &AgentLaunch) -> PathBuf {
    match launch {
        AgentLaunch::Claude(options) if options.local.is_some() => options.node.clone(),
        AgentLaunch::Codex(options) if options.local => options.program.clone(),
        _ => target.executable.clone(),
    }
}

/// A Local Models launch. A chat is this executable as its own small ACP
/// agent; an agent is the Claude adapter pointed at Ollama, inside the
/// sandbox that lets it reach only this computer. Both are Claude-style
/// launches carrying a [`LocalTarget`].
fn local_launch(
    state: &AppState,
    root: &Path,
    record: &WorkspaceRecord,
    model: Option<String>,
    effort: Option<String>,
    resume: Option<String>,
    reserved: SessionId,
) -> CommandResult<(LaunchTarget, AgentLaunch)> {
    use thingmaker_supervisor::agents::local::{self, sandbox, LocalKind, LocalTarget};
    let id = model
        .or_else(local::first_installed)
        .ok_or_else(|| DesktopError::not_ready("No local model is installed. Get one in Providers, under Local Models."))?;
    let (kind, name) = local::parse_model(&id);
    let name = name.to_string();
    let home = local::local_home(&state.data_dir);
    let chosen = state.with_storage(|storage| storage.setting_get::<u64>(local::WINDOW_SETTING, &name)).ok().flatten();
    let window = local::window_for(&name, chosen);
    match kind {
        LocalKind::Image => {
            let image = local::images::model(&name).ok_or_else(|| DesktopError::not_ready(format!("{name} is not an image model ThingMaker knows")))?;
            let images = local::images::ImageHome::new(&state.data_dir);
            if images.engine_version().is_none() || !images.is_installed(image) {
                return Err(DesktopError::not_ready(format!("{} is not set up on this computer. Get it in Providers, under Local Image Generation.", image.name)));
            }
            let exe = std::env::current_exe().map_err(|error| DesktopError::io(format!("could not find ThingMaker's own program: {error}")))?;
            let mut options = ClaudeLaunchOptions::new(root, exe.clone(), vec![local::images::IMAGE_ARG.to_string()]);
            options.reserved = reserved;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            options.local = Some(LocalTarget { kind, model: name.clone(), served: name, window: 0, home });
            Ok((LaunchTarget::executable(exe), AgentLaunch::Claude(options)))
        }
        LocalKind::Chat => {
            let exe = std::env::current_exe().map_err(|error| DesktopError::io(format!("could not find ThingMaker's own program: {error}")))?;
            let mut options = ClaudeLaunchOptions::new(root, exe.clone(), vec![local::chat_agent::CHAT_ARG.to_string()]);
            options.reserved = reserved;
            options.effort = effort;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            options.local = Some(LocalTarget { kind, model: name.clone(), served: name, window, home });
            Ok((LaunchTarget::executable(exe), AgentLaunch::Claude(options)))
        }
        LocalKind::Agent if local::agent_harness(&id) == Some(Provider::Codex) => {
            let binary = state.resolve_provider(Provider::Codex)?.program;
            let version = std::thread::spawn(|| local::ollama::Ollama::local().version()).join()
                .map_err(|_| DesktopError::not_ready("Ollama version check stopped"))?.map_err(DesktopError::not_ready)?;
            if !local::ollama::supports_responses(&version) {
                return Err(DesktopError::not_ready("Local Codex requires Ollama 0.13.3 or newer"));
            }
            let served = local::prepare_agent_model(&name, window).map_err(DesktopError::not_ready)?;
            let codex_home = home.join("codex");
            std::fs::create_dir_all(&codex_home).map_err(|error| DesktopError::io(error.to_string()))?;
            let programs = binary.parent().map(Path::to_path_buf).into_iter().collect::<Vec<_>>();
            sandbox::prepare(root, &home, &programs).map_err(DesktopError::unsupported)?;
            let (program, prefix_args) = sandbox::wrap(&binary, &[]).map_err(DesktopError::unsupported)?;
            let mut options = CodexLaunchOptions::new(root, binary);
            options.local = true;
            options.resources = Some(Default::default());
            options.codex_home = Some(codex_home);
            options.reserved = reserved;
            options.resume = resume;
            options.model = Some(served);
            options.permission_mode = permission_for(record);
            options.config.insert("web_search".into(), "disabled".into());
            options.config.insert("model_context_window".into(), window.into());
            Ok((LaunchTarget { executable: program, prefix_args }, AgentLaunch::Codex(options)))
        }
        LocalKind::Agent => {
            let adapter = state.resolve_provider(Provider::Claude).map_err(|error| DesktopError::not_ready(format!("A local agent runs Claude Code's adapter, which is missing: {}", error.message)))?;
            // Ollama loads a plain model with a 4,096-token window, too small
            // for an agent's instructions; the copy carries a bigger one.
            let served = local::prepare_agent_model(&name, window).map_err(|error| DesktopError::not_ready(format!("Ollama could not prepare {name}: {error}")))?;
            // On Windows the AppContainer sees only what it is granted.
            let programs: Vec<PathBuf> = std::iter::once(adapter.program.parent().map(Path::to_path_buf))
                .chain(adapter.prefix_args.first().map(|script| adapter_package_root(Path::new(script))))
                .flatten()
                .collect();
            sandbox::prepare(root, &home, &programs).map_err(DesktopError::unsupported)?;
            let (program, prefix) = sandbox::wrap(&adapter.program, &[]).map_err(DesktopError::unsupported)?;
            let mut options = ClaudeLaunchOptions::new(root, adapter.program.clone(), adapter.prefix_args.clone());
            options.reserved = reserved;
            options.permission_mode = permission_for(record);
            options.resume = resume;
            options.local = Some(LocalTarget { kind, model: name, served, window, home });
            Ok((LaunchTarget { executable: program, prefix_args: prefix }, AgentLaunch::Claude(options)))
        }
    }
}

/// The documented environment plus the user's runtime variables.
pub(crate) fn launch_environment(state: &AppState) -> EnvironmentProfile {
    let mut environment = EnvironmentProfile::trusted_local();
    // Opened from the Dock, the app has macOS's minimal PATH; the folders
    // `npx`, `uvx` and friends live in are added so MCP servers start.
    if let Some(home) = &state.home {
        environment = environment.with_tool_paths(home);
    }
    let (extra, missing) = super::runtime_env::resolve_for_launch(state);
    for (name, value) in extra {
        environment = environment.with_set(name, value);
    }
    if !missing.is_empty() {
        tracing::warn!(?missing, "runtime environment variables configured but not readable from the keychain");
    }
    environment
}

fn source_record(storage: &Storage, workspace: &str, mode: &OpenRequestMode, source: Option<&ForkSource>) -> CommandResult<Option<SessionRecord>> {
    if let Some(source) = source {
        let valid = match mode {
            OpenRequestMode::New => true,
            OpenRequestMode::Fork { session_id } => session_id == &source.agent_session_id,
            OpenRequestMode::Resume { .. } => false,
        };
        if !valid { return Err(DesktopError::conflict("Fork source does not match the session being copied")); }
        let row = storage.session_by_agent_id(&source.workspace_id, &source.agent_session_id).map_err(storage_error)?
            .ok_or_else(|| DesktopError::not_ready("The source session could not be found"))?;
        return Ok(Some(row));
    }
    match mode {
        OpenRequestMode::Resume { session_id } => storage.session_by_agent_id(workspace, session_id).map_err(storage_error),
        OpenRequestMode::Fork { session_id } => match storage.session_by_agent_id(workspace, session_id).map_err(storage_error)? {
            Some(row) => Ok(Some(row)),
            None => storage.session_by_agent_id_anywhere(session_id).map_err(storage_error),
        },
        OpenRequestMode::New => Ok(None),
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum AccountPin {
    Fixed { id: String },
    Legacy(String),
}

impl AccountPin {
    fn id(&self) -> &str {
        match self { Self::Fixed { id } | Self::Legacy(id) => id }
    }
}

fn pinned_account(state: &AppState, provider: Provider, requested: Option<&str>, fixed: bool, recorded: Option<&SessionRecord>) -> CommandResult<Option<AccountPin>> {
    if let Some(requested) = requested {
        let id = state.session_account_id(provider, Some(requested))?;
        return Ok(if fixed { Some(AccountPin::Fixed { id }) } else if id != state.active_account(provider) { Some(AccountPin::Legacy(id)) } else { None });
    }
    let Some(row) = recorded else { return Ok(None) };
    let pin = state.with_storage(|s| s.setting_get::<AccountPin>(SESSION_ACCOUNT, &row.id)).map_err(storage_error)?;
    match pin {
        Some(pin @ AccountPin::Fixed { .. }) => {
            state.session_account_id(provider, Some(pin.id()))?;
            Ok(Some(pin))
        }
        Some(pin @ AccountPin::Legacy(_)) if state.session_account_id(provider, Some(pin.id())).is_ok() => Ok(Some(pin)),
        _ => Ok(None),
    }
}

pub(super) fn stored_session_account(state: &AppState, row_id: &str) -> Option<String> {
    state.with_storage(|s| s.setting_get::<AccountPin>(SESSION_ACCOUNT, row_id)).ok().flatten().map(|pin| pin.id().to_owned())
}

pub(super) fn store_fixed_account(state: &AppState, row_id: &str, id: &str) -> CommandResult<()> {
    state.with_storage(|s| s.setting_set(SESSION_ACCOUNT, row_id, &AccountPin::Fixed { id: id.into() })).map_err(storage_error)
}

fn keep_pin(state: &AppState, row_id: &str, handle: &str, provider: Provider, pinned: Option<&AccountPin>) -> CommandResult<()> {
    match pinned {
        Some(pin) => {
            state.with_storage(|s| s.setting_set(SESSION_ACCOUNT, row_id, pin)).map_err(storage_error)?;
            state.set_pinned_account(handle, provider, pin.id());
        }
        None => state.with_storage(|s| s.setting_delete(SESSION_ACCOUNT, row_id)).map_err(storage_error)?,
    }
    Ok(())
}

fn restore_setup(storage: &Storage, recorded: Option<&SessionRecord>, model: Option<String>, requested: Option<ResourceSelection>) -> CommandResult<(Option<String>, Option<ResourceSelection>)> {
    let Some(row) = recorded else { return Ok((model, requested)); };
    if row.provider == Provider::Local && let Some(saved) = storage.setting_get::<LocalSessionSetup>("localSessionSetup", &row.id).map_err(storage_error)? {
        return Ok((Some(saved.model), saved.resources));
    }
    // No saved policy (a session from before policies were kept, or a row
    // made by pin, rename or archive) means what it always meant: inherit
    // the user's and the project's skills and MCP servers. Treating it as an
    // empty selection would strip every older session on its next resume,
    // and save that for good.
    let selection = storage.session_resources(&row.id).map_err(storage_error)?.unwrap_or(requested);
    Ok((model, selection))
}

fn chat_quota_config(
    state: &AppState, workspace_id: &str, provider: Provider, account: &str, restored: Option<&StoredContinuation>,
) -> Option<ChatQuota> {
    if !thingmaker_supervisor::agents::accounts::supports_accounts(provider) {
        return None;
    }
    let delegation = state.delegation.get()?.clone();
    let primary_account = restored.map(|restored| restored.primary_account.clone())
        .unwrap_or_else(|| account.to_owned());
    Some(ChatQuota {
        delegation, storage: Arc::clone(&state.storage), workspace_id: workspace_id.into(),
        primary_account, data_dir: state.data_dir.clone(),
    })
}

struct NativeOpen<'a> {
    state: &'a AppState,
    id: &'a str,
}

impl<'a> NativeOpen<'a> {
    fn reserve(state: &'a AppState, id: &'a str) -> CommandResult<Self> {
        let mut opening = state.opening_native_sessions.lock().unwrap_or_else(|guard| guard.into_inner());
        if !opening.insert(id.into()) {
            return Err(DesktopError::conflict("This conversation is already opening"));
        }
        Ok(Self { state, id })
    }
}

impl Drop for NativeOpen<'_> {
    fn drop(&mut self) {
        self.state.opening_native_sessions.lock().unwrap_or_else(|guard| guard.into_inner()).remove(self.id);
    }
}

#[tauri::command]
pub async fn session_open(request: OpenRequest, state: State<'_, AppState>) -> CommandResult<OpenResponse> {
    let record = trusted_workspace(&state, &request.workspace_id)?;
    let _reservation = match &request.mode {
        OpenRequestMode::Resume { session_id } => Some(NativeOpen::reserve(&state, session_id)?),
        _ => None,
    };
    let session_id = match &request.mode {
        OpenRequestMode::New | OpenRequestMode::Fork { .. } => SessionId::reserve(),
        OpenRequestMode::Resume { session_id } => SessionId::new(session_id.clone())?,
    };
    // By the handle, and by the agent's own id: a worker opened by a
    // delegation is addressed by a reserved handle, and resuming its id would
    // start a second process on a session the first one is still writing.
    let running_elsewhere = matches!(&request.mode, OpenRequestMode::Resume { session_id } if state.conversation_attached(session_id));
    if state.actor(session_id.as_str()).is_some() || running_elsewhere {
        return Err(DesktopError::conflict(
            "This session is already attached in this application. Use the existing attachment instead of starting a second agent process.",
        ));
    }
    let recorded = state.with_storage(|s| source_record(s, &record.id, &request.mode, request.fork_source.as_ref()))?;
    let provider = recorded.as_ref().map(|row| row.provider).or(request.provider).unwrap_or_default();
    // Before anything is opened, copied or marked: such a selection only runs
    // as a team worker, and a worker's conversation outlives its private home.
    let (_, asked) = state.with_storage(|s| restore_setup(s, recorded.as_ref(), None, request.resources.clone()))?;
    if let Some(block) = super::member_resources::direct_session_block(provider, recorded.is_some(), asked.as_ref()) {
        return Err(DesktopError::unsupported(block.reason()));
    }
    // The account asked for, else the one this session (or the one it is
    // copied from) was pinned to, else the provider's active account.
    let pinned = pinned_account(&state, provider, request.account_id.as_deref(), request.fixed_account, recorded.as_ref())?;
    let continuation = recorded.as_ref().filter(|_| matches!(request.mode, OpenRequestMode::Resume { .. }))
        .and_then(|row| state.with_storage(|s| stored_continuation(s, &row.id)));
    let rotated_account = if request.account_id.is_none() && continuation.is_some() {
        recorded.as_ref().and_then(|row| row.native_account_id.as_deref())
            .and_then(|account| state.session_account_id(provider, Some(account)).ok())
    } else {
        None
    };
    let account_id = match &pinned {
        Some(pin) => pin.id().to_owned(),
        None => rotated_account.map_or_else(|| state.session_account_id(provider, None), Ok)?,
    };
    let resume = match &request.mode {
        OpenRequestMode::Resume { session_id } if provider == Provider::Local => Some(session_id.clone()),
        OpenRequestMode::Resume { .. } => recorded.as_ref()
            .and_then(|row| row.native_resume_id(&record.id, &record.canonical_root, provider, &account_id))
            .map(str::to_string),
        _ => None,
    };
    // A session that never got a prompt has no transcript, so its provider
    // has nothing to resume and would answer "resource not found". Its row
    // is a tombstone: hidden, and said so plainly.
    if let Some(session_id) = &resume
        && !account_transcript_exists(&state, provider, &account_id, Path::new(&record.canonical_root), session_id)?
    {
        if let Ok(Some(row)) = state.with_storage(|storage| storage.session_by_agent_id(&record.id, session_id)) {
            let _ = state.with_storage(|storage| storage.session_set_archive(&row.id, thingmaker_supervisor::storage::workspaces::ArchiveState::Unavailable));
        }
        return Err(DesktopError::not_ready(format!(
            "The transcript for this {} session could not be found. Its record is retained and will reappear when the transcript is available again.",
            provider.label()
        )));
    }
    if let OpenRequestMode::Fork { session_id } = &request.mode
        && !transcript_exists(&state, provider, Path::new(&record.canonical_root), session_id)
        && !bring_transcript(&state, provider, &record, session_id, recorded.as_ref())
    {
        return Err(DesktopError::not_ready("This session has no conversation to copy yet. Send it a message first."));
    }
    // The user's orchestrator settings, read once so the launch can fall back
    // to the built-in preference without the storage call happening twice.
    let settings: Option<serde_json::Value> = state
        .with_storage(|storage| storage.setting_get("notifications", thingmaker_supervisor::storage::settings::GLOBAL_SCOPE))
        .map_err(storage_error)?;
    let read_setting = |key: &str| {
        settings
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .filter(|text| !text.trim().is_empty())
    };
    // An explicit request wins; then the user's setting; then the built-in
    // preference. Codex has no built-in one: the account's default stands.
    let (model, effort) = match provider {
        Provider::Claude => (
            request.model.clone().or_else(|| read_setting("claudeOrchestratorModel")).or_else(|| Some(CLAUDE_ORCHESTRATOR_MODEL.to_string())),
            request.reasoning_effort.clone().or_else(|| read_setting("claudeOrchestratorEffort")).or_else(|| Some(CLAUDE_ORCHESTRATOR_EFFORT.to_string())),
        ),
        Provider::Codex | Provider::Gemini | Provider::Local => (request.model.clone(), request.reasoning_effort.clone()),
    };
    let (model, selection) = state.with_storage(|s| restore_setup(s, recorded.as_ref(), model, request.resources.clone()))?;
    let resolved = super::member_resources::resolve_for(&state, Path::new(&record.canonical_root), provider, model.as_deref(), selection.as_ref())?;
    let opened_model = model.clone();
    let (target, mut launch) = build_launch_for_account(&state, &record, provider, model, effort, resume.clone(), session_id.clone(), &account_id)?;
    // A Gemini fork can only read the source from the selected profile.
    if let AgentLaunch::Gemini(options) = &launch
        && let OpenRequestMode::Fork { session_id } = &request.mode
        && let Some(home) = options.account_home.as_ref().or(state.home.as_ref())
        && !thingmaker_supervisor::agents::gemini::launch::conversation_path(home, session_id).is_file()
    {
        return Err(DesktopError::not_ready("This Gemini conversation is stored under another account. Select the account that started it and reopen it."));
    }
    let generation = 1;
    let program = program_of(&target, &launch);
    let mut config = SessionActorConfig::new(target, launch.clone());
    config.account_id = Some(account_id.clone());
    if request.side_of.is_none() && !matches!(request.mode, OpenRequestMode::Fork { .. }) {
        let restored = continuation.as_ref().filter(|_| resume.is_some());
        config.chat_quota = chat_quota_config(&state, &record.id, provider, &account_id, restored);
        config.quota_continuation = restored.map(|restored| restored.continuation.clone());
    }
    config.environment = launch_environment(&state).with_program_dir(&program);
    config.attachment_generation = generation;
    if let OpenRequestMode::Fork { session_id } = &request.mode {
        config.fork_from = Some(session_id.clone());
        config.fork_at = request.fork_at.clone();
    }
    config.before_prompt = Some(super::review::turn_snapshots(&state, &record.id, &record.canonical_root));

    // Every session the user opens leads a team, even an empty one: workers
    // can be added while it runs.
    // A fork starts with its main session's team: it has the same tools.
    let row_before = recorded.as_ref().map(|row| row.id.as_str());
    let combo = super::delegation::starting_combo(&state, request.combo.clone(), row_before);
    // A Gemini conversation keeps the transport it began on: only one that
    // started with a team to lead runs on native `agy acp`.
    let resumed_row = row_before.filter(|_| resume.is_some());
    let gemini_native = provider == Provider::Gemini && super::delegation::gemini_native(&state, resumed_row, &combo);
    super::delegation::prepare_orchestrator(&state, session_id.as_str(), PathBuf::from(&record.canonical_root), &combo, &mut launch, &mut config, gemini_native);
    let builtin_images = resolved.as_ref().is_some_and(|resources| resources.builtin_images);
    if let Some(resources) = resolved {
        config.builtin_web = resources.builtin_web;
        match thingmaker_supervisor::integrations::member_resources::apply_to_launch(resources, &mut launch) {
            Ok(files) => config.resource_files = files,
            Err(error) => {
                super::delegation::release(&state, session_id.as_str()).await;
                return Err(error);
            }
        }
    }
    config.launch = launch;
    #[cfg(windows)]
    if let Err(error) = super::local_mcp::prepare(&state, &mut config).await {
        super::delegation::release(&state, session_id.as_str()).await;
        return Err(error);
    }
    let web = super::web::prepare(&state, &mut config).await;
    super::local_images::prepare(&state, &mut config, builtin_images, true);

    let actor = match SessionActor::open(config).await {
        Ok(actor) => actor,
        Err(error) => {
            super::delegation::release(&state, session_id.as_str()).await;
            return Err(error);
        }
    };
    let snapshot = actor.snapshot().await?;
    let handle = actor.handle().clone();
    // Recorded after the attachment, not before it: the agent names its own
    // session and only says so in the `session/new` reply, so the id the
    // desktop reserved is not the id the transcript is under.
    let recorded_id = snapshot.agent_session_id.clone().unwrap_or_else(|| session_id.as_str().to_string());
    // A side chat is a fork like any other, nested under its session; it
    // also acts on that session's goal (below).
    let origin = match &request.mode {
        _ if request.side_of.is_some() => SessionOrigin::Fork,
        OpenRequestMode::Fork { .. } => SessionOrigin::Fork,
        _ => SessionOrigin::Desktop,
    };
    let desktop_session = state
        .with_storage(|storage| {
            if resume.is_none() && actor.current_native_id().is_some() {
                storage.session_create_native(&record.id, &recorded_id, origin, provider, &account_id, selection.as_ref())
            } else {
                let row = storage.session_upsert_with_resources(&record.id, &recorded_id, origin, provider, selection.as_ref())?;
                // A session from before provenance was kept learns its account
                // and folder the first time it is resumed.
                if resume.is_some() && provider != Provider::Local {
                    storage.session_adopt_native(&row.id, provider, &account_id, &record.canonical_root)?;
                }
                Ok(row)
            }
        })
        .map_err(storage_error);
    let desktop_session = match desktop_session {
        Ok(session) => session,
        Err(error) => {
            let _ = actor.stop().await;
            super::delegation::release(&state, session_id.as_str()).await;
            return Err(error);
        }
    };
    let local_setup = opened_model.as_ref().filter(|_| provider == Provider::Local)
        .map(|model| LocalSessionSetup { model: model.clone(), resources: selection });
    if let Some(setup) = &local_setup {
        state.with_storage(|s| s.setting_set("localSessionSetup", &desktop_session.id, setup)).map_err(storage_error)?;
    }
    if gemini_native {
        state.with_storage(|s| s.setting_set(super::delegation::GEMINI_NATIVE_KEY, &desktop_session.id, &true)).map_err(storage_error)?;
    }
    keep_pin(&state, &desktop_session.id, &handle.id, provider, pinned.as_ref())?;
    // A fork is listed under the session it was copied from.
    if request.side_of.is_none()
        && matches!(request.mode, OpenRequestMode::Fork { .. })
        && let Some(source) = recorded.as_ref().filter(|source| source.workspace_id == record.id)
    {
        let _ = state.with_storage(|storage| storage.session_set_parent(&desktop_session.id, Some(&source.id)));
    }
    // A side session hangs off its main session's row, which is how the
    // interface finds it again, and acts on that session's goal.
    if let Some(main) = &request.side_of {
        let main_agent = state.agent_session_id(main);
        if let Ok(Some(main_row)) = state.with_storage(|storage| storage.session_by_agent_id(&record.id, &main_agent)) {
            let _ = state.with_storage(|storage| storage.session_set_parent(&desktop_session.id, Some(&main_row.id)));
        }
        if let Some(engine) = state.engine.get() {
            engine.link_side(&handle.id, main);
        }
    }
    let _ = state.with_storage(|storage| storage.session_touch(&desktop_session.id));
    let _ = state.with_storage(|storage| storage.setting_set(super::delegation::COMBO_KEY, &super::delegation::session_scope(&desktop_session.id), &combo));
    super::delegation::watch_orchestrator(&state, &actor, thingmaker_supervisor::delegation::AccountKey::new(provider, account_id), opened_model.clone());
    super::forks::watch_nested(&state, &actor);
    super::web::attach(&state, &actor, web);
    state.insert_actor(handle.id.clone(), recorded_id.clone(), actor, PathBuf::from(&record.canonical_root));
    state.set_actor_model(&handle.id, opened_model.as_deref());
    // Baseline before agent work (REV-02). Captured off the command path so a
    // large tree never delays the attachment; failures are logged, not fatal.
    if matches!(request.mode, OpenRequestMode::New) {
        let workspace_id = record.id.clone();
        let agent_session_id = recorded_id.clone();
        let data_dir = state.data_dir.clone();
        let root = record.canonical_root.clone();
        let storage_handle = state.inner_arc();
        tauri::async_runtime::spawn_blocking(move || {
            let blobs = thingmaker_supervisor::review::BlobStore::new(data_dir.join("blobs"));
            match thingmaker_supervisor::review::capture_baseline(Path::new(&root), &blobs) {
                Ok(manifest) => {
                    let base_ref = if thingmaker_supervisor::review::is_git_repository(Path::new(&root)) {
                        thingmaker_supervisor::review::git_head(Path::new(&root)).ok()
                    } else {
                        None
                    };
                    let session = storage_handle.with_storage(|s| s.session_by_agent_id(&workspace_id, &agent_session_id)).ok().flatten();
                    let result = storage_handle.with_storage(|s| {
                        s.baseline_insert(&workspace_id, session.as_ref().map(|s| s.id.as_str()), "session_baseline", base_ref.as_deref(), &manifest)
                    });
                    if let Err(error) = result {
                        tracing::warn!(%error, "baseline insert failed");
                    }
                }
                Err(error) => tracing::warn!(?error, "baseline capture failed"),
            }
        });
    }
    Ok(OpenResponse {
        handle,
        desktop_session_id: desktop_session.id,
        local_setup,
        snapshot,
    })
}

pub(crate) fn actor_for(state: &AppState, handle: &SessionHandle) -> CommandResult<SessionActor> {
    let actor = state
        .actor(&handle.id)
        .ok_or_else(|| DesktopError::not_ready("session is not attached in this application"))?;
    if actor.handle().attachment_generation != handle.attachment_generation {
        return Err(DesktopError::conflict(
            "stale session handle: the attachment was restarted; refresh the snapshot",
        ));
    }
    Ok(actor)
}

/// Streams ordered event envelopes into a Tauri channel. The subscription
/// lives as long as the channel; dropping it never affects the actor.
#[tauri::command]
pub fn session_subscribe(
    handle: SessionHandle,
    on_event: Channel<Arc<EventEnvelope>>,
    state: State<'_, AppState>,
) -> CommandResult<()> {
    let actor = actor_for(&state, &handle)?;
    let mut subscription = actor.subscribe();
    tauri::async_runtime::spawn(async move {
        while let Some(event) = subscription.recv().await {
            if on_event.send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn session_snapshot(handle: SessionHandle, state: State<'_, AppState>) -> CommandResult<Snapshot> {
    let actor = actor_for(&state, &handle)?;
    actor.snapshot().await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitRequest {
    pub handle: SessionHandle,
    /// Client-generated UUID used for durable intent and double-submit
    /// protection.
    pub request_id: String,
    pub text: String,
    /// Snapshotted media ids (UX-06); gated by negotiated capabilities.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    /// File mentions with an explicit delivery mode (UX-07).
    #[serde(default)]
    pub mentions: Vec<thingmaker_supervisor::attachments::Mention>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitResponse {
    pub request_id: String,
    pub outcome: SubmissionOutcome,
}

#[tauri::command]
pub async fn session_submit(request: SubmitRequest, state: State<'_, AppState>) -> CommandResult<SubmitResponse> {
    let started = std::time::Instant::now();
    if request.text.trim().is_empty() && request.attachment_ids.is_empty() && request.mentions.is_empty() {
        return Err(DesktopError::io("prompt is empty"));
    }
    if request.request_id.len() > 128 || request.request_id.is_empty() {
        return Err(DesktopError::io("invalid request id"));
    }
    let actor = actor_for(&state, &request.handle)?;
    super::delegation::note_person(&state, &request.handle.id);
    let root = state
        .actor_entries()
        .into_iter()
        .find(|(id, _)| *id == request.handle.id)
        .map(|(_, root)| root)
        .ok_or_else(|| DesktopError::not_ready("session root unknown"))?;
    // The row is under the id the *agent* knows, which for a new session is
    // not the handle. Looking it up by the handle failed every prompt to a
    // Claude session with "session record missing".
    let agent_session_id = state.agent_session_id(&request.handle.id);
    let desktop_session_id = state
        .with_storage(|storage| -> Result<Option<String>, thingmaker_supervisor::storage::StorageError> {
            let Some(workspace) = storage.workspace_by_root(&root.to_string_lossy())? else { return Ok(None) };
            Ok(storage.session_by_agent_id(&workspace.id, &agent_session_id)?.map(|session| session.id))
        })
        .map_err(storage_error)?
        .ok_or_else(|| DesktopError::not_ready("session record missing"))?;

    let mut blocks = prompt_blocks(&state, &actor, &root, &request.text, &request.attachment_ids, &request.mentions).await?;
    side_notes_first(&state, &request.handle.id, &mut blocks);
    super::forks::reports_first(&state, &request.handle.id, &mut blocks);
    let payload = serde_json::to_vec(&blocks).unwrap_or_default();
    let hash = content_hash(&payload);
    let payload_dir = state.data_dir.join("outbox");
    let payload_ref = format!("outbox/{}.json", request.request_id);
    std::fs::create_dir_all(&payload_dir).map_err(|e| DesktopError::io(e.to_string()))?;
    std::fs::write(payload_dir.join(format!("{}.json", request.request_id)), &payload)
        .map_err(|e| DesktopError::io(e.to_string()))?;

    let generation = DecimalId(request.handle.attachment_generation.0);
    let inserted = state.with_storage(|storage| {
        storage.outbox_insert(&request.request_id, &desktop_session_id, &hash, &payload_ref, generation)
    });
    if let Err(error) = inserted {
        // A duplicate request id means the same click was delivered twice.
        if matches!(error, thingmaker_supervisor::storage::StorageError::Sqlite(_)) {
            return Err(DesktopError::conflict(
                "this submission was already sent; check its state instead of sending again",
            ));
        }
        return Err(storage_error(error));
    }
    let _ = state.with_storage(|storage| storage.outbox_transition(&request.request_id, SubmissionState::Writing, None));
    tracing::info!(request_id = %request.request_id, preparation_ms = started.elapsed().as_millis() as u64, "submission prepared");
    let outcome = actor.submit(request.request_id.clone(), blocks).await?;
    tracing::info!(request_id = %request.request_id, elapsed_ms = started.elapsed().as_millis() as u64, "submission completed");
    let (target_state, message) = match &outcome {
        SubmissionOutcome::Accepted => (SubmissionState::Accepted, None),
        SubmissionOutcome::Rejected { error } => (SubmissionState::Rejected, Some(error.message.clone())),
        SubmissionOutcome::OutcomeUnknown { error } => (SubmissionState::OutcomeUnknown, Some(error.message.clone())),
    };
    let _ = state.with_storage(|storage| {
        storage.outbox_transition(&request.request_id, target_state, message.as_deref())
    });
    Ok(SubmitResponse {
        request_id: request.request_id,
        outcome,
    })
}

/// What a side session changed while this session had no turn to be told in,
/// put in front of the prompt that gives it one.
fn side_notes_first(state: &AppState, handle: &str, blocks: &mut Vec<serde_json::Value>) {
    let Some(engine) = state.engine.get() else { return };
    let notes = engine.take_main_notes(handle);
    if notes.is_empty() {
        return;
    }
    let mut first: Vec<serde_json::Value> = notes.into_iter().map(|note| json!({ "type": "text", "text": note })).collect();
    first.append(blocks);
    *blocks = first;
}

/// The ACP blocks of a prompt, in order: mentions (references or copied
/// content), then the typed text, then media. Media is validated against the
/// negotiated prompt capabilities before anything is recorded or queued.
async fn prompt_blocks(
    state: &AppState,
    actor: &SessionActor,
    root: &Path,
    text: &str,
    attachment_ids: &[String],
    mentions: &[thingmaker_supervisor::attachments::Mention],
) -> CommandResult<Vec<serde_json::Value>> {
    let mut blocks = Vec::new();
    for mention in mentions {
        blocks.push(thingmaker_supervisor::attachments::mention_block(root, mention)?);
    }
    if !text.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }
    if !attachment_ids.is_empty() {
        if attachment_ids.len() > thingmaker_supervisor::attachments::MAX_ATTACHMENTS {
            return Err(DesktopError::limit_exceeded("at most 8 attachments per prompt"));
        }
        let capabilities = actor.snapshot().await?.capabilities;
        let (prompt_image, prompt_audio) = capabilities
            .as_ref()
            .map(|c| (c.prompt_image, c.prompt_audio))
            .unwrap_or((false, false));
        let store = thingmaker_supervisor::attachments::AttachmentStore::new(&state.data_dir);
        let mut snapshots = Vec::new();
        let mut contents = Vec::new();
        for id in attachment_ids {
            let (snapshot, bytes) = store.load(id)?;
            contents.push(bytes);
            snapshots.push(snapshot);
        }
        thingmaker_supervisor::attachments::check_envelope(&snapshots)?;
        for (snapshot, bytes) in snapshots.iter().zip(&contents) {
            blocks.push(thingmaker_supervisor::attachments::media_block(snapshot, bytes, prompt_image, prompt_audio)?);
        }
    }
    Ok(blocks)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueRequest {
    pub handle: SessionHandle,
    /// Client-generated id the queued prompt is known by, and the request id
    /// it is submitted under when its turn comes.
    pub request_id: String,
    pub text: String,
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    #[serde(default)]
    pub mentions: Vec<thingmaker_supervisor::attachments::Mention>,
    /// The composer state to hand back if the prompt is taken out to edit
    /// (attachment snapshots, mentions). Opaque here; bounded.
    #[serde(default)]
    pub restore: serde_json::Value,
}

/// Holds a prompt for after the running turn (or sends it now, when nothing
/// is running). The prompt is checked and built here, exactly as a submit
/// would build it, so what was queued is what goes.
#[tauri::command]
pub async fn session_enqueue(request: EnqueueRequest, state: State<'_, AppState>) -> CommandResult<EnqueueOutcome> {
    let started = std::time::Instant::now();
    if request.text.trim().is_empty() && request.attachment_ids.is_empty() && request.mentions.is_empty() {
        return Err(DesktopError::io("prompt is empty"));
    }
    if request.request_id.len() > 128 || request.request_id.is_empty() {
        return Err(DesktopError::io("invalid request id"));
    }
    if serde_json::to_vec(&request.restore).map(|bytes| bytes.len()).unwrap_or(usize::MAX) > QUEUE_RESTORE_LIMIT_BYTES {
        return Err(DesktopError::io("the queued prompt's composer state is too large"));
    }
    let actor = actor_for(&state, &request.handle)?;
    super::delegation::note_person(&state, &request.handle.id);
    let root = state
        .actor_entries()
        .into_iter()
        .find(|(id, _)| *id == request.handle.id)
        .map(|(_, root)| root)
        .ok_or_else(|| DesktopError::not_ready("session root unknown"))?;
    let mut blocks = prompt_blocks(&state, &actor, &root, &request.text, &request.attachment_ids, &request.mentions).await?;
    side_notes_first(&state, &request.handle.id, &mut blocks);
    super::forks::reports_first(&state, &request.handle.id, &mut blocks);
    tracing::info!(request_id = %request.request_id, preparation_ms = started.elapsed().as_millis() as u64, "queued submission prepared");
    actor
        .enqueue(QueuedPrompt { id: request.request_id, text: request.text, blocks, restore: request.restore })
        .await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueRequest {
    pub handle: SessionHandle,
    pub op: QueueOp,
}

/// Reorders, takes out, sends now, resumes or clears a session's queue.
#[tauri::command]
pub async fn session_queue(request: QueueRequest, state: State<'_, AppState>) -> CommandResult<QueueReply> {
    let actor = actor_for(&state, &request.handle)?;
    actor.queue(request.op).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteerRequest {
    pub handle: SessionHandle,
    pub text: String,
}

#[tauri::command]
pub async fn session_steer(request: SteerRequest, state: State<'_, AppState>) -> CommandResult<SteerOutcome> {
    if request.text.trim().is_empty() {
        return Err(DesktopError::io("steer text is empty"));
    }
    let actor = actor_for(&state, &request.handle)?;
    super::delegation::note_person(&state, &request.handle.id);
    actor.steer_text(&request.text).await
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetConfigRequest {
    pub handle: SessionHandle,
    pub config_id: String,
    pub value: serde_json::Value,
}

/// Live configuration change through the agent's own
/// `session/set_config_option` (P08). The agent validates the value; the
/// desktop never hardcodes model ids. The result echoes the agent's updated
/// option list.
#[tauri::command]
pub async fn session_set_config_option(request: SetConfigRequest, state: State<'_, AppState>) -> CommandResult<serde_json::Value> {
    if request.config_id.is_empty() || request.config_id.len() > 128 {
        return Err(DesktopError::io("invalid config id"));
    }
    if let Some(text) = request.value.as_str()
        && text.len() > 512
    {
        return Err(DesktopError::io("config value too long"));
    }
    let actor = actor_for(&state, &request.handle)?;
    actor.set_config_option(request.config_id, request.value).await
}

#[tauri::command]
pub async fn session_cancel(handle: SessionHandle, state: State<'_, AppState>) -> CommandResult<()> {
    let actor = actor_for(&state, &handle)?;
    actor.cancel().await
}

#[tauri::command]
pub async fn session_stop(
    handle: SessionHandle,
    state: State<'_, AppState>,
) -> CommandResult<thingmaker_supervisor::transport::ExitInfo> {
    let actor = actor_for(&state, &handle)?;
    // Its workers go with it. Its side chats are nested sessions of their
    // own and carry on; they only stop acting on its goal.
    super::delegation::release(&state, &handle.id).await;
    if let Some(engine) = state.engine.get() {
        engine.unlink_side(&handle.id);
        for side in engine.sides_of(&handle.id) {
            engine.unlink_side(&side);
        }
    }
    let exit = actor.stop().await;
    state.remove_actor(&handle.id);
    exit
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveRequest {
    pub workspace_id: String,
    pub agent_session_id: String,
    #[serde(default)]
    pub provider: Option<Provider>,
    pub archived: bool,
    /// The conversation that takes over from this one: its unfinished team
    /// jobs go with it.
    #[serde(default)]
    pub continued_as: Option<String>,
}

/// Desktop-side hide/unhide of a durable session (spec 15.1). This is an index
/// flag only: the agent's transcript is never deleted or modified (ADR-06).
#[tauri::command]
pub fn session_archive(request: ArchiveRequest, state: State<'_, AppState>) -> CommandResult<()> {
    let record = state
        .with_storage(|storage| storage.session_upsert(&request.workspace_id, &request.agent_session_id, SessionOrigin::Unknown, request.provider.unwrap_or_default()))
        .map_err(storage_error)?;
    if let Some(next) = &request.continued_as
        && let Some(next) = state.with_storage(|storage| storage.session_by_agent_id(&request.workspace_id, next)).map_err(storage_error)?
    {
        state.open_jobs.move_row(&state, &record.id, &next.id);
    }
    let target = if request.archived { ArchiveState::Archived } else { ArchiveState::Active };
    state.with_storage(|storage| storage.session_set_archive(&record.id, target)).map_err(storage_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinRequest {
    pub workspace_id: String,
    pub agent_session_id: String,
    #[serde(default)]
    pub provider: Option<Provider>,
    pub pinned: bool,
}

/// Desktop-side pin of a durable session so it sorts above the rest. Like the
/// archive flag this is an index decision only: the agent's transcript is
/// never touched (ADR-06).
#[tauri::command]
pub fn session_pin(request: PinRequest, state: State<'_, AppState>) -> CommandResult<()> {
    let record = state
        .with_storage(|storage| storage.session_upsert(&request.workspace_id, &request.agent_session_id, SessionOrigin::Unknown, request.provider.unwrap_or_default()))
        .map_err(storage_error)?;
    state.with_storage(|storage| storage.session_set_pinned(&record.id, request.pinned)).map_err(storage_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameRequest {
    pub workspace_id: String,
    pub agent_session_id: String,
    #[serde(default)]
    pub provider: Option<Provider>,
    /// `None` or blank clears the overlay and restores the derived title.
    pub title: Option<String>,
}

/// Desktop-side display name for a durable session. An overlay in the desktop
/// index: the agent's transcript and session store are untouched (ADR-06).
#[tauri::command]
pub fn session_rename(request: RenameRequest, state: State<'_, AppState>) -> CommandResult<()> {
    let record = state
        .with_storage(|storage| storage.session_upsert(&request.workspace_id, &request.agent_session_id, SessionOrigin::Unknown, request.provider.unwrap_or_default()))
        .map_err(storage_error)?;
    state
        .with_storage(|storage| storage.session_set_title_overlay(&record.id, request.title.as_deref()))
        .map_err(storage_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestRequest {
    pub workspace_id: String,
    pub agent_session_id: String,
    /// The session to list it under; `None` moves it out to the top level.
    pub parent_agent_session_id: Option<String>,
}

/// Files a session under another as a nested fork, or moves it out to stand
/// on its own. Only the desktop index changes.
#[tauri::command]
pub fn session_nest(request: NestRequest, state: State<'_, AppState>) -> CommandResult<()> {
    let row = state
        .with_storage(|storage| storage.session_by_agent_id(&request.workspace_id, &request.agent_session_id))
        .map_err(storage_error)?
        .ok_or_else(|| DesktopError::not_ready("that session is not in this workspace's list"))?;
    let parent = match &request.parent_agent_session_id {
        Some(parent) => Some(
            state
                .with_storage(|storage| storage.session_by_agent_id(&request.workspace_id, parent))
                .map_err(storage_error)?
                .ok_or_else(|| DesktopError::not_ready("the session to nest it under is not in this workspace's list"))?
                .id,
        ),
        None => None,
    };
    if parent.as_deref() == Some(row.id.as_str()) {
        return Err(DesktopError::conflict("A session cannot be nested under itself."));
    }
    state.with_storage(|storage| {
        if parent.is_some() {
            storage.session_mark_fork(&row.id)?;
        }
        storage.session_set_parent(&row.id, parent.as_deref())
    })
    .map_err(storage_error)
}

/// Desktop records for a workspace's sessions (archive flags, origin, the
/// titles they keep). A session listed without a kept title is given its
/// provider's title here, once (`titles::backfill`).
#[tauri::command]
pub async fn session_records(workspace_id: String, state: State<'_, AppState>) -> CommandResult<Vec<SessionRecord>> {
    let mut records = load_session_records(&state, &workspace_id)?;
    let untitled = records.iter().any(|record| record.title_overlay.is_none() && record.auto_title.is_none());
    let root = state.with_storage(|storage| storage.workspace_get(&workspace_id)).ok().flatten().map(|workspace| PathBuf::from(workspace.canonical_root));
    if let (true, Some(home), Some(root)) = (untitled, state.home.clone(), root) {
        let storage = Arc::clone(&state.storage);
        records = tauri::async_runtime::spawn_blocking(move || {
            crate::titles::backfill(&storage, &home, &root, &mut records);
            records
        })
        .await
        .map_err(|error| DesktopError::io(error.to_string()))?;
    }
    Ok(records)
}

/// A workspace's records, with any session marked unavailable brought back
/// when its transcript is there again: a failed lookup can be temporary (or
/// an older path bug), and an existing transcript must not stay hidden.
fn load_session_records(state: &AppState, workspace_id: &str) -> CommandResult<Vec<SessionRecord>> {
    let mut records = state.with_storage(|storage| storage.session_list(workspace_id)).map_err(storage_error)?;
    let workspace = state.with_storage(|storage| storage.workspace_get(workspace_id)).map_err(storage_error)?;
    if let Some(workspace) = workspace
        && state.home.is_some()
    {
        for record in &mut records {
            if record.archive_state == ArchiveState::Unavailable && transcript_exists(state, record.provider, Path::new(&workspace.canonical_root), &record.agent_session_id) {
                state.with_storage(|storage| storage.session_set_archive(&record.id, ArchiveState::Active)).map_err(storage_error)?;
                record.archive_state = ArchiveState::Active;
            }
        }
    }
    Ok(records)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenSessionEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    local_setup: Option<LocalSessionSetup>,
    pub handle: SessionHandle,
    pub workspace_id: Option<String>,
    pub root: String,
    /// The id the agent knows the session by, so a resume of a session that
    /// is already running (a worker, say) attaches to it instead.
    pub agent_session_id: String,
    /// The main session's handle, for a side session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side_of: Option<String>,
}

/// Live attachments with their workspace, for renderer rehydration (REC-04).
#[tauri::command]
pub fn session_list_open(state: State<'_, AppState>) -> Vec<OpenSessionEntry> {
    state
        .actor_entries()
        .into_iter()
        .filter_map(|(id, root)| {
            let actor = state.actor(&id)?;
            let workspace_id = state
                .with_storage(|s| s.workspace_by_root(&root.to_string_lossy()))
                .ok()
                .flatten()
                .map(|w| w.id);
            let side_of = state.engine.get().and_then(|engine| engine.side_main(&id));
            let agent_session_id = state.agent_session_id(&id);
            let local_setup = workspace_id.as_deref().and_then(|workspace| state.with_storage(|s| {
                let Some(record) = s.session_by_agent_id(workspace, &agent_session_id)? else { return Ok(None) };
                if record.provider == Provider::Local { s.setting_get("localSessionSetup", &record.id) } else { Ok(None) }
            }).ok().flatten());
            Some(OpenSessionEntry { handle: actor.handle().clone(), workspace_id, root: root.to_string_lossy().into_owned(), agent_session_id, side_of, local_setup })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundOutputRequest {
    pub handle: SessionHandle,
    pub task_id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundOutput {
    /// The end of the output, from a line start.
    pub text: String,
    /// The whole file's length, so the interface can say what it left out.
    pub bytes: u64,
}

/// Stops a task belonging to this attached session, without cancelling its turn.
#[tauri::command]
pub async fn session_background_stop(request: BackgroundOutputRequest, state: State<'_, AppState>) -> CommandResult<()> {
    actor_for(&state, &request.handle)?.stop_background(request.task_id).await
}

/// The output so far of a command the agent left running in the background.
/// Only the file the task's own tool result named is read, and only when it
/// is one of Claude Code's task output files.
#[tauri::command]
pub async fn session_background_output(request: BackgroundOutputRequest, state: State<'_, AppState>) -> CommandResult<BackgroundOutput> {
    let actor = actor_for(&state, &request.handle)?;
    let tasks = actor.background_tasks().await?;
    let task = tasks.iter().find(|task| task.task_id == request.task_id).ok_or_else(|| DesktopError::not_ready("no such background task in this session"))?;
    let path = PathBuf::from(task.output_path.as_deref().ok_or_else(|| DesktopError::not_ready("this task has not named its output file yet"))?);
    if !thingmaker_supervisor::supervisor::background::is_task_output(&path) {
        return Err(DesktopError::io("that is not a background task's output file"));
    }
    let (bytes, text) = tauri::async_runtime::spawn_blocking(move || thingmaker_supervisor::supervisor::background::read_tail(&path, 64 * 1024))
        .await
        .map_err(|error| DesktopError::io(error.to_string()))?
        .map_err(|error| DesktopError::not_ready(format!("the output file could not be read: {error}")))?;
    Ok(BackgroundOutput { text, bytes })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryRequest {
    pub handle: SessionHandle,
    pub after: DecimalId,
    pub limit: usize,
}

/// Retained events after a sequence, for replay after resume, lag or restart.
#[tauri::command]
pub async fn session_history(request: HistoryRequest, state: State<'_, AppState>) -> CommandResult<Vec<Arc<EventEnvelope>>> {
    let actor = actor_for(&state, &request.handle)?;
    actor.history(request.after.0, request.limit.clamp(1, 20_000)).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxEntry {
    pub record: thingmaker_supervisor::storage::outbox::OutboxRecord,
    pub agent_session_id: Option<String>,
    /// Text of the prompt as stored; shown so the user can decide.
    pub text: Option<String>,
}

/// Submissions whose acceptance is unknown or that were interrupted before
/// acceptance (REC-01). Shown for explicit review; never resent automatically.
#[tauri::command]
pub fn outbox_list(workspace_id: String, state: State<'_, AppState>) -> CommandResult<Vec<OutboxEntry>> {
    let records = state.with_storage(|s| s.outbox_uncertain_for_workspace(&workspace_id)).map_err(storage_error)?;
    let sessions = state.with_storage(|s| s.session_list(&workspace_id)).map_err(storage_error)?;
    Ok(records
        .into_iter()
        .map(|record| {
            let agent_session_id = sessions.iter().find(|s| s.id == record.session_id).map(|s| s.agent_session_id.clone());
            let text = std::fs::read(state.data_dir.join(&record.payload_ref))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|blocks| {
                    blocks.as_array().and_then(|items| items.iter().find_map(|b| b.get("text").and_then(|t| t.as_str()).map(str::to_string)))
                });
            OutboxEntry { record, agent_session_id, text }
        })
        .collect())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxResolveRequest {
    pub request_id: String,
    /// Recorded reason, e.g. "discarded by user" or "resent as <id>".
    pub reason: String,
}

/// Closes an uncertain entry as rejected with the user's decision recorded.
#[tauri::command]
pub fn outbox_resolve(request: OutboxResolveRequest, state: State<'_, AppState>) -> CommandResult<()> {
    let current = state
        .with_storage(|s| s.outbox_get(&request.request_id))
        .map_err(storage_error)?
        .ok_or_else(|| DesktopError::not_ready("outbox entry not found"))?;
    let path = if current.state == SubmissionState::Writing {
        // A crash between writing and acceptance: mark unknown first so the
        // legal transition chain is preserved in the record.
        state.with_storage(|s| s.outbox_transition(&request.request_id, SubmissionState::OutcomeUnknown, Some("interrupted before acceptance")))
    } else {
        Ok(current)
    };
    path.map_err(storage_error)?;
    state
        .with_storage(|s| s.outbox_transition(&request.request_id, SubmissionState::Rejected, Some(&request.reason)))
        .map(|_| ())
        .map_err(storage_error)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageRequest {
    pub workspace_id: String,
    pub agent_session_id: String,
}

/// Per-call token counts aggregated from the agent's own canonical transcript
/// (CTX-03, docs/plans/odyssey-second-orchestrator.md §2.6). Read-only: the
/// desktop never writes the transcript.
///
/// Each provider keeps one, in its own place and shape, and each is reduced to
/// the same totals here so that everything downstream — the budget a goal is
/// charged against, the check that a prompt was actually answered, the spend
/// samples — needs to know nothing about which agent ran.
#[tauri::command]
pub fn session_token_usage(request: TokenUsageRequest, state: State<'_, AppState>) -> CommandResult<TranscriptUsage> {
    let id = SessionId::new(&request.agent_session_id).map_err(|_| DesktopError::io("invalid session id"))?;
    let record = state
        .with_storage(|s| s.workspace_get(&request.workspace_id))
        .map_err(storage_error)?
        .ok_or_else(|| DesktopError::not_ready("workspace not found"))?;
    let home = state.home.clone().ok_or_else(|| DesktopError::not_ready("HOME is not set"))?;
    let root = std::path::Path::new(&record.canonical_root);
    let provider = state
        .with_storage(|s| s.session_by_agent_id(&record.id, id.as_str()))
        .map_err(storage_error)?
        .map(|session| session.provider)
        .unwrap_or_default();
    match provider {
        Provider::Claude => {
            use thingmaker_supervisor::agents::claude::transcript_usage;
            transcript_usage::read_transcript_usage(&transcript_usage::transcript_path(&home, root, id.as_str()))
        }
        Provider::Codex => {
            use thingmaker_supervisor::agents::codex::transcript_usage;
            let codex_home = std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".codex"));
            let path = transcript_usage::find_rollout(&codex_home, id.as_str())
                .ok_or_else(|| DesktopError::not_ready("Codex has not written this thread's transcript yet"))?;
            transcript_usage::read_transcript_usage(&path)
        }
        // `agy` keeps its conversation in its own database; usage arrives on
        // the session's stream instead.
        Provider::Gemini => Err(DesktopError::unsupported("Antigravity reports token usage on the session's stream, not in a transcript the desktop reads")),
        // Free, so there is nothing to count against; each reply carries its
        // own totals.
        Provider::Local => Err(DesktopError::unsupported("Local Models are free; their usage is not tracked")),
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn two_claude_accounts_get_independent_launch_profiles() {
        use thingmaker_supervisor::{agents::accounts, storage::settings::GLOBAL_SCOPE};
        let temp = tempfile::tempdir().unwrap();
        let mut state = AppState::initialize(&temp.path().join("data"), None).unwrap();
        state.home = Some(temp.path().join("home"));
        let list = ["lead", "worker"].map(|id| accounts::Account { id: id.into(), provider: Provider::Claude, label: id.into() });
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, GLOBAL_SCOPE, &list)).unwrap();
        let adapter = temp.path().join("adapter.js");
        std::fs::write(&adapter, "").unwrap();
        let location = crate::state::ProviderLocation { program: temp.path().join("node"), script: Some(adapter) };
        state.with_storage(|s| s.setting_set(crate::state::PROVIDER_LOCATION_KEY, "provider:claude", &location)).unwrap();
        let record = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let profiles = ["lead", "worker"].map(|id| {
            let (_, launch) = build_launch_for_account(&state, &record, Provider::Claude, None, None, None, SessionId::reserve(), id).unwrap();
            let AgentLaunch::Claude(options) = launch else { panic!("wrong provider") };
            options.config_dir.unwrap()
        });
        assert_eq!(profiles, ["lead", "worker"].map(|id| accounts::account_folder(&state.data_dir, Provider::Claude, id)));
        assert_eq!(state.active_account(Provider::Claude), accounts::DEFAULT_ACCOUNT);
    }

    #[test]
    fn explicit_session_account_routes_profile_without_changing_active_account() {
        use thingmaker_supervisor::{agents::accounts, storage::settings::GLOBAL_SCOPE};
        let temp = tempfile::tempdir().unwrap();
        let mut state = AppState::initialize(&temp.path().join("data"), None).unwrap();
        state.home = Some(temp.path().join("home"));
        let accounts = ["work", "personal"].map(|id| accounts::Account { id: id.into(), provider: Provider::Gemini, label: id.into() });
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, GLOBAL_SCOPE, &accounts)).unwrap();
        state.with_storage(|s| s.setting_set(accounts::ACTIVE_ACCOUNT_SETTING, "gemini", &"personal")).unwrap();
        // Build only: the fake executable and private tokens are never used.
        let location = crate::state::ProviderLocation { program: temp.path().join("unused-agy"), script: None };
        state.with_storage(|s| s.setting_set(crate::state::PROVIDER_LOCATION_KEY, "provider:gemini", &location)).unwrap();
        for id in ["work", "personal"] {
            let home = state.try_account_folder(Provider::Gemini, Some(id)).unwrap().unwrap();
            std::fs::write(thingmaker_supervisor::agents::gemini::launch::token_path(&home), "test-only-token").unwrap();
        }
        let record = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let (_, launch) = build_launch_for_account(&state, &record, Provider::Gemini, None, None, None, SessionId::reserve(), "work").unwrap();
        let AgentLaunch::Gemini(options) = launch else { panic!("wrong provider") };
        assert_eq!(options.account_home, Some(accounts::account_folder(&state.data_dir, Provider::Gemini, "work")));
        assert_eq!(state.active_account(Provider::Gemini), "personal");

        let pinned = state.session_account_id(Provider::Gemini, None).unwrap();
        state.with_storage(|s| s.setting_set(accounts::ACTIVE_ACCOUNT_SETTING, "gemini", &"default")).unwrap();
        let (_, launch) = build_launch_for_account(&state, &record, Provider::Gemini, None, None, None, SessionId::reserve(), &pinned).unwrap();
        let AgentLaunch::Gemini(options) = launch else { panic!("wrong provider") };
        assert_eq!(options.account_home, Some(accounts::account_folder(&state.data_dir, Provider::Gemini, "personal")));
        assert_eq!(state.active_account(Provider::Gemini), "default");
        let (_, launch) = build_launch(&state, &record, Provider::Gemini, None, None, None, SessionId::reserve()).unwrap();
        let AgentLaunch::Gemini(options) = launch else { panic!("wrong provider") };
        assert!(options.account_home.is_none());
    }

    #[test]
    fn a_pinned_account_is_kept_with_the_session_and_used_again_after_a_restart() {
        use thingmaker_supervisor::{agents::accounts, storage::settings::GLOBAL_SCOPE};
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let open = || {
            let mut state = AppState::initialize(&data, None).unwrap();
            state.home = Some(temp.path().join("home"));
            state
        };
        let state = open();
        let list = ["work", "spare"].map(|id| accounts::Account { id: id.into(), provider: Provider::Codex, label: id.into() });
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, GLOBAL_SCOPE, &list)).unwrap();
        let location = crate::state::ProviderLocation { program: temp.path().join("unused-codex"), script: None };
        state.with_storage(|s| s.setting_set(crate::state::PROVIDER_LOCATION_KEY, "provider:codex", &location)).unwrap();
        let record = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let row = state.with_storage(|s| s.session_upsert(&record.id, "thread", SessionOrigin::Desktop, Provider::Codex)).unwrap();
        let other = state.with_storage(|s| s.session_upsert(&record.id, "unpinned", SessionOrigin::Desktop, Provider::Codex)).unwrap();

        // Opened on an account the person chose, while "default" stays active.
        let pinned = pinned_account(&state, Provider::Codex, Some("work"), false, None).unwrap();
        assert_eq!(pinned.as_ref().map(AccountPin::id), Some("work"));
        keep_pin(&state, &row.id, "handle", Provider::Codex, pinned.as_ref()).unwrap();
        assert_eq!(state.pinned_account("handle"), Some((Provider::Codex, "work".into())));
        assert_eq!(state.active_account(Provider::Codex), "default");
        state.remove_actor("handle");
        assert!(state.pinned_account("handle").is_none());
        drop(state);

        // The application restarts; the session is reopened with no account named.
        let state = open();
        let pinned = pinned_account(&state, Provider::Codex, None, false, Some(&row)).unwrap();
        assert_eq!(pinned.as_ref().map(AccountPin::id), Some("work"));
        let (_, launch) = build_launch_for_account(&state, &record, Provider::Codex, None, None, Some("thread".into()), SessionId::reserve(), pinned.as_ref().map(AccountPin::id).unwrap()).unwrap();
        let AgentLaunch::Codex(options) = launch else { panic!("wrong provider") };
        assert_eq!(options.codex_home, Some(accounts::account_folder(&state.data_dir, Provider::Codex, "work")));
        // A session nobody pinned follows the active account, as before.
        assert!(pinned_account(&state, Provider::Codex, None, false, Some(&other)).unwrap().is_none());
        let fixed = pinned_account(&state, Provider::Codex, Some("default"), true, None).unwrap();
        assert!(matches!(fixed.as_ref(), Some(AccountPin::Fixed { id }) if id == "default"));
        keep_pin(&state, &other.id, "fixed-handle", Provider::Codex, fixed.as_ref()).unwrap();
        state.with_storage(|s| s.setting_set(accounts::ACTIVE_ACCOUNT_SETTING, "codex", &"work")).unwrap();
        assert_eq!(pinned_account(&state, Provider::Codex, None, false, Some(&other)).unwrap().as_ref().map(AccountPin::id), Some("default"));
        state.with_storage(|s| s.setting_delete(accounts::ACTIVE_ACCOUNT_SETTING, "codex")).unwrap();
        store_fixed_account(&state, &other.id, "spare").unwrap();

        // Moving it to another account by hand pins it there instead.
        let moved = pinned_account(&state, Provider::Codex, Some("spare"), false, Some(&row)).unwrap();
        keep_pin(&state, &row.id, "handle", Provider::Codex, moved.as_ref()).unwrap();
        assert_eq!(pinned_account(&state, Provider::Codex, None, false, Some(&row)).unwrap().as_ref().map(AccountPin::id), Some("spare"));
        // Moving it to the active account is no pin at all: it follows that one again.
        let followed = pinned_account(&state, Provider::Codex, Some("default"), false, Some(&row)).unwrap();
        assert!(followed.is_none());
        keep_pin(&state, &row.id, "handle", Provider::Codex, followed.as_ref()).unwrap();
        assert!(pinned_account(&state, Provider::Codex, None, false, Some(&row)).unwrap().is_none());
        keep_pin(&state, &row.id, "handle", Provider::Codex, Some(&AccountPin::Legacy("spare".into()))).unwrap();
        // An account named but not this provider's is refused, not replaced.
        assert!(pinned_account(&state, Provider::Codex, Some("missing"), false, Some(&row)).is_err());

        // Once the pinned account is removed the session follows the active
        // one again, and the stale pin is forgotten on that opening.
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, GLOBAL_SCOPE, &list[..1].to_vec())).unwrap();
        assert!(pinned_account(&state, Provider::Codex, None, false, Some(&other)).is_err());
        let pinned = pinned_account(&state, Provider::Codex, None, false, Some(&row)).unwrap();
        assert!(pinned.is_none());
        keep_pin(&state, &row.id, "handle", Provider::Codex, pinned.as_ref()).unwrap();
        assert!(state.with_storage(|s| s.setting_get::<String>(SESSION_ACCOUNT, &row.id)).unwrap().is_none());
    }

    #[test]
    fn explicit_session_account_rejects_invalid_removed_and_wrong_provider_ids() {
        use thingmaker_supervisor::{agents::accounts, storage::settings::GLOBAL_SCOPE};
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::initialize(temp.path(), None).unwrap();
        let account = accounts::Account { id: "codex-only".into(), provider: Provider::Codex, label: "Codex".into() };
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, GLOBAL_SCOPE, &[account])).unwrap();
        let record = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        for id in ["", "../default", "removed", "codex-only"] {
            assert!(build_launch_for_account(&state, &record, Provider::Gemini, None, None, None, SessionId::reserve(), id).is_err());
            assert_eq!(state.active_account(Provider::Gemini), "default");
        }
        assert!(state.try_account_folder(Provider::Local, Some("codex-only")).is_err());
        let request: OpenRequest = serde_json::from_value(json!({"workspaceId":"w", "mode":{"mode":"new"}, "accountId":"codex-only"})).unwrap();
        assert_eq!(request.account_id.as_deref(), Some("codex-only"));
    }

    #[tokio::test]
    #[ignore = "requires a Mac, Codex CLI and an installed tool-capable THINGMAKER_LOCAL_TEST_MODEL"]
    async fn local_codex_executes_a_shell_command_under_the_macos_sandbox() {
        use thingmaker_supervisor::{acp::SessionUpdate, supervisor::{SessionEvent, TurnEffect}};
        assert!(cfg!(target_os = "macos"), "run this check on macOS");
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let marker = uuid::Uuid::new_v4().to_string();
        std::fs::write(workspace.join("probe.txt"), &marker).unwrap();
        let state = AppState::initialize(&root.join("data"), None).unwrap();
        let path = workspace.to_str().unwrap();
        let record = state.with_storage(|s| {
            let row = s.workspace_upsert(path, path, "probe")?;
            s.workspace_set_trust(&row.id, TrustState::TrustedLocal, None)
        }).unwrap();
        let model = std::env::var("THINGMAKER_LOCAL_TEST_MODEL").expect("name of an installed Ollama model");
        let (target, launch) = build_launch(&state, &record, Provider::Local, Some(format!("@agent/@codex/{model}")), None, None, SessionId::reserve()).unwrap();
        let program = program_of(&target, &launch);
        let mut config = SessionActorConfig::new(target, launch);
        config.environment = launch_environment(&state).with_program_dir(&program);
        let actor = SessionActor::open(config).await.unwrap();
        let mut events = actor.subscribe();
        actor.submit_text("shell-probe", "Run /bin/cat probe.txt using the shell tool and report its output.").await.unwrap();
        let observed = tokio::time::timeout(std::time::Duration::from_secs(180), async {
            while let Some(event) = events.recv().await {
                match &event.payload {
                    SessionEvent::Update(SessionUpdate::ToolCall(patch) | SessionUpdate::ToolCallUpdate(patch)) => {
                        if patch.raw_output.as_ref().is_some_and(|out| out["exitCode"] == 0 && out["output"].as_str().is_some_and(|s| s.contains(&marker))) {
                            return true;
                        }
                    }
                    SessionEvent::Turn(TurnEffect::Settled { .. }) => break,
                    _ => {}
                }
            }
            false
        }).await;
        actor.stop().await.unwrap();
        assert_eq!(observed.ok(), Some(true), "Codex did not return the fixture from a successful command");
    }

    #[test]
    fn resume_and_forks_restore_the_saved_local_harness_and_resources_from_the_source() {
        let db = Storage::open_in_memory().unwrap();
        let source = db.workspace_upsert("source", "source", "source").unwrap();
        let dest = db.workspace_upsert("destination", "destination", "destination").unwrap();
        let row = db.session_upsert(&source.id, "thread", SessionOrigin::Desktop, Provider::Local).unwrap();
        let selection = ResourceSelection { skills: vec!["skill:user:art".into()], mcps: vec![], ..Default::default() };
        let setup = LocalSessionSetup { model: "@agent/@codex/gemma".into(), resources: Some(selection.clone()) };
        db.setting_set("localSessionSetup", &row.id, &setup).unwrap();
        db.session_upsert(&dest.id, "thread", SessionOrigin::Desktop, Provider::Local).unwrap();
        let origin = ForkSource {workspace_id: source.id.clone(), agent_session_id: "thread".into()};
        for (workspace, mode, reference) in [
            (&source.id, OpenRequestMode::Resume {session_id: "thread".into()}, None),
            (&dest.id, OpenRequestMode::Fork {session_id: "thread".into()}, Some(&origin)),
            (&dest.id, OpenRequestMode::New, Some(&origin)),
        ] {
            let row = source_record(&db, workspace, &mode, reference).unwrap().unwrap();
            let actual = restore_setup(&db, Some(&row), Some("ollama-served-gemma".into()), None).unwrap();
            assert_eq!(actual, (Some(setup.model.clone()), Some(selection.clone())));
        }
    }

    #[test]
    fn cloud_policies_survive_reopen_and_native_or_summary_forks_into_another_workspace() {
        use thingmaker_supervisor::integrations::member_resources::ResourceSelection;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sessions.db");
        let db = Storage::open(&path).unwrap();
        let source = db.workspace_upsert("source", "source", "a").unwrap().id;
        let dest = db.workspace_upsert("dest", "dest", "b").unwrap().id;
        let selected = ResourceSelection { skills: vec!["skill:exact".into()], mcps: vec![], ..Default::default() };
        let empty = ResourceSelection::default();
        for (id, provider, policy) in [("lead", Provider::Claude, &empty), ("worker", Provider::Codex, &selected)] {
            db.session_upsert_with_resources(&source, id, SessionOrigin::Desktop, provider, Some(policy)).unwrap();
            // Identical transcript IDs in another workspace must not select that workspace's policy.
            db.session_upsert(&dest, id, SessionOrigin::Desktop, provider).unwrap();
        }
        drop(db);
        let db = Storage::open(&path).unwrap();
        for (id, expected) in [("lead", empty), ("worker", selected)] {
            let origin = ForkSource { workspace_id: source.clone(), agent_session_id: id.into() };
            for (workspace, mode, reference) in [
                (&source, OpenRequestMode::Resume { session_id: id.into() }, None),
                (&dest, OpenRequestMode::Fork { session_id: id.into() }, Some(&origin)),
                (&dest, OpenRequestMode::New, Some(&origin)),
            ] {
                let row = source_record(&db, workspace, &mode, reference).unwrap().unwrap();
                let (model, policy) = restore_setup(&db, Some(&row), Some("requested model".into()), Some(ResourceSelection::default())).unwrap();
                assert_eq!(model.as_deref(), Some("requested model"));
                assert_eq!(policy.as_ref(), Some(&expected));
            }
            let old = db.session_by_agent_id(&dest, id).unwrap().unwrap();
            // An older row with no saved policy inherits, as before.
            assert_eq!(restore_setup(&db, Some(&old), None, None).unwrap().1, None);
            // Legacy Big Thing resumes can provide their saved team policy.
            assert_eq!(restore_setup(&db, Some(&old), None, Some(expected.clone())).unwrap().1, Some(expected.clone()));
            let inherited = db.session_upsert_with_resources(&dest, id, SessionOrigin::Desktop, old.provider, None).unwrap();
            assert_eq!(restore_setup(&db, Some(&inherited), None, Some(expected)).unwrap().1, None);
        }
    }

    #[test]
    fn recovery_finds_the_first_gemini_conversation_in_its_private_profile() {
        use thingmaker_supervisor::agents::{accounts, gemini::launch::conversation_path};
        let temp = tempfile::tempdir().unwrap();
        let mut state = AppState::initialize(&temp.path().join("data"), None).unwrap();
        let home = temp.path().join("home");
        state.home = Some(home.clone());
        let account = accounts::Account { id: "work".into(), provider: Provider::Gemini, label: "Work".into() };
        state.with_storage(|s| s.setting_set(accounts::ACCOUNTS_SETTING, thingmaker_supervisor::storage::settings::GLOBAL_SCOPE, &[account])).unwrap();
        state.with_storage(|s| s.setting_set(accounts::ACTIVE_ACCOUNT_SETTING, "gemini", &"work")).unwrap();
        let profile = state.try_account_folder(Provider::Gemini, None).unwrap().unwrap();
        let db = conversation_path(&profile, "first");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, "first").unwrap();
        let workspace = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let row = state.with_storage(|s| s.session_upsert(&workspace.id, "first", SessionOrigin::Desktop, Provider::Gemini)).unwrap();
        state.with_storage(|s| s.session_set_archive(&row.id, ArchiveState::Unavailable)).unwrap();
        assert_eq!(load_session_records(&state, &workspace.id).unwrap()[0].archive_state, ArchiveState::Active);
        assert!(!conversation_path(&home, "first").exists());
        assert!(transcript_exists(&state, Provider::Gemini, Path::new("/project"), "first"));
        // An independent history in the main account must not hide or overwrite the private one.
        let main = conversation_path(&home, "other");
        std::fs::create_dir_all(main.parent().unwrap()).unwrap();
        std::fs::write(main, "other").unwrap();
        assert!(conversation_path(&state.try_account_folder(Provider::Gemini, None).unwrap().unwrap(), "first").is_file());
    }

    #[tokio::test]
    async fn restoring_an_empty_cloud_selection_keeps_web_out_of_both_harnesses() {
        use thingmaker_supervisor::integrations::member_resources as resources;
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir.path(), None).unwrap();
        let catalog = resources::catalog(dir.path(), &dir.path().join(".claude"), None).unwrap();
        let workspace = state.with_storage(|s| s.workspace_upsert("/w", "/w", "w")).unwrap();
        for mut launch in [
            AgentLaunch::Claude(ClaudeLaunchOptions::new(dir.path(), "node", vec![])),
            AgentLaunch::Codex(CodexLaunchOptions::new(dir.path(), "codex")),
        ] {
            let provider = launch.provider();
            let row = state.with_storage(|s| s.session_upsert_with_resources(
                &workspace.id, provider.as_str(), SessionOrigin::Desktop, provider, Some(&ResourceSelection::default()),
            )).unwrap();
            let (_, policy) = state.with_storage(|s| restore_setup(s, Some(&row), None, None)).unwrap();
            let resolved = resources::resolve(&catalog, &policy.unwrap(), &Default::default()).unwrap();
            let builtin_web = resolved.builtin_web;
            resources::apply_to_launch(resolved, &mut launch).unwrap();
            let mut config = SessionActorConfig::new(LaunchTarget::executable("test"), launch);
            config.builtin_web = builtin_web;
            assert!(super::super::web::prepare(&state, &mut config).await.is_none());
            assert!(!config.builtin_web);
            assert!(config.mcp_servers.is_empty());
        }
    }

    #[test]
    fn listing_recovers_existing_transcripts_but_preserves_archives_and_missing_files() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = AppState::initialize(&temp.path().join("data"), None).unwrap();
        state.home = Some(temp.path().join("home"));
        let workspace = state.with_storage(|s| s.workspace_upsert(r"\\?\D:\repos\kidgame", r"D:\repos\kidgame", "test")).unwrap();
        for (id, archive) in [("recover", ArchiveState::Unavailable), ("missing", ArchiveState::Unavailable), ("archived", ArchiveState::Archived)] {
            let record = state.with_storage(|s| s.session_upsert(&workspace.id, id, SessionOrigin::Desktop, Provider::Claude)).unwrap();
            state.with_storage(|s| s.session_set_archive(&record.id, archive)).unwrap();
        }
        let transcripts = state.home.as_ref().unwrap().join(".claude/projects/D--repos-kidgame");
        std::fs::create_dir_all(&transcripts).unwrap();
        for id in ["recover", "archived"] {
            std::fs::write(transcripts.join(format!("{id}.jsonl")), "{}").unwrap();
        }
        let records = load_session_records(&state, &workspace.id).unwrap();
        for (id, expected) in [("recover", ArchiveState::Active), ("missing", ArchiveState::Unavailable), ("archived", ArchiveState::Archived)] {
            assert_eq!(records.iter().find(|r| r.agent_session_id == id).unwrap().archive_state, expected);
            assert_eq!(state.with_storage(|s| s.session_by_agent_id(&workspace.id, id)).unwrap().unwrap().archive_state, expected);
        }
    }
}
