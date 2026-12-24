//! Big Thing end to end: the engine drives a mock Claude Code orchestrator
//! through a whole goal — briefing, continuations, checks read out of the
//! turn's own tool results, completion — and through the ways a run stalls:
//! a spent account, a session that is not open, a plan asked of a document.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use thingmaker_supervisor::{
    DesktopError,
    acp::LaunchTarget,
    agents::{PermissionStance, Provider, claude::launch::ClaudeLaunchOptions, events::QuotaSnapshot},
    delegation::{AccountKey, Caller, Combo, Delegation, TeamExtension, WorkerLauncher, WorkerSpec, jobs::BoxFuture},
    storage::{
        Storage,
        odyssey::{CheckKind, CheckSource, JournalKind, MilestoneState, NewOdyssey, OdysseyState, PlanChangeState},
        workspaces::SessionOrigin,
    },
    bigthing::{Engine, EngineEvent, EngineHost, LiveSession, OpenSpec},
    supervisor::{AgentLaunch, SessionActor, SessionActorConfig},
};

fn python() -> Option<PathBuf> {
    for candidate in ["python3", "python"] {
        if let Ok(output) = std::process::Command::new(candidate).arg("--version").output()
            && output.status.success()
        {
            return Some(PathBuf::from(candidate));
        }
    }
    None
}

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../packages/test-fixtures/acp").join(name).canonicalize().unwrap().to_string_lossy().into_owned()
}

/// Opens mock Claude sessions the way the host opens real ones.
struct MockHost {
    python: PathBuf,
    flags: Vec<String>,
    storage: Arc<Mutex<Storage>>,
    root: PathBuf,
    workspace_id: String,
    sessions: Mutex<HashMap<String, LiveSession>>,
    events: Mutex<Vec<EngineEvent>>,
    opened: Mutex<Vec<OpenSpec>>,
    delegation: Option<Delegation>,
    /// Jobs waiting for the person to relaunch or discard them.
    interrupted: Mutex<Vec<String>>,
}

impl MockHost {
    async fn launch(&self, resume: Option<String>, combo: Option<Combo>) -> Result<LiveSession, DesktopError> {
        self.launch_on(resume, combo, None).await
    }

    async fn launch_on(&self, resume: Option<String>, combo: Option<Combo>, account_id: Option<String>) -> Result<LiveSession, DesktopError> {
        let mut prefix = vec![fixture("mock-claude-acp.py")];
        prefix.extend(self.flags.iter().cloned());
        if let Some(id) = &account_id { prefix.push(format!("--session=mock-{id}")); }
        let mut options = ClaudeLaunchOptions::new(&self.root, self.python.clone(), prefix);
        options.permission_mode = PermissionStance::AcceptEdits;
        options.resume = resume;
        let mut config = SessionActorConfig::new(LaunchTarget::executable(self.python.clone()), AgentLaunch::Claude(options));
        config.account_id = account_id;
        config.timeouts.turn = Duration::from_secs(20);
        config.timeouts.control = Duration::from_secs(5);
        config.timeouts.shutdown = Duration::from_secs(5);
        let actor = SessionActor::open(config).await?;
        let snapshot = actor.snapshot().await?;
        let agent_session_id = snapshot.agent_session_id.clone().unwrap();
        let row = self.storage.lock().unwrap().session_upsert(&self.workspace_id, &agent_session_id, SessionOrigin::Desktop, Provider::Claude).unwrap();
        let handle = actor.handle().id.clone();
        if let Some(delegation) = &self.delegation {
            delegation.register(&handle, Provider::Claude, self.root.clone(), combo.unwrap_or_default());
        }
        let live = LiveSession { actor, handle, agent_session_id, row_id: row.id.clone(), workspace_id: self.workspace_id.clone(), provider: Provider::Claude, root: self.root.clone(), model: Some("opus".into()) };
        self.sessions.lock().unwrap().insert(row.id, live.clone());
        Ok(live)
    }
}

struct Host(Arc<MockHost>);

impl EngineHost for Host {
    fn live(&self, row_id: &str) -> Option<LiveSession> {
        self.0.sessions.lock().unwrap().get(row_id).cloned()
    }
    fn live_handle(&self, handle: &str) -> Option<LiveSession> {
        self.0.sessions.lock().unwrap().values().find(|live| live.handle == handle).cloned()
    }
    fn open(&self, spec: OpenSpec) -> BoxFuture<Result<LiveSession, DesktopError>> {
        self.0.opened.lock().unwrap().push(spec.clone());
        let host = self.0.clone();
        Box::pin(async move { host.launch_on(spec.resume, spec.combo, spec.account_id).await })
    }
    fn quota(&self, _account: thingmaker_supervisor::delegation::AccountKey) -> BoxFuture<Option<QuotaSnapshot>> {
        Box::pin(async { None })
    }
    fn session_tokens(&self, _session: &LiveSession) -> Option<i64> {
        None
    }
    fn install_skill(&self) -> bool {
        false
    }
    fn install_delegate(&self, _root: &Path) -> bool {
        false
    }
    fn usable_providers(&self) -> Vec<Provider> {
        vec![Provider::Claude]
    }
    fn job_interrupted(&self, _row_id: &str, job_id: &str) -> bool {
        self.0.interrupted.lock().unwrap().iter().any(|id| id == job_id)
    }
    fn emit(&self, event: EngineEvent) {
        self.0.events.lock().unwrap().push(event);
    }
}

/// Opens mock workers: Codex for Codex slots, Claude for Claude ones.
struct Workers {
    python: PathBuf,
    launched: Mutex<Vec<WorkerSpec>>,
    quota_fallback: bool,
}

impl WorkerLauncher for Workers {
    fn quota_fallback_enabled(&self) -> bool { self.quota_fallback }

    fn quota_candidates(&self, wanted: &thingmaker_supervisor::quota_fallback::Wanted) -> BoxFuture<Vec<thingmaker_supervisor::quota_fallback::Candidate>> {
        let provider = wanted.provider;
        Box::pin(async move {
            ["default", "backup"].into_iter().map(|id| thingmaker_supervisor::quota_fallback::Candidate {
                account: AccountKey::new(provider, id),
                subscription_confirmed: true,
            }).collect()
        })
    }

    fn launch(&self, spec: WorkerSpec) -> BoxFuture<Result<SessionActor, DesktopError>> {
        self.launched.lock().unwrap().push(spec.clone());
        let python = self.python.clone();
        let (target, launch) = match spec.slot.provider {
            Provider::Codex => {
                let mut options = thingmaker_supervisor::agents::codex::CodexLaunchOptions::new(&spec.root, python.clone());
                options.permission_mode = PermissionStance::AcceptEdits;
                (LaunchTarget { executable: python, prefix_args: vec![fixture("mock-codex-app-server.py")] }, AgentLaunch::Codex(options))
            }
            _ => {
                let mut options = ClaudeLaunchOptions::new(&spec.root, python.clone(), vec![fixture("mock-claude-acp.py")]);
                options.permission_mode = PermissionStance::AcceptEdits;
                (LaunchTarget::executable(python), AgentLaunch::Claude(options))
            }
        };
        Box::pin(async move {
            let mut config = SessionActorConfig::new(target, launch);
            config.timeouts.turn = Duration::from_secs(20);
            config.timeouts.control = Duration::from_secs(5);
            config.timeouts.shutdown = Duration::from_secs(5);
            SessionActor::open(config).await
        })
    }
    fn released(&self, _worker_handle: &str) {}
}

struct Fixture {
    _temp: tempfile::TempDir,
    host: Arc<MockHost>,
    engine: Engine,
    storage: Arc<Mutex<Storage>>,
    delegation: Delegation,
}

fn fixture_with(flags: &[&str]) -> Option<Fixture> {
    fixture_with_quota_fallback(flags, false)
}

fn fixture_with_quota_fallback(flags: &[&str], quota_fallback: bool) -> Option<Fixture> {
    let python = python()?;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo").canonicalize().unwrap_or_else(|_| {
        std::fs::create_dir_all(temp.path().join("repo")).unwrap();
        temp.path().join("repo").canonicalize().unwrap()
    });
    let storage = Arc::new(Mutex::new(Storage::open(&temp.path().join("t.db")).unwrap()));
    let workspace = storage.lock().unwrap().workspace_upsert(&root.to_string_lossy(), &root.to_string_lossy(), "w-test").unwrap();
    let workers = Arc::new(Workers { python: python.clone(), launched: Mutex::default(), quota_fallback });
    let jobs: Arc<Mutex<Option<Engine>>> = Arc::new(Mutex::new(None));
    let heard = jobs.clone();
    let delegation = Delegation::new(workers, move |job| {
        if let Some(engine) = heard.lock().unwrap().as_ref() {
            engine.note_job(job);
        }
    });
    let host = Arc::new(MockHost {
        python,
        flags: flags.iter().map(|flag| flag.to_string()).collect(),
        storage: storage.clone(),
        root,
        workspace_id: workspace.id,
        sessions: Mutex::default(),
        events: Mutex::default(),
        opened: Mutex::default(),
        delegation: Some(delegation.clone()),
        interrupted: Mutex::default(),
    });
    let engine = Engine::new(storage.clone(), Arc::new(Host(host.clone())), Some(delegation.clone()), temp.path().join("data"));
    delegation.add_extension(Arc::new(engine.clone()));
    *jobs.lock().unwrap() = Some(engine.clone());
    engine.start(Duration::from_millis(500));
    Some(Fixture { _temp: temp, host, engine, storage, delegation })
}

impl Fixture {
    /// A goal on a freshly opened session, with milestones whose check is
    /// `true`, so a turn that runs it verifies it.
    async fn goal(&self, milestones: usize) -> (String, LiveSession) {
        self.goal_with(milestones, None).await
    }

    async fn goal_with(&self, milestones: usize, combo: Option<Combo>) -> (String, LiveSession) {
        let live = self.host.launch(None, combo).await.unwrap();
        let storage = self.storage.lock().unwrap();
        let goal = storage
            .odyssey_create(&NewOdyssey { workspace_id: self.host.workspace_id.clone(), session_id: Some(live.row_id.clone()), title: "Write two files".into(), max_continuations: 20, ..Default::default() })
            .unwrap();
        for index in 0..milestones {
            storage.milestone_add(&goal.id, &format!("Write file {}", index + 1), "", CheckKind::Command, Some("true"), None).unwrap();
        }
        (goal.id, live)
    }

    async fn until(&self, goal_id: &str, what: &str, seconds: u64, done: impl Fn(&thingmaker_supervisor::storage::odyssey::OdysseyView) -> bool) -> thingmaker_supervisor::storage::odyssey::OdysseyView {
        let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
        loop {
            let view = self.storage.lock().unwrap().odyssey_view(goal_id).unwrap().unwrap();
            if done(&view) {
                return view;
            }
            if std::time::Instant::now() > deadline {
                let journal: Vec<String> = view.journal.iter().map(|entry| format!("{:?}: {}", entry.kind, entry.summary)).collect();
                panic!("timed out waiting for {what}; state {:?}, runtime {:?}\n{}", view.goal.state, self.engine.runtime(goal_id), journal.join("\n"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_goal_runs_from_its_briefing_to_complete_with_every_milestone_verified() {
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, live) = fixture.goal(2).await;
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let view = fixture.until(&goal_id, "the goal to complete", 60, |view| view.goal.state == OdysseyState::Complete).await;

    assert!(view.milestones.iter().all(|milestone| milestone.state == MilestoneState::Verified), "{:?}", view.milestones.iter().map(|m| m.state).collect::<Vec<_>>());
    assert!(view.milestones.iter().all(|milestone| milestone.check_source == Some(CheckSource::AgentToolResult)), "verified from the turn's own tool results");
    let kinds: Vec<JournalKind> = view.journal.iter().map(|entry| entry.kind).collect();
    assert_eq!(kinds.iter().filter(|kind| **kind == JournalKind::Briefing).count(), 1, "briefed once");
    assert_eq!(kinds.iter().filter(|kind| **kind == JournalKind::Continuation).count(), 2, "one continuation per milestone");
    let briefing = view.journal.iter().find(|entry| entry.kind == JournalKind::Briefing).unwrap();
    assert_eq!(briefing.provider.as_deref(), Some("claude"), "the timeline knows who was prompted");
    assert_eq!(briefing.model.as_deref(), Some("opus"));
    assert!(view.journal.iter().any(|entry| entry.summary == "Every milestone is verified or skipped"));
    assert_eq!(view.goal.continuations_used, 3, "briefing and two continuations, each answered");
    // The mock wrote a file per turn, so the no-progress guard never tripped.
    assert!(std::fs::read_dir(&live.root).unwrap().count() >= 2);
    assert!(fixture.host.events.lock().unwrap().iter().any(|event| matches!(event, EngineEvent::Notify { attention: "done", .. })));
    let row = fixture.storage.lock().unwrap().session_get(&live.row_id).unwrap().unwrap();
    assert_eq!(row.title_overlay.as_deref(), Some("Write two files"), "the session is named after the goal, not its first prompt");
    assert!(fixture.host.events.lock().unwrap().iter().any(|event| matches!(event, EngineEvent::SessionNamed { .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_disconnected_gemini_goal_is_rejected_before_worktree_or_session_creation() {
    let fixture = fixture_with(&[]).expect("Python is required for the Big Thing fixture");
    let goal_id = {
        let storage = fixture.storage.lock().unwrap();
        let row = storage.session_upsert(&fixture.host.workspace_id, "old-gemini", SessionOrigin::Desktop, Provider::Gemini).unwrap();
        storage.odyssey_create(&NewOdyssey { workspace_id: fixture.host.workspace_id.clone(), session_id: Some(row.id), title: "Unsupported goal".into(), max_continuations: 1, isolate: true, ..Default::default() }).unwrap().id
    };
    let error = fixture.engine.start_goal(&goal_id).await.unwrap_err();
    assert!(error.message.contains("Gemini"), "{error:?}");
    let view = fixture.engine.view(&goal_id).unwrap().unwrap();
    assert_eq!(view.goal.state, OdysseyState::Draft);
    assert!(view.goal.worktree_path.is_none());
    assert!(fixture.host.opened.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_gemini_preset_is_rejected_before_opening_an_isolated_goal() {
    let fixture = fixture_with(&[]).expect("Python is required for the Big Thing fixture");
    let goal_id = fixture.storage.lock().unwrap().odyssey_create(&NewOdyssey {
        workspace_id: fixture.host.workspace_id.clone(), title: "Unsupported preset".into(), max_continuations: 1, isolate: true,
        team: Some(json!({"orchestrator":{"provider":"gemini"},"combo":{}})), ..Default::default()
    }).unwrap().id;
    let error = fixture.engine.start_goal(&goal_id).await.unwrap_err();
    assert!(error.message.contains("Gemini"), "{error:?}");
    assert!(fixture.host.opened.lock().unwrap().is_empty());
    assert!(fixture.engine.view(&goal_id).unwrap().unwrap().goal.worktree_path.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unsupported_move_does_not_cancel_the_current_turn() {
    let fixture = fixture_with(&["--slow=30"]).expect("Python is required for the Big Thing fixture");
    let (goal_id, live) = fixture.goal(1).await;
    live.actor.submit_text("still-working", "Keep working").await.unwrap();
    assert_eq!(live.actor.snapshot().await.unwrap().foreground, thingmaker_supervisor::supervisor::TurnPhase::Running);
    let error = fixture.engine.move_goal(&goal_id, thingmaker_supervisor::bigthing::engine::MoveTarget::New { provider: Provider::Gemini }).await.unwrap_err();
    assert!(error.message.contains("Gemini"), "{error:?}");
    assert_eq!(live.actor.snapshot().await.unwrap().foreground, thingmaker_supervisor::supervisor::TurnPhase::Running);
    assert!(fixture.host.opened.lock().unwrap().is_empty());
    live.actor.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_spent_account_parks_the_run_with_its_reset_time_instead_of_blocking_it() {
    let Some(fixture) = fixture_with(&["--limit"]) else { return };
    let (goal_id, _live) = fixture.goal(1).await;
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let view = fixture.until(&goal_id, "the goal to park", 30, |view| view.goal.state == OdysseyState::WaitingUsage).await;
    let wait = view.journal.iter().find(|entry| entry.kind == JournalKind::Wait).unwrap();
    assert!(wait.summary.starts_with("Waiting for usage: the 5-hour window is at 100%"), "{}", wait.summary);
    assert!(wait.detail.as_deref().unwrap().contains("resume at"), "the refusal named its reset");
    assert!(fixture.engine.runtime(&goal_id).resume_at.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quota_fallback_parks_on_the_shared_book_then_moves_without_resuming_the_old_account() {
    let fixture = fixture_with_quota_fallback(&["--hang"], true).expect("Python for the mock ACP peer");
    let (goal_id, old) = fixture.goal(1).await;
    let now = thingmaker_supervisor::delegation::jobs::now_unix_ms();
    let backup = AccountKey::new(Provider::Claude, "backup");
    fixture.delegation.with_quotas(|book| {
        for account in [old.account(), backup.clone()] {
            book.record_refusal(&account, Some("opus"), "shared cooldown".into(), Some(now + 120_000), now).unwrap();
        }
    });
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let waiting = fixture.until(&goal_id, "the shared cooldown to park the goal", 10, |view| view.goal.state == OdysseyState::WaitingUsage).await;
    assert_eq!(waiting.goal.session_id.as_deref(), Some(old.row_id.as_str()));
    assert_eq!(fixture.engine.runtime(&goal_id).resume_at, Some((now + 120_000) as i64));
    assert!(fixture.host.opened.lock().unwrap().is_empty());
    fixture.delegation.with_quotas(|book| book.reset_cooldowns(thingmaker_supervisor::delegation::combo::CooldownScope {
        provider: Some(backup.provider), account_id: Some(backup.id), pool: None,
    }, now + 1).unwrap());
    let moved = fixture.until(&goal_id, "a move to the available account", 15, |view| view.goal.session_id != waiting.goal.session_id).await;
    assert_ne!(moved.goal.state, OdysseyState::Blocked);
    let opened = fixture.host.opened.lock().unwrap();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].account_id.as_deref(), Some("backup"));
    assert_eq!(opened[0].model.as_deref(), Some("opus"));
    assert!(opened[0].resume.is_none(), "must not pass {} to the backup", old.agent_session_id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quota_fallback_off_keeps_the_coordinator_on_its_account() {
    let fixture = fixture_with(&["--hang"]).expect("Python for the mock ACP peer");
    let (goal_id, live) = fixture.goal(1).await;
    let now = thingmaker_supervisor::delegation::jobs::now_unix_ms();
    fixture.delegation.with_quotas(|book| {
        book.record_refusal(&live.account(), Some("opus"), "shared cooldown".into(), None, now).unwrap();
    });
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let goal = fixture.storage.lock().unwrap().odyssey_get(&goal_id).unwrap().unwrap();
    assert_eq!(goal.state, OdysseyState::Running);
    assert_eq!(goal.session_id.as_deref(), Some(live.row_id.as_str()));
    assert!(fixture.host.opened.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_running_goal_whose_session_is_not_open_reopens_it_and_carries_on() {
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, live) = fixture.goal(1).await;
    let resources = thingmaker_supervisor::integrations::member_resources::ResourceSelection {
        skills: vec!["skill:user:test".into()], mcps: vec![], ..Default::default()
    };
    let team = json!({"orchestrator":{"provider":"claude","resources":resources},"combo":{}});
    let edit = thingmaker_supervisor::storage::odyssey::GoalEdit { team: Some(Some(team)), ..Default::default() };
    fixture.storage.lock().unwrap().odyssey_edit_goal(&goal_id, &edit).unwrap();
    // The app restarted: the session is in the record, not open.
    fixture.host.sessions.lock().unwrap().clear();
    let _ = live.actor.stop().await;
    fixture.storage.lock().unwrap().odyssey_set_state(&goal_id, OdysseyState::Running).unwrap();
    let view = fixture.until(&goal_id, "the goal to complete", 60, |view| view.goal.state == OdysseyState::Complete).await;
    let opened = fixture.host.opened.lock().unwrap().clone();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].resources.as_ref(), Some(&resources));
    assert_eq!(opened[0].resume.as_deref(), Some(live.agent_session_id.as_str()), "resumed, not replaced");
    assert!(view.journal.iter().any(|entry| entry.summary == "Reopened the run's session"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_is_asked_of_a_document_and_waits_for_the_user_to_start_it() {
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, _live) = fixture.goal(0).await;
    fixture.storage.lock().unwrap().odyssey_set_plan(&goal_id, Some("roadmap.md"), Some("# Roadmap\n\nWrite two files."), None).unwrap();
    fixture.engine.request_plan(&goal_id).await.unwrap();
    let view = fixture.until(&goal_id, "the plan", 30, |view| view.milestones.len() == 2).await;
    assert_eq!(view.goal.state, OdysseyState::Draft, "a plan out of a document is the user's to start");
    assert_eq!(view.milestones[0].check_spec.as_deref(), Some("true"));
    assert!(view.journal.iter().any(|entry| entry.summary.starts_with("The agent proposed 2 milestones from roadmap.md")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_protocol_tools_answer_from_the_record_and_the_memory_is_shared() {
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, live) = fixture.goal(2).await;
    let caller = Caller::Orchestrator { session: live.handle.clone(), provider: Provider::Claude, root: live.root.clone() };
    let call = |name: &str, arguments: Value| {
        let engine = fixture.engine.clone();
        let caller = caller.clone();
        let name = name.to_string();
        async move { engine.call(&caller, &name, &arguments).expect("an engine tool").await }
    };
    let names: Vec<String> = fixture.engine.tools(&caller).iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"bigthing_report".to_string()) && names.contains(&"memory_write".to_string()));
    let worker = Caller::Worker { orchestrator: live.handle.clone(), provider: Provider::Codex, root: live.root.clone(), name: "luna".into(), job_id: "job-1".into() };
    let worker_tools: Vec<String> = fixture.engine.tools(&worker).iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(worker_tools, ["memory_read", "memory_write", "board"]);

    // Validated on the spot.
    let wrong = call("bigthing_report", json!({"milestone": 9, "status": "complete"})).await;
    assert_eq!(wrong["isError"], true);
    assert!(wrong["content"][0]["text"].as_str().unwrap().contains("the plan has 2"));
    let task = call("bigthing_task", json!({"milestone": 1, "task": 1, "status": "done"})).await;
    assert_eq!(task["isError"], true, "milestone 1 has no tasks");

    // The memory, written by the orchestrator and read by a worker.
    let written = call("memory_write", json!({"kind": "decision", "title": "Files are plain text", "body": "No markdown."})).await;
    assert_eq!(written["isError"], false, "{written}");
    let read = fixture.engine.call(&worker, "memory_read", &json!({"query": "plain"})).unwrap().await;
    assert_eq!(read["structuredContent"]["entries"][0]["title"], "Files are plain text");
    assert_eq!(read["structuredContent"]["entries"][0]["author"], "claude · orchestrator");
    let board = fixture.engine.call(&worker, "board", &json!({})).unwrap().await;
    assert_eq!(board["structuredContent"]["milestones"].as_array().unwrap().len(), 2);

    // A report through the tool is accepted and described.
    let ok = call("bigthing_report", json!({"milestone": 1, "status": "complete", "note": "wrote it"})).await;
    assert_eq!(ok["isError"], false);
    assert!(ok["structuredContent"]["note"].as_str().unwrap().contains("verified by its check: `true` must exit 0"), "{ok}");
    // Recorded the moment it is made, not when the turn ends, and a second
    // milestone in the same turn does not replace the first.
    let second = call("bigthing_report", json!({"milestone": 2, "status": "complete", "note": "both done"})).await;
    assert_eq!(second["isError"], false);
    let view = fixture.storage.lock().unwrap().odyssey_view(&goal_id).unwrap().unwrap();
    assert_eq!(view.milestones.iter().map(|milestone| milestone.state).collect::<Vec<_>>(), [MilestoneState::Reported, MilestoneState::Reported]);
    assert_eq!(view.journal.iter().filter(|entry| entry.kind == JournalKind::Report).count(), 2);
    // A plan is only for a goal that has none; a running one amends.
    let plan = call("bigthing_propose_plan", json!({"milestones": [{"title": "x"}]})).await;
    assert_eq!(plan["isError"], false, "the goal is still a draft: {plan}");
    fixture.storage.lock().unwrap().odyssey_set_state(&goal_id, OdysseyState::Running).unwrap();
    let late = call("bigthing_propose_plan", json!({"milestones": [{"title": "x"}]})).await;
    assert_eq!(late["isError"], true);
    let amend = call("bigthing_amend", json!({"ops": [{"op": "drop", "target": 2}], "reason": "not needed"})).await;
    assert!(amend["structuredContent"]["diff"].as_str().unwrap().contains("− Drop milestone 2 \"Write file 2\" (not needed)"), "{amend}");
    assert!(fixture.delegation.combo(&live.handle).is_some(), "the session leads a team, so it has the tools");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_loads_a_document_into_its_big_thing_tab_instead_of_doing_the_work() {
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (_goal_id, live) = fixture.goal(1).await;
    std::fs::write(live.root.join("plan.md"), "# Plan\n\nWrite two files.").unwrap();
    std::fs::write(live.root.join("notes.json"), "{}").unwrap();

    // A session with no goal: the document waits in its tab for the user.
    let fresh = Caller::Orchestrator { session: "fresh-1".into(), provider: Provider::Claude, root: live.root.clone() };
    let names: Vec<String> = fixture.engine.tools(&fresh).iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"bigthing_load_document".to_string()));
    assert!(fixture.engine.instructions(&fresh).unwrap().contains("bigthing_load_document"));
    let loaded = fixture.engine.call(&fresh, "bigthing_load_document", &json!({"path": "plan.md"})).unwrap().await;
    assert_eq!(loaded["isError"], false, "{loaded}");
    assert!(loaded["structuredContent"]["note"].as_str().unwrap().contains("open the Big Thing tab"), "{loaded}");
    let expected = std::fs::canonicalize(live.root.join("plan.md")).unwrap().to_string_lossy().into_owned();
    assert!(fixture.host.events.lock().unwrap().iter().any(|event| matches!(event, EngineEvent::DocumentLoaded { handle, path } if handle == "fresh-1" && *path == expected)));

    // A session with a goal: the document is new work for it.
    let running = Caller::Orchestrator { session: live.handle.clone(), provider: Provider::Claude, root: live.root.clone() };
    let added = fixture.engine.call(&running, "bigthing_load_document", &json!({"path": expected})).unwrap().await;
    assert!(added["structuredContent"]["note"].as_str().unwrap().contains("new work to add to the goal"), "{added}");

    // Only a document that is there, and is one.
    for (path, says) in [("missing.md", "Write the document first"), ("notes.json", "Markdown or text")] {
        let refused = fixture.engine.call(&fresh, "bigthing_load_document", &json!({"path": path})).unwrap().await;
        assert_eq!(refused["isError"], true);
        assert!(refused["content"][0]["text"].as_str().unwrap().contains(says), "{refused}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nested_fork_reports_back_as_context_held_for_its_parent() {
    let Some(fixture) = fixture_with(&[]) else { return };
    // The mock names every session alike, so the parent is a listed session
    // of its own id, and the live one is the fork under it.
    let fork = fixture.host.launch(None, None).await.unwrap();
    let parent = {
        let storage = fixture.storage.lock().unwrap();
        let parent = storage.session_upsert(&fixture.host.workspace_id, "parent-agent", SessionOrigin::Desktop, Provider::Claude).unwrap();
        storage.session_set_title_overlay(&parent.id, Some("Main work")).unwrap();
        storage.session_set_title_overlay(&fork.row_id, Some("Main work (fork)")).unwrap();
        storage.session_mark_fork(&fork.row_id).unwrap();
        storage.session_set_parent(&fork.row_id, Some(&parent.id)).unwrap();
        parent
    };
    let as_fork = Caller::Orchestrator { session: fork.handle.clone(), provider: Provider::Claude, root: fork.root.clone() };
    let as_other = Caller::Orchestrator { session: "not-nested".into(), provider: Provider::Claude, root: fork.root.clone() };
    let names = |caller: &Caller| fixture.engine.tools(caller).iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(names(&as_fork).contains(&"report_to_parent".to_string()));
    assert!(!names(&as_other).contains(&"report_to_parent".to_string()), "only a nested fork has a parent");
    assert!(fixture.engine.instructions(&as_fork).unwrap().contains("nested under the session it was copied from"));

    let sent = fixture.engine.call(&as_fork, "report_to_parent", &json!({"report": "The flaky test was a race; fixed in auth.rs."})).unwrap().await;
    assert_eq!(sent["isError"], false, "{sent}");
    assert!(sent["structuredContent"]["note"].as_str().unwrap().contains("\"Main work\" gets it with its next message"), "{sent}");
    let held = fixture.storage.lock().unwrap().nested_reports(&parent.id).unwrap();
    assert_eq!((held.len(), held[0].title.as_str()), (1, "Main work (fork)"));
    assert!(fixture.host.events.lock().unwrap().iter().any(|event| matches!(event, EngineEvent::NestedReport { parent_agent_session_id, .. } if parent_agent_session_id == "parent-agent")));

    let refused = fixture.engine.call(&as_other, "report_to_parent", &json!({"report": "x"})).unwrap().await;
    assert_eq!(refused["isError"], true);
    fixture.storage.lock().unwrap().nested_set_reporting(&fork.row_id, false).unwrap();
    let off = fixture.engine.call(&as_fork, "report_to_parent", &json!({"report": "y"})).unwrap().await;
    assert!(off["content"][0]["text"].as_str().unwrap().contains("turned off"), "{off}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn the_runner_hands_ready_tasks_to_workers_in_parallel_and_has_them_reviewed() {
    use thingmaker_supervisor::delegation::WorkerSlot;
    use thingmaker_supervisor::storage::odyssey::{Dispatch, GoalEdit, StepState};
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let team = Combo {
        workers: vec![
            WorkerSlot { name: "luna".into(), provider: Provider::Codex, account_id: None, model: Some("gpt-6-luna".into()), effort: None, capabilities: vec!["code".into()], note: None, prompt: None, resources: None },
            WorkerSlot { name: "sonnet".into(), provider: Provider::Claude, account_id: None, model: None, effort: None, capabilities: vec!["review".into()], note: None, prompt: None, resources: None },
        ],
        native_subagents: false,
        ..Default::default()
    };
    let (goal_id, _live) = fixture.goal_with(1, Some(team)).await;
    {
        let storage = fixture.storage.lock().unwrap();
        storage.odyssey_edit_goal(&goal_id, &GoalEdit { dispatch: Some(Dispatch::Runner), review_tasks: Some(true), ..GoalEdit::default() }).unwrap();
        let milestone = storage.odyssey_view(&goal_id).unwrap().unwrap().milestones[0].id.clone();
        storage.step_add_with(&milestone, "Write the parser", "", &[], Some("code")).unwrap();
        storage.step_add_with(&milestone, "Write the tests", "", &[], Some("code")).unwrap();
    }
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let view = fixture.until(&goal_id, "the goal to complete", 90, |view| view.goal.state == OdysseyState::Complete).await;
    let steps = &view.milestones[0].steps;
    assert!(steps.iter().all(|step| step.state == StepState::Done), "{:?}", steps.iter().map(|step| (step.state, step.note.clone())).collect::<Vec<_>>());
    assert!(steps.iter().all(|step| step.harness.as_deref() == Some("team · Codex")), "both went to the Codex worker");
    assert!(steps.iter().all(|step| step.review.as_deref().is_some_and(|review| review.contains("sonnet"))), "reviewed on the other provider: {:?}", steps.iter().map(|step| step.review.clone()).collect::<Vec<_>>());
    assert_eq!(steps[0].agent_name.as_deref(), Some("1.1-write-the-parser"));
    let journal: Vec<&str> = view.journal.iter().map(|entry| entry.summary.as_str()).collect();
    assert!(journal.iter().any(|summary| summary.starts_with("Gave task 1.1 to luna")));
    assert!(journal.iter().any(|summary| summary.starts_with("Gave task 1.2 to luna")));
    // The orchestrator heard about the tasks in one continuation.
    let continuation = view.journal.iter().find(|entry| entry.kind == JournalKind::Continuation).unwrap();
    assert!(continuation.detail.as_deref().unwrap().contains("The workers finished their tasks"), "{}", continuation.detail.as_deref().unwrap());
    assert_eq!(view.milestones[0].state, MilestoneState::Verified);
}

/// A runner-dispatched goal as a crash leaves it: 1.1 was being worked on by
/// `job-1`, and 1.2 was being reviewed by `job-2`.
async fn crashed_run(fixture: &Fixture) -> (String, LiveSession, [String; 2]) {
    use thingmaker_supervisor::storage::odyssey::{Dispatch, GoalEdit, StepState};
    let worker = |name: &str, provider| thingmaker_supervisor::delegation::WorkerSlot { name: name.into(), provider, account_id: None, model: None, effort: None, capabilities: vec![], note: None, prompt: None, resources: None };
    let team = Combo { workers: vec![worker("luna", Provider::Codex)], ..Default::default() };
    let (goal_id, live) = fixture.goal_with(1, Some(team)).await;
    fixture.delegation.number_jobs_after(5);
    let storage = fixture.storage.lock().unwrap();
    storage.odyssey_edit_goal(&goal_id, &GoalEdit { dispatch: Some(Dispatch::Runner), ..GoalEdit::default() }).unwrap();
    let milestone = storage.odyssey_view(&goal_id).unwrap().unwrap().milestones[0].id.clone();
    let steps = ["Write the parser", "Write the tests"].map(|title| storage.step_add(&milestone, title, "", &[]).unwrap().id);
    storage.step_set_job(&steps[0], Some("job-1")).unwrap();
    storage.step_set_review(&steps[1], Some("reviewing:job-2")).unwrap();
    for step in &steps {
        storage.step_set_state(step, StepState::InProgress, None).unwrap();
    }
    drop(storage);
    (goal_id, live, steps)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_task_and_a_review_nobody_can_relaunch_do_not_hold_the_run() {
    use thingmaker_supervisor::storage::odyssey::StepState;
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, _live, _steps) = crashed_run(&fixture).await;
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let view = fixture.until(&goal_id, "the goal to complete", 60, |view| view.goal.state == OdysseyState::Complete).await;
    let steps = &view.milestones[0].steps;
    assert!(steps[1].review.as_deref().unwrap().starts_with("the review did not finish"), "{:?}", steps[1].review);
    assert_eq!(steps[1].state, StepState::Done);
    assert_eq!(steps[0].job_id, None);
    assert!(view.journal.iter().any(|entry| entry.summary == "Task 1.1 did not finish"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn an_interrupted_task_waits_for_the_person_and_its_replacement_closes_it() {
    use thingmaker_supervisor::{delegation::{JobStatus, JobView, jobs::DelegateArgs}, storage::odyssey::StepState};
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let (goal_id, live, steps) = crashed_run(&fixture).await;
    *fixture.host.interrupted.lock().unwrap() = vec!["job-1".into(), "job-2".into()];
    fixture.engine.start_goal(&goal_id).await.unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !fixture.engine.runtime(&goal_id).last_reason.starts_with("the work on tasks 1.1, 1.2 was cut short") {
        assert!(std::time::Instant::now() < deadline, "{:?}", fixture.engine.runtime(&goal_id));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Relaunched the way the desktop does it, each on its own task.
    for (from, task) in [("job-1", "1.1-write-the-parser: carry on"), ("job-2", "1.2-write-the-tests-review: check it")] {
        let job = fixture.delegation.delegate(&live.handle, DelegateArgs { task: task.into(), ..Default::default() }).unwrap();
        // The earlier job's own end does not touch the task.
        fixture.engine.note_job(&JobView { id: from.into(), status: JobStatus::Failed, error: Some("the worker's process exited".into()), ..job.clone() });
        assert!(fixture.storage.lock().unwrap().step_relink_job(&live.row_id, from, &job.id).unwrap());
    }
    let view = fixture.until(&goal_id, "the goal to complete", 60, |view| view.goal.state == OdysseyState::Complete).await;
    let done = &view.milestones[0].steps;
    assert!(done.iter().all(|step| step.state == StepState::Done), "{done:?}");
    assert_eq!((done[0].id.as_str(), done[0].job_id.as_deref()), (steps[0].as_str(), Some("job-6")));
    assert!(done[1].review.as_deref().unwrap().contains("luna"), "{:?}", done[1].review);
    assert!(!view.journal.iter().any(|entry| entry.summary.contains("did not finish")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_review_loop_sends_the_work_back_and_the_run_waits_for_your_approval() {
    use thingmaker_supervisor::bigthing::flow::ApprovalDecision;
    use thingmaker_supervisor::delegation::WorkerSlot;
    use thingmaker_supervisor::storage::odyssey::{Dispatch, GoalEdit, QuestionState, StepEdit, StepKind, StepState};
    let Some(fixture) = fixture_with(&["--follow-plan"]) else { return };
    let team = Combo {
        workers: vec![WorkerSlot { name: "luna".into(), provider: Provider::Codex, account_id: None, model: Some("gpt-6-luna".into()), effort: None, capabilities: vec!["code".into()], note: None, prompt: None, resources: None }],
        native_subagents: false,
        ..Default::default()
    };
    let (goal_id, live) = fixture.goal_with(1, Some(team)).await;
    {
        let storage = fixture.storage.lock().unwrap();
        storage.odyssey_edit_goal(&goal_id, &GoalEdit { dispatch: Some(Dispatch::Runner), ..GoalEdit::default() }).unwrap();
        let milestone = storage.odyssey_view(&goal_id).unwrap().unwrap().milestones[0].id.clone();
        let write = storage.step_add_with(&milestone, "Write the copy", "", &[], Some("code")).unwrap();
        let review = storage.step_add_with(&milestone, "Review the copy", "", std::slice::from_ref(&write.id), Some("code")).unwrap();
        storage.step_edit(&review.id, &StepEdit { uses: Some(vec![write.id.clone()]), loop_to: Some(write.id.clone()), loop_limit: Some(3), ..StepEdit::default() }).unwrap();
        let sign_off = storage.step_add(&milestone, "Your sign-off", "", std::slice::from_ref(&review.id)).unwrap();
        storage.step_edit(&sign_off.id, &StepEdit { kind: Some(StepKind::Approval), uses: Some(vec![write.id]), ..StepEdit::default() }).unwrap();
    }
    fixture.engine.start_goal(&goal_id).await.unwrap();

    // The review asks for changes once, the copy is written again, the review
    // approves, and the run stops at the user's sign-off.
    let view = fixture.until(&goal_id, "the sign-off to wait for the user", 90, |view| view.milestones[0].steps[2].state == StepState::InProgress).await;
    let steps = &view.milestones[0].steps;
    assert_eq!((steps[0].round, steps[1].round), (2, 2), "both went round again");
    assert_eq!(steps[0].feedback.as_deref(), Some("make it shorter"));
    assert_eq!(steps[1].state, StepState::Done);
    assert!(view.journal.iter().any(|entry| entry.summary == "Task 1.2 sent the work back to task 1.1 (round 2)"));
    let tasks: Vec<String> = fixture.delegation.jobs(&live.handle).into_iter().map(|job| job.task).collect();
    assert!(tasks.iter().any(|task| task.starts_with("1.2-review-the-copy") && task.contains("Result of task 1.1 (\"Write the copy\")")), "the review was given the copy: {tasks:?}");
    assert!(tasks.iter().any(|task| task.starts_with("1.1-write-the-copy") && task.contains("sent back with: make it shorter")), "the rewrite was told why: {tasks:?}");
    let question = fixture.storage.lock().unwrap().question_list(&goal_id, 10).unwrap().into_iter().find(|question| question.step_id.as_deref() == Some(steps[2].id.as_str())).expect("an approval question");
    assert_eq!(question.state, QuestionState::Open);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let waiting = fixture.storage.lock().unwrap().odyssey_view(&goal_id).unwrap().unwrap();
    assert_ne!(waiting.goal.state, OdysseyState::Complete, "nothing completes past the user's approval");

    fixture.engine.decide_approval(&goal_id, &question.id, ApprovalDecision::Approve, Some("ship it")).await.unwrap();
    let view = fixture.until(&goal_id, "the goal to complete", 60, |view| view.goal.state == OdysseyState::Complete).await;
    assert_eq!(view.milestones[0].steps[2].result.as_deref(), Some("ship it"));
    assert_eq!(view.milestones[0].state, MilestoneState::Verified);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_run_still_takes_the_plan_change_the_agent_made_when_its_turn_ends() {
    let Some(fixture) = fixture_with(&[]) else { return };
    let (goal_id, live) = fixture.goal(2).await;
    fixture.storage.lock().unwrap().odyssey_set_state(&goal_id, OdysseyState::Paused).unwrap();
    // The user asks for the change in the conversation of a paused run, and
    // the agent makes it through the tool.
    let caller = Caller::Orchestrator { session: live.handle.clone(), provider: Provider::Claude, root: live.root.clone() };
    let amend = fixture.engine.call(&caller, "bigthing_amend", &json!({"ops": [{"op": "drop", "target": 2}], "reason": "not needed"})).unwrap().await;
    assert_eq!(amend["isError"], false, "{amend}");
    // The held run's session was not watched; the call has it watched.
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(live.actor.submit_text("turn-1", "Drop the second milestone").await.is_ok());
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let changes = fixture.storage.lock().unwrap().plan_change_list(&goal_id, 10).unwrap();
        if let Some(change) = changes.first() {
            // A change to what a milestone is waits for the user, as it would
            // in a running goal; it is no longer dropped on the floor.
            assert_eq!(change.state, PlanChangeState::Proposed);
            assert!(change.summary.contains("Drop milestone 2"), "{}", change.summary);
            break;
        }
        assert!(std::time::Instant::now() < deadline, "the change made in a paused run's turn was never recorded");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let view = fixture.storage.lock().unwrap().odyssey_view(&goal_id).unwrap().unwrap();
    assert_eq!(view.goal.state, OdysseyState::Paused, "a held run stays held");
    assert_eq!(view.goal.continuations_used, 0, "nothing is charged while it is held");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_session_changes_the_main_sessions_goal_and_the_main_session_is_told() {
    let Some(fixture) = fixture_with(&[]) else { return };
    let (goal_id, live) = fixture.goal(2).await;
    fixture.storage.lock().unwrap().odyssey_set_state(&goal_id, OdysseyState::Running).unwrap();
    fixture.engine.link_side("side-1", &live.handle);
    let side = Caller::Orchestrator { session: "side-1".into(), provider: Provider::Claude, root: live.root.clone() };

    // Milestones are the main session's to report.
    let report = fixture.engine.call(&side, "bigthing_report", &json!({"milestone": 1, "status": "complete"})).unwrap().await;
    assert_eq!(report["isError"], true);
    assert!(report["content"][0]["text"].as_str().unwrap().contains("side conversation"), "{report}");

    // A plan change lands at once — no turn of the run's to wait for.
    let amend = fixture.engine.call(&side, "bigthing_amend", &json!({"ops": [{"op": "add", "title": "Write a third file", "after": "end"}]})).unwrap().await;
    assert_eq!(amend["isError"], false, "{amend}");
    assert!(amend["structuredContent"]["note"].as_str().unwrap().contains("main session is told"), "{amend}");
    let changes = fixture.storage.lock().unwrap().plan_change_list(&goal_id, 10).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].state, PlanChangeState::Proposed, "adding a milestone waits for the user under the default");

    // The main session had no turn running to steer it into, so it waits for
    // the next prompt the main session gets.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let notes = loop {
        let notes = fixture.engine.take_main_notes(&live.handle);
        if !notes.is_empty() || std::time::Instant::now() > deadline {
            break notes;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with("[From the side transcript] The Big Thing plan was proposed for a change"), "{}", notes[0]);
    assert!(!notes[0].contains('\n'), "a note is one line: {}", notes[0]);

    // Unlinked, the same caller is just a session with no goal.
    fixture.engine.unlink_side("side-1");
    let after = fixture.engine.call(&side, "bigthing_amend", &json!({"ops": [{"op": "drop", "target": 1}]})).unwrap().await;
    assert_eq!(after["isError"], true);
}

