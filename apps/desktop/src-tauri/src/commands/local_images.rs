//! Local Image Generation for the Providers card: the engine's and models'
//! state, installing the engine, downloading and removing models, and a
//! test picture.
//!
//! Everything lives in ThingMaker's data folder ([`ImageHome`]). The only
//! connections are the ones the person asks for here: installing the engine
//! (uv's installer when the Mac has no uv, Python and MFLUX from PyPI) and
//! downloading a model from Hugging Face. Making a picture is offline.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};

use serde::Serialize;
use tauri::{ipc::Channel, State};
use thingmaker_supervisor::{
    agents::local::{
        self,
        images::{self, ImageHome, ImageModel, InstallEvent, RunError},
        recommended::Fit,
    },
    error::DesktopError,
};

use super::CommandResult;
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelState {
    #[serde(flatten)]
    pub model: ImageModel,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<Fit>,
    pub installed: bool,
    pub partial_bytes: u64,
    pub downloading: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineState {
    pub installed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub installing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalImagesStatus {
    pub supported: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub engine: EngineState,
    pub models: Vec<ModelState>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    pub output_dir: &'static str,
}

/// The engine install running now, if any: one at a time.
fn installing() -> &'static Mutex<Option<Arc<AtomicBool>>> {
    static INSTALL: OnceLock<Mutex<Option<Arc<AtomicBool>>>> = OnceLock::new();
    INSTALL.get_or_init(Default::default)
}

/// Downloads running now, by model id.
fn pulls() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static PULLS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    PULLS.get_or_init(Default::default)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn known(id: &str) -> CommandResult<&'static ImageModel> {
    images::model(id.trim()).ok_or_else(|| DesktopError::unsupported(format!("{id} is not an image model ThingMaker knows")))
}

fn status(home: &ImageHome) -> LocalImagesStatus {
    let memory = local::memory_bytes();
    let running = lock(pulls()).keys().cloned().collect::<Vec<_>>();
    let version = home.engine_version();
    LocalImagesStatus {
        supported: images::unsupported_reason().is_none(),
        problem: images::unsupported_reason().map(str::to_string),
        engine: EngineState { installed: version.is_some(), version, installing: lock(installing()).is_some() },
        models: images::MODELS
            .iter()
            .map(|model| {
                let installed = home.is_installed(model);
                ModelState {
                    model: *model,
                    fit: memory.map(|memory| images::fit(model, memory)),
                    installed,
                    partial_bytes: if installed { 0 } else { home.bytes_on_disk(model) },
                    downloading: running.iter().any(|id| id == model.id),
                }
            })
            .collect(),
        memory_bytes: memory,
        free_bytes: images::free_bytes(home.path()),
        output_dir: images::OUTPUT_DIR,
    }
}

#[tauri::command]
pub async fn local_images_status(state: State<'_, AppState>) -> CommandResult<LocalImagesStatus> {
    let home = ImageHome::new(&state.data_dir);
    tauri::async_runtime::spawn_blocking(move || status(&home)).await.map_err(|error| DesktopError::io(error.to_string()))
}

/// What an engine install says while it runs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum InstallUpdate {
    Step { step: images::InstallStep, message: String },
    Log { line: String },
    Done { version: String },
    Cancelled,
    Failed { message: String },
}

/// Installs the image engine, streaming its steps. One install at a time.
#[tauri::command]
pub fn local_images_install(on_event: Channel<InstallUpdate>, state: State<'_, AppState>) -> CommandResult<()> {
    if let Some(reason) = images::unsupported_reason() {
        return Err(DesktopError::unsupported(reason));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut running = lock(installing());
        if running.is_some() {
            return Err(DesktopError::conflict("The image engine is already installing"));
        }
        *running = Some(Arc::clone(&cancel));
    }
    let home = ImageHome::new(&state.data_dir);
    let user_home = state.home.clone();
    std::thread::spawn(move || {
        let outcome = images::install_engine(&home, user_home.as_deref(), &cancel, &mut |event| {
            let _ = on_event.send(match event {
                InstallEvent::Step { step, message } => InstallUpdate::Step { step, message },
                InstallEvent::Log { line } => InstallUpdate::Log { line },
            });
        });
        *lock(installing()) = None;
        let _ = on_event.send(match outcome {
            Ok(version) => InstallUpdate::Done { version },
            Err(RunError::Cancelled) => InstallUpdate::Cancelled,
            Err(RunError::Failed(message)) => InstallUpdate::Failed { message },
        });
    });
    Ok(())
}

#[tauri::command]
pub fn local_images_install_cancel() -> CommandResult<bool> {
    Ok(lock(installing()).as_ref().map(|cancel| cancel.store(true, Ordering::Relaxed)).is_some())
}

/// What a model download says while it runs.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum PullUpdate {
    Progress { completed: u64, total: u64 },
    Done,
    Cancelled,
    Failed { message: String },
}

/// Downloads a model, streaming progress. One download per model at a time.
#[tauri::command]
pub fn local_images_pull(id: String, on_event: Channel<PullUpdate>, state: State<'_, AppState>) -> CommandResult<()> {
    let model = known(&id)?;
    let home = ImageHome::new(&state.data_dir);
    if home.engine_version().is_none() {
        return Err(DesktopError::not_ready("Install the image engine first"));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut running = lock(pulls());
        if running.contains_key(model.id) {
            return Err(DesktopError::conflict(format!("{} is already downloading", model.name)));
        }
        running.insert(model.id.to_string(), Arc::clone(&cancel));
    }
    std::thread::spawn(move || {
        let outcome = images::download(&home, model, &cancel, &mut |completed, total| {
            let _ = on_event.send(PullUpdate::Progress { completed, total });
        });
        lock(pulls()).remove(model.id);
        let _ = on_event.send(match outcome {
            Ok(()) => PullUpdate::Done,
            Err(RunError::Cancelled) => PullUpdate::Cancelled,
            Err(RunError::Failed(message)) => PullUpdate::Failed { message },
        });
    });
    Ok(())
}

#[tauri::command]
pub fn local_images_pull_cancel(id: String) -> CommandResult<bool> {
    let cancel = lock(pulls()).get(id.trim()).cloned();
    Ok(cancel.map(|cancel| cancel.store(true, Ordering::Relaxed)).is_some())
}

/// Removes a model's files. Teams that use it keep their helper, which
/// says the model is missing until it is downloaded again.
#[tauri::command]
pub async fn local_images_delete(id: String, state: State<'_, AppState>) -> CommandResult<()> {
    let model = known(&id)?;
    let home = ImageHome::new(&state.data_dir);
    tauri::async_runtime::spawn_blocking(move || {
        // Held while deleting, so a download cannot start part way through.
        let running = lock(pulls());
        if running.contains_key(model.id) {
            return Err(DesktopError::conflict(format!("{} is downloading; cancel the download first", model.name)));
        }
        let outcome = home.delete(model).map_err(DesktopError::conflict);
        drop(running);
        outcome
    })
    .await
    .map_err(|error| DesktopError::io(error.to_string()))?
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TryResult {
    pub path: String,
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub seed: u32,
}

/// Makes one 512×512 test picture in ThingMaker's folder (`tries/`), so the
/// card can show that a model works on this computer, with its progress.
#[tauri::command]
pub async fn local_images_try(id: String, prompt: String, on_progress: Channel<images::Progress>, state: State<'_, AppState>) -> CommandResult<TryResult> {
    let model = known(&id)?;
    let home = ImageHome::new(&state.data_dir);
    let description = prompt.trim().chars().take(2_000).collect::<String>();
    if description.is_empty() {
        return Err(DesktopError::unsupported("Describe the picture to make"));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let root = home.path().join("tries");
        std::fs::create_dir_all(&root).map_err(|error| DesktopError::io(error.to_string()))?;
        let request = images::ImageRequest {
            prompt: description,
            width: 512,
            height: 512,
            count: 1,
            seed: None,
            save_as: Some(format!("{}-{}.png", model.id, uuid::Uuid::new_v4().simple())),
            references: Vec::new(),
        };
        let made = images::generate(&home, model, &root, &request, &AtomicBool::new(false), &mut |progress| {
            let _ = on_progress.send(*progress);
        })
        .map_err(|error| match error {
            RunError::Cancelled => DesktopError::io("The test picture was stopped"),
            RunError::Failed(message) => DesktopError::io(message),
        })?;
        let picture = made.into_iter().next().ok_or_else(|| DesktopError::io("No picture was made"))?;
        Ok(TryResult { path: picture.path.to_string_lossy().into_owned(), seconds: picture.seconds, width: picture.width, height: picture.height, seed: picture.seed })
    })
    .await
    .map_err(|error| DesktopError::io(error.to_string()))?
}

/// Gives a session or helper the Local images connection. By default once
/// image generation is set up, for an agent on its provider's own setup; with
/// a custom selection, only when it is ticked (`selected`). Never for a local
/// chat or image model, and for a local agent only when ticked: its own model
/// already fills this computer's memory. Gemini takes it on native ACP,
/// which carries a session's servers, and as a worker that selected it.
///
/// Local pictures are not the first choice where a cloud image model is at
/// hand: Codex is told its own image generation comes first, and a session
/// that leads a team (`leads_team`) to hand pictures to a Codex worker.
pub fn prepare(state: &AppState, config: &mut thingmaker_supervisor::supervisor::SessionActorConfig, selected: bool, leads_team: bool) {
    // The server is this executable, started with its own argument.
    if let Ok(program) = std::env::current_exe() {
        prepare_with(state, config, selected, leads_team, &program);
    }
}

fn prepare_with(state: &AppState, config: &mut thingmaker_supervisor::supervisor::SessionActorConfig, selected: bool, leads_team: bool, program: &std::path::Path) {
    use thingmaker_supervisor::{agents::local::{images_mcp::{self, ImagePreference}, LocalKind}, supervisor::AgentLaunch};
    let home = ImageHome::new(&state.data_dir);
    if images::readiness(&home).is_err() {
        return;
    }
    let entry = images_mcp::server_entry(program, &home, config.launch.root());
    let claude = matches!(config.launch, AgentLaunch::Claude(_));
    // Codex on its own cloud account draws with GPT's image tool.
    let preference = match &config.launch {
        AgentLaunch::Codex(options) if !options.local => ImagePreference::OwnTool,
        _ if leads_team => ImagePreference::Team,
        _ => ImagePreference::Local,
    };
    let instructions = match &mut config.launch {
        AgentLaunch::Claude(options) => match &options.local {
            None if options.resources.is_none() || selected => Some(&mut options.append_system_prompt),
            Some(local) if local.kind == LocalKind::Agent && selected => Some(&mut options.append_system_prompt),
            _ => return,
        },
        AgentLaunch::Codex(options) if (!options.local && options.resources.is_none()) || selected => Some(&mut options.developer_instructions),
        AgentLaunch::Gemini(options) if options.native_acp => None,
        // A worker whose own selection has it: its private home carries it.
        AgentLaunch::Gemini(options) if selected => Some(&mut options.initial_prompt_prefix),
        _ => return,
    };
    if let Some(instructions) = instructions {
        instructions.get_or_insert_with(String::new).push_str(&images_mcp::guidance(preference));
    }
    config.mcp_servers.push(entry);
    // Several pictures take minutes: Claude Code's own wait for a tool is
    // the one a team's lead gets, whether or not this session leads one.
    if claude {
        config.environment = config.environment.clone().with_set("MCP_TOOL_TIMEOUT", "1800000");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use thingmaker_supervisor::{
        acp::LaunchTarget,
        agents::{
            claude::launch::ClaudeLaunchOptions,
            codex::launch::CodexLaunchOptions,
            gemini::launch::GeminiLaunchOptions,
            local::{images_mcp, LocalKind, LocalTarget},
        },
        supervisor::{AgentLaunch, SessionActorConfig},
    };

    /// A data folder whose image generation looks set up.
    fn set_up(data: &std::path::Path) {
        let dir = ImageHome::new(data).path().to_path_buf();
        std::fs::create_dir_all(dir.join("engine/bin")).unwrap();
        std::fs::write(dir.join("engine/bin/python"), "").unwrap();
        std::fs::write(dir.join("engine/thingmaker-engine.json"), r#"{"mflux":"0.24.0"}"#).unwrap();
        let flux = images::model("flux2-klein-4b").unwrap();
        std::fs::create_dir_all(dir.join(format!("hf/hub/models--{}/snapshots/{}", flux.repo.replace('/', "--"), flux.revision))).unwrap();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::write(dir.join("models/flux2-klein-4b.json"), "{}").unwrap();
    }

    /// Whether `launch` gets the connection, and what its instructions say.
    fn given(state: &AppState, launch: AgentLaunch, selected: bool) -> (bool, String) {
        given_as(state, launch, selected, false)
    }

    fn given_as(state: &AppState, launch: AgentLaunch, selected: bool, leads_team: bool) -> (bool, String) {
        let mut config = SessionActorConfig::new(LaunchTarget::executable("test"), launch);
        prepare(state, &mut config, selected, leads_team);
        let attached = config.mcp_servers.iter().any(|entry| entry["name"] == images_mcp::SERVER_NAME);
        let said = match &config.launch {
            AgentLaunch::Claude(options) => options.append_system_prompt.clone(),
            AgentLaunch::Codex(options) => options.developer_instructions.clone(),
            _ => None,
        };
        (attached, said.unwrap_or_default())
    }

    #[test]
    fn sessions_get_local_images_by_default_once_set_up_and_a_selection_can_leave_it_out() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir.path(), None).unwrap();
        let claude = || ClaudeLaunchOptions::new(dir.path(), "node", vec![]);
        assert!(!given(&state, AgentLaunch::Claude(claude()), true).0, "nothing set up: nothing offered");
        set_up(dir.path());
        if images::readiness(&ImageHome::new(dir.path())).is_err() {
            return; // Not a Mac with Apple silicon: never offered.
        }

        let (attached, said) = given(&state, AgentLaunch::Claude(claude()), false);
        assert!(attached && said.contains("local-images generate_image"), "a session on its provider's setup has it");
        let mut custom = claude();
        custom.resources = Some(Default::default());
        assert!(!given(&state, AgentLaunch::Claude(custom.clone()), false).0, "a custom selection without it");
        assert!(given(&state, AgentLaunch::Claude(custom), true).0, "a custom selection with it");

        assert!(!said.contains("comes first") && !said.contains("list_workers"), "a helper with nothing else at hand draws locally: {said}");
        let (_, said) = given_as(&state, AgentLaunch::Claude(claude()), false, true);
        assert!(said.contains("Codex (GPT) worker") && said.contains("only when the person asks"), "a team's lead hands pictures to Codex first: {said}");

        let (attached, said) = given(&state, AgentLaunch::Codex(CodexLaunchOptions::new(dir.path(), "codex")), false);
        assert!(attached && said.contains("local-images"));
        assert!(said.contains("Your own image generation comes first"), "Codex draws with its own tool first: {said}");
        let (_, said) = given_as(&state, AgentLaunch::Codex(CodexLaunchOptions::new(dir.path(), "codex")), false, true);
        assert!(said.contains("Your own image generation comes first") && !said.contains("list_workers"), "{said}");
        let mut codex = CodexLaunchOptions::new(dir.path(), "codex");
        codex.resources = Some(Default::default());
        assert!(!given(&state, AgentLaunch::Codex(codex), false).0);

        let local = |kind| {
            let mut options = claude();
            options.local = Some(LocalTarget { kind, model: "m".into(), served: "m".into(), window: 0, home: dir.path().into() });
            AgentLaunch::Claude(options)
        };
        assert!(!given(&state, local(LocalKind::Chat), true).0, "a local chat has no tools");
        assert!(!given(&state, local(LocalKind::Image), true).0, "an image model is the tool");
        assert!(!given(&state, local(LocalKind::Agent), false).0, "a local agent only when ticked");
        assert!(given(&state, local(LocalKind::Agent), true).0);

        let mut gemini = GeminiLaunchOptions::new(dir.path(), "agy");
        assert!(!given(&state, AgentLaunch::Gemini(gemini.clone()), false).0, "the stream-json bridge carries no servers");
        gemini.native_acp = true;
        assert!(given(&state, AgentLaunch::Gemini(gemini), false).0);
    }

    /// A real Claude Code session, on the person's own login, asked to use
    /// the connection. `THINGMAKER_REAL_IMAGES` names a set-up image folder;
    /// the server is the supervisor's test binary (build it first).
    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "uses Claude Code with the person's login and a set-up THINGMAKER_REAL_IMAGES"]
    async fn a_claude_session_makes_a_picture_with_local_images() {
        use std::time::Duration;
        use thingmaker_supervisor::{agents::{PermissionStance, Provider}, supervisor::{SessionActor, SessionEvent, TurnEffect, TurnPhase}};
        let images = std::path::PathBuf::from(std::env::var_os("THINGMAKER_REAL_IMAGES").expect("a set-up image folder"));
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(data.path().join("local-models")).unwrap();
        std::os::unix::fs::symlink(&images, data.path().join("local-models/images")).unwrap();
        let mut state = AppState::initialize(data.path(), None).unwrap();
        state.home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let adapter = state.resolve_provider(Provider::Claude).expect("Claude Code's adapter");
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().canonicalize().unwrap();
        let mut options = ClaudeLaunchOptions::new(&root, adapter.program.clone(), adapter.prefix_args.clone());
        options.permission_mode = PermissionStance::AcceptEdits;
        let mut config = SessionActorConfig::new(LaunchTarget::executable(adapter.program.clone()), AgentLaunch::Claude(options));
        config.environment = super::super::session::launch_environment(&state).with_program_dir(&adapter.program).with_set("MCP_TOOL_TIMEOUT", "1800000");
        let server = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../target/debug/thingmaker-local-chat");
        assert!(server.is_file(), "build it: cargo build -p thingmaker-supervisor --bin thingmaker-local-chat");
        prepare_with(&state, &mut config, false, false, &server);
        assert!(config.mcp_servers.iter().any(|entry| entry["name"] == images_mcp::SERVER_NAME));
        let actor = SessionActor::open(config).await.unwrap();
        let mut events = actor.subscribe();
        actor.submit_text("duck", "Use the local-images generate_image tool once to make a 512x512 picture of a yellow rubber duck on blue water, saved as duck.png. Then reply with the saved path only.").await.unwrap();
        let phase = tokio::time::timeout(Duration::from_secs(600), async {
            loop {
                if let SessionEvent::Turn(TurnEffect::Settled { phase, .. }) = events.recv().await.unwrap().payload { return phase; }
            }
        }).await.unwrap();
        actor.stop().await.unwrap();
        assert_eq!(phase, TurnPhase::Succeeded);
        let bytes = std::fs::read(root.join("duck.png")).expect("the picture is in the workspace");
        assert!(bytes.starts_with(b"\x89PNG"));
        let _ = std::fs::copy(root.join("duck.png"), std::env::temp_dir().join("thingmaker-local-images-duck.png"));
    }
}
