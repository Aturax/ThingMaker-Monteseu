//! The quota fallback between two real Claude accounts of the user's own. The
//! first account is only marked spent in this test's memory; the job must
//! then run on the second one, and return to the first once the mark is
//! lifted. Spends two very small turns, so it only runs when asked:
//!
//! ```text
//! THINGMAKER_REAL_FALLBACK=1 THINGMAKER_SECOND_CLAUDE=<settings folder of the second account> \
//!   cargo test -p thingmaker-supervisor --test real_quota_fallback -- --nocapture
//! ```
//!
//! What it does not prove: how a real refusal reads. That needs an account
//! that is really spent.

use std::{path::PathBuf, sync::{Arc, Mutex}, time::Duration};

use thingmaker_supervisor::{
    DesktopError,
    acp::LaunchTarget,
    agents::{PermissionStance, Provider, claude::launch::{ClaudeLaunchOptions, locate_adapter}},
    delegation::{
        AccountKey, Combo, Delegation, JobStatus, WorkerLauncher, WorkerSlot, WorkerSpec,
        combo::CooldownScope,
        jobs::{BoxFuture, DelegateArgs, now_unix_ms},
    },
    quota_fallback::{Candidate, Wanted},
    supervisor::{AgentLaunch, SessionActor, SessionActorConfig},
};

struct TwoAccounts {
    second: PathBuf,
    launched: Mutex<Vec<String>>,
}

impl WorkerLauncher for TwoAccounts {
    fn quota_fallback_enabled(&self) -> bool { true }

    fn quota_candidates(&self, wanted: &Wanted) -> BoxFuture<Vec<Candidate>> {
        let provider = wanted.provider;
        Box::pin(async move { ["default", "second"].map(|id| Candidate { account: AccountKey::new(provider, id), subscription_confirmed: true }).to_vec() })
    }

    fn launch(&self, spec: WorkerSpec) -> BoxFuture<Result<SessionActor, DesktopError>> {
        self.launched.lock().unwrap().push(spec.account.id.clone());
        let home = PathBuf::from(std::env::var("HOME").expect("HOME"));
        let (node, script) = locate_adapter(&home, None, std::env::var("THINGMAKER_CLAUDE_ACP").ok()).expect("claude-agent-acp is installed");
        let mut options = ClaudeLaunchOptions::new(&spec.root, node.clone(), vec![script.to_string_lossy().into_owned()]);
        options.model = spec.slot.model.clone();
        options.permission_mode = PermissionStance::ReadOnly;
        options.config_dir = (spec.account.id == "second").then(|| self.second.clone());
        let mut config = SessionActorConfig::new(LaunchTarget::executable(node), AgentLaunch::Claude(options));
        config.account_id = Some(spec.account.id);
        Box::pin(async move { SessionActor::open(config).await })
    }

    fn released(&self, _worker_handle: &str) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_spent_account_hands_its_job_to_the_other_and_takes_the_next_once_back() {
    if std::env::var("THINGMAKER_REAL_FALLBACK").as_deref() != Ok("1") {
        eprintln!("set THINGMAKER_REAL_FALLBACK=1 to spend two real turns; skipping");
        return;
    }
    let second = PathBuf::from(std::env::var("THINGMAKER_SECOND_CLAUDE").expect("THINGMAKER_SECOND_CLAUDE"));
    let launcher = Arc::new(TwoAccounts { second, launched: Mutex::default() });
    let delegation = Delegation::new(launcher.clone(), |_| {});
    let dir = tempfile::tempdir().unwrap();
    let slot = WorkerSlot { name: "haiku".into(), provider: Provider::Claude, account_id: None, model: Some("haiku".into()), effort: None, capabilities: vec!["fast".into()], note: None, prompt: None, resources: None };
    delegation.register("lead", Provider::Claude, dir.path().to_path_buf(), Combo { workers: vec![slot], ..Combo::default() });
    let now = now_unix_ms();
    delegation.with_quotas(|book| book.record_refusal(&AccountKey::new(Provider::Claude, "default"), Some("haiku"), "test".into(), Some(now + 3_600_000), now).unwrap());

    for expected in ["second", "default"] {
        let args = DelegateArgs { task: "Reply with exactly the word OK and nothing else. Do not use any tools.".into(), worker: Some("haiku".into()), ..Default::default() };
        let job = delegation.delegate("lead", args).unwrap();
        let job = delegation.await_jobs("lead", &[job.id], Duration::from_secs(180), false).await.unwrap().remove(0);
        eprintln!("{expected}: {:?} · fallback {:?} · error {:?}", job.status, job.fallback, job.error);
        assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
        assert_eq!(launcher.launched.lock().unwrap().last().unwrap(), expected);
        delegation.with_quotas(|book| book.reset_cooldowns(CooldownScope::default(), now_unix_ms()).unwrap());
    }
    delegation.release("lead").await;
}
