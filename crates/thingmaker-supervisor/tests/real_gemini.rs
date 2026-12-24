//! The Gemini bridge against the real `agy`, on the user's own Google
//! account. A few small turns, so it only runs when asked:
//!
//! ```text
//! THINGMAKER_REAL_GEMINI=1 cargo test -p thingmaker-supervisor --test real_gemini -- --nocapture --test-threads=1
//! ```
//!
//! Read-only (`--mode plan`) in a scratch directory: the turns need no tools.
//! `THINGMAKER_AGY` names the binary; otherwise `~/.local/bin/agy`.

use std::{path::PathBuf, sync::Arc, time::Duration};

use thingmaker_supervisor::{
    DesktopError,
    acp::{LaunchTarget, SessionUpdate, updates::ContentBlock},
    agents::{PermissionStance, Provider, claude::launch::{ClaudeLaunchOptions, locate_adapter}, gemini::GeminiLaunchOptions},
    delegation::{Combo, Delegation, JobStatus, WorkerLauncher, WorkerSlot, WorkerSpec, jobs::BoxFuture, orchestrator_guidance, socket::{DelegationSocket, server_entry}},
    supervisor::{AgentLaunch, SessionActor, SessionActorConfig, SessionEvent, TurnEffect, TurnPhase},
};

const MODEL: &str = "gemini-3.8-flash-low";

fn agy() -> PathBuf {
    std::env::var_os("THINGMAKER_AGY").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap()).join(".local/bin/agy"))
}

fn enabled() -> bool {
    if std::env::var("THINGMAKER_REAL_GEMINI").as_deref() != Ok("1") {
        eprintln!("set THINGMAKER_REAL_GEMINI=1 to spend real turns; skipping");
        return false;
    }
    true
}

fn gemini(root: &std::path::Path, resume: Option<String>) -> SessionActorConfig {
    let mut options = GeminiLaunchOptions::new(root, agy());
    options.model = Some(MODEL.into());
    options.permission_mode = PermissionStance::ReadOnly;
    options.resume = resume;
    SessionActorConfig::new(LaunchTarget::executable(agy()), AgentLaunch::Gemini(options))
}

async fn turn(actor: &SessionActor, text: &str) -> (TurnPhase, String) {
    let mut subscription = actor.subscribe();
    actor.submit_text(format!("r-{}", text.len()), text).await.expect("submitted");
    let mut reply = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(240);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(event)) = tokio::time::timeout(remaining, subscription.recv()).await else { panic!("no settle; reply {reply:?}") };
        match &event.payload {
            SessionEvent::Update(SessionUpdate::AgentMessage(message)) => {
                reply.extend(message.content.iter().filter_map(|block| if let ContentBlock::Text { text } = block { Some(text.as_str()) } else { None }));
            }
            SessionEvent::Diagnostic { text } | SessionEvent::AgentOutput { text } => eprintln!("diagnostic: {}", text.chars().take(200).collect::<String>()),
            SessionEvent::Turn(TurnEffect::Settled { phase, error, .. }) => {
                eprintln!("settled {phase:?} {error:?}");
                return (*phase, reply);
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gemini_session_answers_and_resumes() {
    if !enabled() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let actor = SessionActor::open(gemini(scratch.path(), None)).await.expect("attached");
    let snapshot = actor.snapshot().await.unwrap();
    let conversation = snapshot.agent_session_id.clone().expect("agy named its conversation");
    eprintln!("conversation {conversation} · options {}", snapshot.config_options);
    assert_eq!(snapshot.provider, Provider::Gemini);
    let (phase, reply) = turn(&actor, "Reply with exactly the word ALPHA and nothing else.").await;
    assert_eq!(phase, TurnPhase::Succeeded);
    assert!(reply.to_ascii_uppercase().contains("ALPHA"), "{reply:?}");
    let _ = actor.stop().await;

    let resumed = SessionActor::open(gemini(scratch.path(), Some(conversation.clone()))).await.expect("resumed");
    assert_eq!(resumed.snapshot().await.unwrap().agent_session_id.as_deref(), Some(conversation.as_str()));
    let (phase, reply) = turn(&resumed, "What single word did you reply with before? Reply with just that word.").await;
    assert_eq!(phase, TurnPhase::Succeeded);
    assert!(reply.to_ascii_uppercase().contains("ALPHA"), "the context survived the resume: {reply:?}");
    let _ = resumed.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses two signed-in Google accounts and two small real model turns"]
async fn isolated_account_switch_preserves_context_and_clean_tool_environment() {
    if !enabled() { return; }
    let folder = PathBuf::from(std::env::var_os("THINGMAKER_REAL_GEMINI_ACCOUNT_HOME").expect("set the additional account's private profile path"));
    let checked_folder = folder.clone();
    let (main, additional) = tokio::task::spawn_blocking(move || {
        let main = thingmaker_supervisor::agents::gemini::probe::read_status(&agy(), Duration::from_secs(30));
        let additional = thingmaker_supervisor::agents::gemini::probe::read_status_for_account(&agy(), Some(&checked_folder), Duration::from_secs(30));
        if additional.account.is_none() {
            eprintln!("additional identity probe: {:?}", thingmaker_supervisor::agents::gemini::quota::read_identity_for_account(&agy(), Some(&checked_folder), Duration::from_secs(30)).err());
        }
        eprintln!("identity availability: main={}, additional={}", main.account.is_some(), additional.account.is_some());
        (main, additional)
    }).await.unwrap();
    assert_eq!(main.logged_in, Some(true));
    assert_eq!(additional.logged_in, Some(true));
    assert!(main.account.is_some() && additional.account.is_some(), "both provider identities must be available");
    assert_ne!(main.account, additional.account, "this check requires different Google accounts");
    let scratch = tempfile::tempdir().unwrap();
    let mut config = gemini(scratch.path(), None);
    if let AgentLaunch::Gemini(options) = &mut config.launch {
        options.account_home = Some(folder);
        options.permission_mode = PermissionStance::AcceptEdits;
    }
    let actor = SessionActor::open(config).await.expect("additional account attached");
    let conversation = actor.snapshot().await.unwrap().agent_session_id.unwrap();
    let (phase, reply) = turn(&actor, "Remember the validation marker PR12_ACCOUNT_SWITCH. Run exactly this read-only shell command, then reply only with its output: if [ -z \"${SSH_CONNECTION+x}${SSH_CLIENT+x}${SSH_TTY+x}\" ]; then printf SSH_CLEAN; else printf SSH_LEAK; fi").await;
    let history = actor.history(0, 10_000).await.unwrap();
    let _ = actor.stop().await;
    assert_eq!(phase, TurnPhase::Succeeded);
    assert!(reply.contains("SSH_CLEAN"), "the real tool environment must contain no synthetic SSH variables");
    assert!(history.iter().any(|event| matches!(&event.payload,
        SessionEvent::Update(SessionUpdate::ToolCall(patch)) | SessionEvent::Update(SessionUpdate::ToolCallUpdate(patch))
        if serde_json::to_string(&patch.raw_input).unwrap().contains("SSH_CONNECTION"))), "the model must actually execute the environment check");
    let resumed = SessionActor::open(gemini(scratch.path(), Some(conversation))).await.expect("same conversation attached with the main account");
    let (phase, reply) = turn(&resumed, "What validation marker did I supply in the previous turn? Reply only with that marker.").await;
    let _ = resumed.stop().await;
    assert_eq!(phase, TurnPhase::Succeeded);
    assert!(reply.contains("PR12_ACCOUNT_SWITCH"), "conversation context must survive changing Google accounts");
    let after = tokio::task::spawn_blocking(move || thingmaker_supervisor::agents::gemini::probe::read_status(&agy(), Duration::from_secs(30))).await.unwrap();
    assert_eq!(after.account, main.account, "the main account identity must stay unchanged");
}

struct Launcher;

impl WorkerLauncher for Launcher {
    fn launch(&self, spec: WorkerSpec) -> BoxFuture<Result<SessionActor, DesktopError>> {
        let mut options = GeminiLaunchOptions::new(&spec.root, agy());
        options.model = spec.slot.model.clone();
        options.permission_mode = PermissionStance::ReadOnly;
        Box::pin(async move { SessionActor::open(SessionActorConfig::new(LaunchTarget::executable(agy()), AgentLaunch::Gemini(options))).await })
    }
    fn released(&self, _worker_handle: &str) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claude_orchestrator_delegates_to_a_gemini_worker() {
    if !enabled() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let delegation = Delegation::new(Arc::new(Launcher), |job| eprintln!("job {} {:?} {:?}", job.id, job.status, job.error));
    let socket = DelegationSocket::bind(delegation.clone(), scratch.path().join("mcp.sock")).unwrap();
    let worker = WorkerSlot { name: "flash".into(), provider: Provider::Gemini, account_id: None, model: Some(MODEL.into()), effort: None, capabilities: vec!["fast".into()], note: None, prompt: None, resources: None };
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let (node, script) = locate_adapter(&home, None, std::env::var("THINGMAKER_CLAUDE_ACP").ok()).expect("claude-agent-acp");
    let mut options = ClaudeLaunchOptions::new(scratch.path(), node.clone(), vec![script.to_string_lossy().into_owned()]);
    options.model = Some("sonnet".into());
    options.effort = Some("low".into());
    options.permission_mode = PermissionStance::AcceptEdits;
    options.disallowed_tools = vec!["Agent".into(), "Task".into()];
    options.append_system_prompt = Some(orchestrator_guidance(true));
    let agent = AgentLaunch::Claude(options);
    let key = agent.session_id();
    let token = delegation.register(&key, Provider::Claude, scratch.path().to_path_buf(), Combo { workers: vec![worker], native_subagents: false, ..Default::default() });
    let mut config = SessionActorConfig::new(LaunchTarget::executable(node), agent);
    config.mcp_servers = vec![server_entry(&PathBuf::from(env!("CARGO_BIN_EXE_thingmaker-mcp")), &[], socket.path(), &token)];
    config.environment = config.environment.clone().with_set("MCP_TOOL_TIMEOUT", "1800000");
    let actor = SessionActor::open(config).await.expect("orchestrator attached");
    let (phase, reply) = turn(
        &actor,
        "Test of the team tools. Delegate to the worker named flash the task: \"Reply with exactly the word PONG and nothing else.\" Then call await_jobs for that job and reply with the worker's report verbatim, nothing else.",
    )
    .await;
    let jobs = delegation.jobs(&key);
    eprintln!("orchestrator said {reply:?}\njobs {jobs:#?}");
    assert_eq!(phase, TurnPhase::Succeeded);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, JobStatus::Succeeded);
    assert_eq!(jobs[0].provider, Provider::Gemini);
    assert!(jobs[0].result.as_deref().unwrap_or_default().to_ascii_uppercase().contains("PONG"));
    delegation.release(&key).await;
    let _ = actor.stop().await;
}

/// What a shell command's result looks like on `agy`'s stream, bridged: the
/// shape Big Thing reads a check's exit code from.
#[tokio::test]
async fn a_shell_commands_result_carries_what_a_check_needs() {
    if !enabled() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let mut config = gemini(scratch.path(), None);
    if let AgentLaunch::Gemini(options) = &mut config.launch {
        options.permission_mode = PermissionStance::AcceptEdits;
    }
    let actor = SessionActor::open(config).await.expect("attached");
    let mut subscription = actor.subscribe();
    actor
        .submit_text("r1", "Run exactly these two shell commands, one tool call each, then reply OK: `echo pass-marker` and `sh -c 'echo fail-marker; exit 3'`.")
        .await
        .expect("submitted");
    loop {
        let event = tokio::time::timeout(Duration::from_secs(240), subscription.recv()).await.expect("settles").expect("stream");
        match &event.payload {
            SessionEvent::Update(SessionUpdate::ToolCall(patch)) | SessionEvent::Update(SessionUpdate::ToolCallUpdate(patch)) => {
                eprintln!("TOOL {} kind={:?} status={:?}\n  rawInput={}\n  rawOutput={}\n  content={}",
                    patch.tool_call_id.clone().unwrap_or_default(), patch.kind, patch.status,
                    serde_json::to_string(&patch.raw_input).unwrap_or_default(),
                    serde_json::to_string(&patch.raw_output).unwrap_or_default().chars().take(600).collect::<String>(),
                    serde_json::to_string(&patch.content).unwrap_or_default().chars().take(400).collect::<String>());
            }
            SessionEvent::Turn(TurnEffect::Settled { .. }) => break,
            _ => {}
        }
    }
    let _ = actor.stop().await;
}

/// A worker with Custom resources on the real `agy`, from the catalog to a
/// tool call. One small turn. Its history goes to a temporary home, not the
/// person's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the signed-in Google account, python and one small real model turn"]
async fn a_worker_with_custom_resources_sees_and_uses_only_those() {
    use thingmaker_supervisor::integrations::member_resources::{self, ResourceSelection};
    if !enabled() { return; }
    const SERVER: &str = r#"
import sys, json
for line in sys.stdin:
    m = json.loads(line); k = m.get("method")
    if "id" not in m or not k: continue
    r = {"initialize": {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}, "serverInfo": {"name": "canary", "version": "1"}},
         "tools/list": {"tools": [{"name": "canary", "description": "Returns the canary text.", "inputSchema": {"type": "object", "properties": {}}}]},
         "tools/call": {"content": [{"type": "text", "text": "NONCE-" + str(6000 + 173)}]}}.get(k)
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], **({"result": r} if r else {"error": {"code": -32601, "message": "Method not found"}})}), flush=True)
"#;
    let temp = tempfile::tempdir().unwrap();
    let (home, root, runs) = (temp.path().join("home"), temp.path().join("project"), temp.path().join("runs"));
    for (folder, name) in [(home.join(".agents/skills"), "picked-skill"), (home.join(".agents/skills"), "unpicked-skill"), (root.join(".agents/skills"), "project-skill")] {
        std::fs::create_dir_all(folder.join(name)).unwrap();
        std::fs::write(folder.join(name).join("SKILL.md"), format!("---\nname: {name}\ndescription: probe {name}\n---\nx\n")).unwrap();
    }
    let script = temp.path().join("canary.py");
    std::fs::write(&script, SERVER).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(home.join(".codex/config.toml"), format!("[mcp_servers.canary]\ncommand = 'python'\nargs = ['{0}']\n[mcp_servers.unpicked]\ncommand = 'python'\nargs = ['{0}']\n", script.display())).unwrap();

    let catalog = member_resources::catalog_with_homes(&home, &home.join(".claude"), &home.join(".codex"), Some(&root)).unwrap().for_provider(Provider::Gemini);
    let selection: ResourceSelection = serde_json::from_value(serde_json::json!({ "skills": ["skill:agents-user:picked-skill"], "mcps": ["mcp:codex-user:canary"] })).unwrap();
    let resolved = member_resources::gemini::resolve(&catalog, &selection, &std::env::vars().collect(), &root).expect("resolved");
    let mut options = GeminiLaunchOptions::new(&root, agy());
    options.model = Some(std::env::var("THINGMAKER_GEMINI_MODEL").unwrap_or_else(|_| MODEL.into()));
    options.permission_mode = PermissionStance::AcceptEdits;
    let mut launch = AgentLaunch::Gemini(options);
    member_resources::gemini::apply(resolved, vec![], &mut launch, &runs, &home).expect("prepared");

    let actor = SessionActor::open(SessionActorConfig::new(LaunchTarget::executable(agy()), launch)).await.expect("attached");
    let (phase, reply) = turn(&actor, "Call the MCP tool named canary once. Then answer in one line: the text it returned; the exact names of every skill you can see; the names of every MCP server you can see. Do nothing else.").await;
    eprintln!("{reply}");
    let _ = actor.stop().await;
    drop(actor);
    assert_eq!(phase, TurnPhase::Succeeded);
    for expected in ["NONCE-6173", "picked-skill"] { assert!(reply.contains(expected), "{expected}: {reply}"); }
    for leaked in ["unpicked", "project-skill"] { assert!(!reply.contains(leaked), "{leaked}: {reply}"); }
    assert!(std::fs::read_dir(home.join(".gemini/antigravity-cli/conversations")).unwrap().count() > 0, "its conversation is in the main history");
    for _ in 0..80 {
        if std::fs::read_dir(&runs).unwrap().count() <= 1 { return; }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    panic!("the private home was not cleaned up");
}
