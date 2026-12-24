//! Unfinished team jobs, kept on disk.
//!
//! The delegation service holds jobs in memory: closing ThingMaker (or its
//! session) used to lose the ones under way, together with a pending choice
//! about a spent quota, without a word. Each job is written here when it is
//! given out and removed when it ends. Whatever is left belongs to a worker
//! that was cut short, and the person is offered to relaunch or discard it.
//! Nothing is relaunched by itself: that spends quota and may touch files.

use std::{
    collections::HashSet,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use thingmaker_supervisor::{
    DesktopError, SessionHandle,
    agents::Provider,
    delegation::{
        Delegation, JobView,
        jobs::{CALLED_OFF, DelegateArgs, JobStatus, SESSION_ENDED, job_number},
    },
    storage::{settings::GLOBAL_SCOPE, workspaces::ArchiveState},
    supervisor::chat_quota::continued_by,
};

use super::{
    CommandResult,
    delegation::{delegation, row_id},
};
use crate::state::AppState;

/// The list of interrupted jobs changed; the renderer asks for it again.
pub const INTERRUPTED_JOBS_EVENT: &str = "thingmaker://interrupted-jobs";
const OPEN_JOBS_KEY: &str = "openJobs";
/// The highest job number ever used: names are not given out twice.
const LAST_NUMBER_KEY: &str = "lastJobNumber";
/// A failed job is kept this long before it is forgotten. When Windows shuts
/// down it kills the workers first, and that must not read as their failure.
const FAILURE_GRACE: Duration = Duration::from_secs(20);
/// How much of an earlier job a relaunched follow-up is told.
const CONTEXT_CHARS: usize = 4_000;

/// Added to a relaunched task, once.
const RELAUNCH_NOTE: &str = "[Relaunched by ThingMaker] An earlier worker was given this task and was cut short, so part of it may already be done. Check what is in the workspace first (the files, and git status and diff where there is a repository) and carry on from there. Do not repeat or undo work that is already there.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenJob {
    id: String,
    /// The orchestrator's desktop row, which outlives its attachments.
    row_id: String,
    job_id: String,
    worker: String,
    provider: Provider,
    request: DelegateArgs,
    /// What the job it followed was asked and answered: a fresh worker has
    /// not got that conversation.
    #[serde(default)]
    follows: Option<String>,
    started_at_unix_ms: u64,
    /// Still under way in this process. Never written: read back from disk,
    /// a job's worker is gone.
    #[serde(skip)]
    live: bool,
    /// Being given out again. Never written: should ThingMaker crash before
    /// its replacement is saved, it is still an interrupted job.
    #[serde(skip)]
    relaunching: bool,
}

impl OpenJob {
    /// What a new worker is asked to do in its place.
    fn relaunch(&self) -> DelegateArgs {
        let mut args = DelegateArgs { continue_job: None, ..self.request.clone() };
        if let Some(follows) = &self.follows {
            args.task.push_str(&format!("\n\nThis was a follow-up to an earlier task:\n{follows}"));
        }
        if !args.task.contains(RELAUNCH_NOTE) {
            args.task.push_str(&format!("\n\n{RELAUNCH_NOTE}"));
        }
        args
    }

    /// Interrupted, and nobody is on it again yet.
    fn waiting(&self) -> bool {
        !self.live && !self.relaunching
    }
}

fn clip(text: &str) -> String {
    text.chars().take(CONTEXT_CHARS).collect()
}

#[derive(Default)]
pub struct OpenJobs {
    entries: Mutex<Vec<OpenJob>>,
    last_number: Mutex<u64>,
    /// Jobs that could not be saved, so each is logged once.
    unsaved: Mutex<HashSet<String>>,
    frozen: AtomicBool,
}

impl OpenJobs {
    fn entries(&self) -> MutexGuard<'_, Vec<OpenJob>> {
        self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reads what earlier runs left, and returns the highest job number they
    /// used.
    pub fn load(&self, state: &AppState) -> u64 {
        let kept: Vec<serde_json::Value> = state.with_storage(|s| s.setting_get(OPEN_JOBS_KEY, GLOBAL_SCOPE)).unwrap_or_else(|error| {
            tracing::warn!(%error, "the unfinished jobs of the last run could not be read");
            None
        }).unwrap_or_default();
        let used = state.with_storage(|s| s.setting_get::<u64>(LAST_NUMBER_KEY, GLOBAL_SCOPE)).unwrap_or_else(|error| {
            tracing::warn!(%error, "the last job number could not be read");
            None
        });
        // Data from before that number was kept has only the jobs' own.
        let last = kept.iter().filter_map(|job| job_number(job["jobId"].as_str()?)).chain(used).max().unwrap_or(0);
        *self.last_number.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = last;
        // One by one: an entry that cannot be read does not take the rest with it.
        *self.entries() = kept.into_iter().filter_map(|job| {
            let id = job["jobId"].as_str().unwrap_or("?").to_string();
            serde_json::from_value(job).inspect_err(|error| tracing::warn!(%error, job = id, "an unfinished job of the last run could not be read")).ok()
        }).collect();
        last
    }

    /// Remembers a job's number as used.
    fn note_number(&self, state: &AppState, job_id: &str) {
        let Some(number) = job_number(job_id) else { return };
        let mut last = self.last_number.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if number <= *last {
            return;
        }
        *last = number;
        if let Err(error) = state.with_storage(|s| s.setting_set(LAST_NUMBER_KEY, GLOBAL_SCOPE, &number)) {
            tracing::warn!(%error, "the last job number was not saved; a restart could use it again");
        }
    }

    /// ThingMaker is quitting: jobs that fail from now on were cut short.
    pub fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    fn quitting(&self) -> bool {
        self.frozen.load(Ordering::SeqCst)
    }

    /// Changes the list and writes it, under one lock so writes keep their order.
    fn change<T>(&self, state: &AppState, change: impl FnOnce(&mut Vec<OpenJob>) -> T) -> T {
        let mut entries = self.entries();
        let result = change(&mut entries);
        save(state, &entries, None);
        result
    }

    /// Gives a conversation's jobs to the one that took over from it, whatever
    /// state they are in.
    pub fn move_row(&self, state: &AppState, from: &str, to: &str) {
        if self.entries().iter().any(|entry| entry.row_id == from) {
            self.change(state, |entries| entries.iter_mut().filter(|entry| entry.row_id == from).for_each(|entry| entry.row_id = to.into()));
        }
    }

    /// The same for conversations that changed account by themselves. The hop
    /// leaves its own durable link, so one missed before a restart is found.
    fn follow_hops(&self, state: &AppState) {
        let rows: HashSet<String> = self.entries().iter().map(|entry| entry.row_id.clone()).collect();
        for from in rows {
            let to = state.with_storage(|s| {
                let mut row = s.session_get(&from)?;
                let mut passed = HashSet::new();
                while let Some(current) = &row
                    && current.archive_state == ArchiveState::Archived
                    && passed.insert(current.id.clone())
                    && let Some(next) = continued_by(s, current)?
                {
                    row = s.session_get(&next)?;
                }
                Ok::<_, thingmaker_supervisor::storage::StorageError>(row.map(|row| row.id))
            });
            match to {
                Ok(Some(to)) if to != from => self.move_row(state, &from, &to),
                Ok(_) => {}
                Err(error) => tracing::warn!(%error, "could not see whether a conversation with unfinished jobs changed account"),
            }
        }
    }

    /// Whether this conversation's job was cut short and waits for the person,
    /// or is about to because ThingMaker is quitting. One whose conversation
    /// is archived is not shown, so nobody is waited for.
    pub fn is_interrupted(&self, state: &AppState, row_id: &str, job_id: &str) -> bool {
        let quitting = self.quitting();
        self.entries().iter().any(|entry| entry.row_id == row_id && entry.job_id == job_id && (!entry.live || quitting))
            && state.with_storage(|s| s.session_get(row_id)).ok().flatten().is_some_and(|row| row.archive_state == ArchiveState::Active)
    }

    /// Adds a job given out, in the same write that drops the interrupted one
    /// it replaces (`replaces`, or the one its request was made from) and puts
    /// it on the Big Thing task that one had. A job that has ended meanwhile is
    /// not added, or its entry would never go. Says whether it was added as
    /// already interrupted.
    fn add(&self, state: &AppState, service: &Delegation, orchestrator: &str, mut entry: OpenJob, replaces: Option<&str>) -> bool {
        let quitting = self.quitting();
        let job_id = entry.job_id.clone();
        let mut entries = self.entries();
        let replaced = entries.iter().position(|old| {
            old.relaunching && replaces.map_or_else(|| old.row_id == entry.row_id && old.relaunch() == entry.request, |id| old.id == id)
        }).map(|at| entries.remove(at));
        let mut interrupted = false;
        if entries.iter().all(|other| other.job_id != job_id) {
            let live = match service.job(orchestrator, &job_id).map(|job| fate(&job, quitting)) {
                Ok(Fate::Keep | Fate::CutShort) => Some(true),
                Ok(Fate::Forget | Fate::ForgetSoon) => None,
                // Its session was closed, and its jobs went with it.
                Ok(Fate::Interrupted) | Err(_) => Some(false),
            };
            if let Some(live) = live {
                interrupted = !live;
                entry.live = live;
                entries.push(entry);
            }
        }
        save(state, &entries, replaced.as_ref().map(|old| (old, job_id.as_str())));
        interrupted
    }

    /// Applies the end of a job to its entry, all but what waits.
    fn end(&self, state: &AppState, job: &JobView) -> Fate {
        let fate = fate(job, self.quitting());
        match fate {
            Fate::Interrupted => self.change(state, |entries| entries.iter_mut().filter(|entry| entry.live && entry.job_id == job.id).for_each(|entry| entry.live = false)),
            Fate::Forget => forget(state, &job.id),
            Fate::Keep | Fate::CutShort | Fate::ForgetSoon => {}
        }
        fate
    }

    /// Marks interrupted jobs as being given out again, so pressing twice
    /// does not start the same work twice.
    fn begin_relaunch(&self, row: &str, ids: &[String]) -> Vec<OpenJob> {
        self.entries().iter_mut().filter(|entry| entry.waiting() && entry.row_id == row && ids.contains(&entry.id)).map(|entry| {
            entry.relaunching = true;
            entry.clone()
        }).collect()
    }
}

/// Writes the list and, where a job replaced another, the Big Thing task that
/// follows it: both or neither, so a crash never leaves them apart.
fn save(state: &AppState, entries: &[OpenJob], replaced: Option<(&OpenJob, &str)>) {
    let saved = state.with_storage(|s| s.atomically(|s| {
        s.setting_set(OPEN_JOBS_KEY, GLOBAL_SCOPE, &entries)?;
        if let Some((old, new)) = replaced {
            s.step_relink_job(&old.row_id, &old.job_id, new)?;
        }
        Ok(())
    }));
    if let Err(error) = saved {
        tracing::warn!(%error, "the unfinished jobs were not saved; a restart would lose them");
    }
}

/// A Big Thing run went on in another session: the jobs its tasks are at go
/// there too, and the conversation's others stay.
pub fn follow_goal(app: &AppHandle, goal_id: &str) {
    let Some(state) = app.try_state::<AppState>() else { return };
    move_goal(&state, goal_id);
    let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
}

fn move_goal(state: &AppState, goal_id: &str) {
    let found = state.with_storage(|s| Ok::<_, thingmaker_supervisor::storage::StorageError>((s.odyssey_open_jobs(goal_id)?, s.odyssey_view(goal_id)?.and_then(|view| view.goal.session_id))));
    let (jobs, to) = match found {
        Ok((jobs, Some(to))) => (jobs, to),
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(%error, "the unfinished jobs of a moved run stay with its earlier session");
            return;
        }
    };
    if state.open_jobs.entries().iter().any(|entry| entry.row_id != to && jobs.contains(&entry.job_id)) {
        state.open_jobs.change(state, |entries| entries.iter_mut().filter(|entry| jobs.contains(&entry.job_id)).for_each(|entry| entry.row_id.clone_from(&to)));
    }
}

/// How a change to a job this process gave out affects its entry.
#[derive(Debug, PartialEq, Eq)]
enum Fate {
    Keep,
    /// Its session was closed under it.
    Interrupted,
    /// ThingMaker is quitting and took its worker down: the entry stays.
    CutShort,
    Forget,
    /// Forgotten unless ThingMaker is itself on its way out.
    ForgetSoon,
}

fn fate(job: &JobView, quitting: bool) -> Fate {
    match job.status {
        status if !status.is_finished() => Fate::Keep,
        JobStatus::Failed if quitting => Fate::CutShort,
        // Stopping a worker cancels its turn: only a job called off by name
        // is one nobody wants any more.
        JobStatus::Cancelled if quitting && job.error.as_deref() != Some(CALLED_OFF) => Fate::CutShort,
        JobStatus::Cancelled if job.error.as_deref() == Some(SESSION_ENDED) => Fate::Interrupted,
        JobStatus::Failed => Fate::ForgetSoon,
        _ => Fate::Forget,
    }
}

/// Follows a job. Called for every change to every job, so the usual case,
/// a known job still under way, costs one look at the list.
pub fn note(app: &AppHandle, job: &JobView) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let jobs = &state.open_jobs;
    jobs.note_number(&state, &job.id);
    // A chat message's job is an answer to a message, not work given out.
    if job.chat {
        return;
    }
    let known = jobs.entries().iter().any(|entry| entry.live && entry.job_id == job.id);
    match (job.status.is_finished(), known) {
        (false, false) => {
            let Some(service) = state.delegation.get() else { return };
            // Ultra-Review pins its reviewers and has its own resume.
            let Some(request) = service.request(&job.id).filter(|request| !request.pinned) else { return };
            let Some(row_id) = row_id(&state, &job.orchestrator) else {
                if jobs.unsaved.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(job.id.clone()) {
                    tracing::warn!(job = job.id, "a job's session has no desktop record, so the job is not saved; a restart would lose it");
                }
                return;
            };
            let follows = job.continues.as_deref().and_then(|id| service.job(&job.orchestrator, id).ok()).map(|previous| {
                format!("{}\n\nIts worker reported:\n{}", clip(&previous.task), clip(previous.result.as_deref().unwrap_or("(nothing)")))
            });
            let entry = OpenJob {
                id: uuid::Uuid::new_v4().simple().to_string(),
                row_id,
                job_id: job.id.clone(),
                worker: job.worker.clone(),
                provider: job.provider,
                request,
                follows,
                started_at_unix_ms: job.started_at_unix_ms,
                live: true,
                relaunching: false,
            };
            if jobs.add(&state, service, &job.orchestrator, entry, None) {
                let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
            }
        }
        (true, true) => match jobs.end(&state, job) {
            Fate::Interrupted => {
                let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
            }
            Fate::ForgetSoon => {
                let (app, id) = (app.clone(), job.id.clone());
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(FAILURE_GRACE).await;
                    if let Some(state) = app.try_state::<AppState>()
                        && !state.open_jobs.quitting()
                    {
                        forget(&state, &id);
                    }
                });
            }
            Fate::Keep | Fate::CutShort | Fate::Forget => {}
        },
        _ => {}
    }
}

fn forget(state: &AppState, job_id: &str) {
    state.open_jobs.change(state, |entries| entries.retain(|entry| !(entry.live && entry.job_id == job_id)));
}

/// An interrupted job, with where to find its conversation.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedJob {
    id: String,
    job_id: String,
    worker: String,
    provider: Provider,
    task: String,
    started_at_unix_ms: u64,
    workspace_id: String,
    agent_session_id: String,
    title: Option<String>,
}

#[tauri::command]
pub fn interrupted_jobs(state: State<'_, AppState>) -> CommandResult<Vec<InterruptedJob>> {
    interrupted(&state)
}

/// Every interrupted job whose conversation still exists, oldest first.
/// An archived conversation's are kept but not shown.
fn interrupted(state: &AppState) -> CommandResult<Vec<InterruptedJob>> {
    state.open_jobs.follow_hops(state);
    let waiting: Vec<OpenJob> = state.open_jobs.entries().iter().filter(|entry| entry.waiting()).cloned().collect();
    let mut gone = Vec::new();
    let mut shown = Vec::new();
    for job in waiting {
        let Some(row) = state.with_storage(|s| s.session_get(&job.row_id)).map_err(super::storage_error)? else {
            gone.push(job.id);
            continue;
        };
        if row.archive_state != ArchiveState::Active {
            continue;
        }
        shown.push(InterruptedJob {
            id: job.id,
            job_id: job.job_id,
            worker: job.worker,
            provider: job.provider,
            task: job.request.task,
            started_at_unix_ms: job.started_at_unix_ms,
            workspace_id: row.workspace_id,
            agent_session_id: row.agent_session_id,
            title: row.title_overlay.or(row.auto_title).filter(|title| !title.trim().is_empty()),
        });
    }
    if !gone.is_empty() {
        state.open_jobs.change(state, |entries| entries.retain(|entry| !gone.contains(&entry.id)));
    }
    Ok(shown)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterruptedRelaunchRequest {
    /// The orchestrator's live session.
    pub handle: SessionHandle,
    pub ids: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Relaunched {
    id: String,
    /// The name the job had, as its coordinator remembers it.
    earlier_job_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    job: Option<JobView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Gives interrupted jobs out again, to new workers. One that cannot start
/// stays on the list with the reason.
#[tauri::command]
pub async fn interrupted_jobs_relaunch(request: InterruptedRelaunchRequest, app: AppHandle, state: State<'_, AppState>) -> CommandResult<Vec<Relaunched>> {
    let service = delegation(&state)?;
    let row = row_id(&state, &request.handle.id).ok_or_else(|| DesktopError::not_ready("This session has no desktop record."))?;
    service.refresh_start_checks(&request.handle.id).await;
    let answers = relaunch(&state, service, &request.handle.id, &row, &request.ids);
    let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
    Ok(answers)
}

fn relaunch(state: &AppState, service: &Delegation, orchestrator: &str, row: &str, ids: &[String]) -> Vec<Relaunched> {
    let jobs = &state.open_jobs;
    jobs.follow_hops(state);
    jobs.begin_relaunch(row, ids).into_iter().map(|entry| {
        let (id, earlier_job_id) = (entry.id.clone(), entry.job_id.clone());
        let request = entry.relaunch();
        let (job, error) = match service.delegate(orchestrator, request.clone()) {
            Ok(job) => {
                // `note` has normally done this by now, before `delegate`
                // answered. Where it could not, the old entry still goes only
                // with its replacement saved.
                let replacement = OpenJob {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    row_id: entry.row_id,
                    job_id: job.id.clone(),
                    worker: job.worker.clone(),
                    provider: job.provider,
                    request,
                    follows: None,
                    started_at_unix_ms: job.started_at_unix_ms,
                    live: true,
                    relaunching: false,
                };
                jobs.add(state, service, orchestrator, replacement, Some(&id));
                (Some(job), None)
            }
            Err(error) => {
                jobs.entries().iter_mut().filter(|other| other.id == id).for_each(|other| other.relaunching = false);
                (None, Some(error))
            }
        };
        Relaunched { id, earlier_job_id, job, error }
    }).collect()
}

#[tauri::command]
pub fn interrupted_jobs_discard(ids: Vec<String>, app: AppHandle, state: State<'_, AppState>) -> CommandResult<()> {
    state.open_jobs.change(&state, |entries| entries.retain(|entry| !entry.waiting() || !ids.contains(&entry.id)));
    let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(task: &str) -> OpenJob {
        OpenJob {
            id: "a".into(),
            row_id: "row".into(),
            job_id: "job-3".into(),
            worker: "Coder".into(),
            provider: Provider::Codex,
            request: DelegateArgs { task: task.into(), worker: Some("Coder".into()), files: vec!["src/a.rs".into()], continue_job: Some("job-1".into()), ..Default::default() },
            follows: None,
            started_at_unix_ms: 1,
            live: true,
            relaunching: false,
        }
    }

    fn state(temp: &tempfile::TempDir) -> AppState {
        AppState::initialize(&temp.path().join("data"), None).unwrap()
    }

    /// What a ThingMaker started now would find: ids of the jobs kept.
    fn on_disk(state: &AppState) -> Vec<String> {
        let kept: Vec<OpenJob> = state.with_storage(|s| s.setting_get(OPEN_JOBS_KEY, GLOBAL_SCOPE)).unwrap().unwrap_or_default();
        kept.into_iter().map(|job| job.job_id).collect()
    }

    /// Workers that never get as far as starting.
    struct Idle;
    impl thingmaker_supervisor::delegation::WorkerLauncher for Idle {
        fn launch(&self, _: thingmaker_supervisor::delegation::WorkerSpec) -> thingmaker_supervisor::delegation::jobs::BoxFuture<Result<thingmaker_supervisor::supervisor::SessionActor, DesktopError>> {
            Box::pin(std::future::pending())
        }
        fn released(&self, _: &str) {}
    }

    fn team(temp: &tempfile::TempDir, on_change: impl Fn(&JobView) + Send + Sync + 'static) -> Delegation {
        let service = Delegation::new(std::sync::Arc::new(Idle), on_change);
        let combo = serde_json::from_value(serde_json::json!({ "workers": [{ "name": "Coder", "provider": "codex" }] })).unwrap();
        service.register("lead", Provider::Claude, temp.path().into(), combo);
        service
    }

    fn ended(view: &JobView, status: JobStatus, error: Option<&str>) -> JobView {
        JobView { status, error: error.map(str::to_string), ..view.clone() }
    }

    #[test]
    fn a_job_read_back_from_disk_is_interrupted_and_whole() {
        let job = open(&"long task ".repeat(500));
        let read: OpenJob = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
        assert!(!read.live, "its worker did not survive the restart");
        assert_eq!(read, OpenJob { live: false, ..job });
    }

    #[test]
    fn unfinished_jobs_are_listed_after_a_restart_and_finished_ones_are_not() {
        use thingmaker_supervisor::storage::workspaces::SessionOrigin;
        let temp = tempfile::tempdir().unwrap();
        let start = || state(&temp);
        let state = start();
        let project = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let row = state.with_storage(|s| s.session_upsert(&project.id, "thread", SessionOrigin::Desktop, Provider::Claude)).unwrap();
        let entry = |id: &str, job_id: &str, row_id: &str| OpenJob { id: id.into(), job_id: job_id.into(), row_id: row_id.into(), ..open("Fix it") };
        state.open_jobs.change(&state, |entries| {
            entries.extend([entry("a", "job-3", &row.id), entry("b", "job-4", &row.id), entry("c", "job-2", "deleted")]);
        });
        assert!(interrupted(&state).unwrap().is_empty(), "their workers are still at it");
        forget(&state, "job-4");
        drop(state);

        let state = start();
        assert_eq!(state.open_jobs.load(&state), 3, "new jobs are numbered after these");
        let listed = interrupted(&state).unwrap();
        assert_eq!(listed.iter().map(|job| job.id.as_str()).collect::<Vec<_>>(), ["a"]);
        assert_eq!((listed[0].agent_session_id.as_str(), listed[0].task.as_str()), ("thread", "Fix it"));
        state.with_storage(|s| s.session_set_archive(&row.id, ArchiveState::Archived)).unwrap();
        assert!(interrupted(&state).unwrap().is_empty());
        drop(state);

        let state = start();
        state.open_jobs.load(&state);
        assert_eq!(state.open_jobs.entries().len(), 1, "an archived one is kept, a deleted conversation's is not");
    }

    #[tokio::test]
    async fn a_relaunched_job_stays_on_disk_until_its_replacement_is_there() {
        let temp = tempfile::tempdir().unwrap();
        let state = std::sync::Arc::new(state(&temp));
        // What a crash inside `delegate` would leave.
        let during = std::sync::Arc::new(Mutex::new(Vec::new()));
        let service = team(&temp, {
            let (state, during) = (state.clone(), during.clone());
            move |_| during.lock().unwrap().push(on_disk(&state))
        });
        service.number_jobs_after(5);
        state.open_jobs.change(&state, |entries| {
            entries.extend([
                OpenJob { live: false, ..open("Fix it") },
                OpenJob { id: "b".into(), job_id: "job-4".into(), live: false, request: DelegateArgs { worker: Some("Gone".into()), ..open("Test it").request }, ..open("") },
            ]);
        });
        let answers = relaunch(&state, &service, "lead", "row", &["a".into(), "b".into()]);
        assert_eq!(during.lock().unwrap()[0], ["job-3", "job-4"]);
        assert_eq!(answers[0].job.as_ref().unwrap().id, "job-6");
        assert!(answers[1].error.is_some(), "no such worker");
        assert_eq!(on_disk(&state), ["job-4", "job-6"]);
        let waiting: Vec<_> = state.open_jobs.entries().iter().filter(|entry| entry.waiting()).map(|entry| entry.job_id.clone()).collect();
        assert_eq!(waiting, ["job-4"], "the refused one can be tried again");
    }

    #[test]
    fn a_crash_while_relaunching_keeps_the_job_and_a_second_press_does_not_take_it() {
        let temp = tempfile::tempdir().unwrap();
        let first = state(&temp);
        first.open_jobs.change(&first, |entries| entries.push(OpenJob { live: false, ..open("Fix it") }));
        let ids = ["a".to_string()];
        assert_eq!(first.open_jobs.begin_relaunch("row", &ids).len(), 1);
        assert!(first.open_jobs.begin_relaunch("row", &ids).is_empty());
        // Another job's write in between does not save the mark either.
        first.open_jobs.change(&first, |entries| entries.push(OpenJob { id: "b".into(), job_id: "job-4".into(), ..open("Other") }));
        drop(first);
        let second = state(&temp);
        second.open_jobs.load(&second);
        assert_eq!(second.open_jobs.begin_relaunch("row", &ids).len(), 1);
    }

    #[tokio::test]
    async fn the_write_that_saves_a_replacement_drops_the_job_it_replaces() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        let service = team(&temp, |_| {});
        service.number_jobs_after(5);
        // The same task twice: only one of them is replaced.
        let twin = OpenJob { id: "b".into(), job_id: "job-4".into(), live: false, ..open("Fix it") };
        state.open_jobs.change(&state, |entries| entries.extend([OpenJob { live: false, ..open("Fix it") }, twin]));
        let taken = state.open_jobs.begin_relaunch("row", &["a".into(), "b".into()]);
        let job = service.delegate("lead", taken[0].relaunch()).unwrap();
        let entry = OpenJob { id: "new".into(), job_id: job.id, request: taken[0].relaunch(), ..open("") };
        assert!(!state.open_jobs.add(&state, &service, "lead", entry.clone(), None));
        assert_eq!(on_disk(&state), ["job-4", "job-6"]);
        state.open_jobs.add(&state, &service, "lead", entry, Some("a"));
        assert_eq!(on_disk(&state), ["job-4", "job-6"], "done already");
    }

    #[tokio::test]
    async fn a_job_that_ended_before_it_was_saved_is_not_left_behind() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        let service = team(&temp, |_| {});
        let give = || service.delegate("lead", DelegateArgs { task: "Fix it".into(), ..Default::default() }).unwrap().id;
        let (called_off, cut) = (give(), give());
        service.cancel("lead", &called_off).await.unwrap();
        let entry = |job_id: &str| OpenJob { id: job_id.into(), job_id: job_id.into(), ..open("Fix it") };
        assert!(!state.open_jobs.add(&state, &service, "lead", entry(&called_off), None));
        assert!(on_disk(&state).is_empty());
        service.release("lead").await;
        assert!(state.open_jobs.add(&state, &service, "lead", entry(&cut), None), "its session was closed: offered again");
    }

    #[tokio::test]
    async fn while_quitting_only_work_cut_short_is_kept() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        let service = team(&temp, |_| {});
        let view = service.delegate("lead", DelegateArgs { task: "Fix it".into(), ..Default::default() }).unwrap();
        state.open_jobs.freeze();
        let kept = |status, error| {
            state.open_jobs.change(&state, |entries| entries.clear());
            state.open_jobs.add(&state, &service, "lead", OpenJob { job_id: view.id.clone(), ..open("Fix it") }, None);
            assert_eq!(on_disk(&state).len(), 1, "one given out while quitting is saved");
            state.open_jobs.end(&state, &ended(&view, status, error));
            !on_disk(&state).is_empty()
        };
        assert!(!kept(JobStatus::Succeeded, None));
        assert!(!kept(JobStatus::Cancelled, Some(CALLED_OFF)));
        assert!(kept(JobStatus::Failed, Some("the worker's process exited")));
        assert!(kept(JobStatus::Cancelled, Some(SESSION_ENDED)));
        assert!(kept(JobStatus::Cancelled, Some(thingmaker_supervisor::delegation::jobs::TURN_INTERRUPTED)), "stopping its worker is not calling it off");
    }

    #[test]
    fn job_numbers_carry_on_after_finished_jobs_too() {
        let temp = tempfile::tempdir().unwrap();
        let first = state(&temp);
        first.open_jobs.change(&first, |entries| entries.push(open("Fix it")));
        assert_eq!(first.open_jobs.load(&first), 3, "data from before the number was kept");
        first.open_jobs.note_number(&first, "job-9");
        first.open_jobs.note_number(&first, "job-8");
        drop(first);
        let second = state(&temp);
        assert_eq!(second.open_jobs.load(&second), 9);
    }

    #[test]
    fn an_entry_that_cannot_be_read_does_not_take_the_rest_with_it() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        let good = serde_json::to_value(open("Fix it")).unwrap();
        let list = serde_json::json!([{ "jobId": "job-7", "provider": "unheard of" }, good, 5]);
        state.with_storage(|s| s.setting_set(OPEN_JOBS_KEY, GLOBAL_SCOPE, &list)).unwrap();
        assert_eq!(state.open_jobs.load(&state), 7);
        assert_eq!(state.open_jobs.entries().iter().map(|job| job.job_id.clone()).collect::<Vec<_>>(), ["job-3"]);
    }

    #[test]
    fn an_account_switch_takes_its_unfinished_jobs_to_the_new_row() {
        use thingmaker_supervisor::storage::workspaces::SessionOrigin;
        let temp = tempfile::tempdir().unwrap();
        let first = state(&temp);
        let project = first.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let row = |id: &str| first.with_storage(|s| s.session_upsert(&project.id, id, SessionOrigin::Desktop, Provider::Claude)).unwrap();
        let (one, two, three) = (row("one"), row("two"), row("three"));
        let entry = |id: &str, job_id: &str| OpenJob { id: id.into(), job_id: job_id.into(), row_id: one.id.clone(), ..open("Fix it") };
        first.open_jobs.change(&first, |entries| entries.extend([OpenJob { live: false, ..entry("a", "job-3") }, entry("b", "job-4"), OpenJob { live: false, relaunching: true, ..entry("c", "job-5") }]));
        // Two hops, as `ChatQuota::continuity` records them.
        for (from, to) in [(&one, &two), (&two, &three)] {
            let link = serde_json::json!({ "primary_account": "default", "continuation": { "fromAgentSessionId": from.agent_session_id, "fromProvider": "claude" } });
            first.with_storage(|s| s.setting_set("quotaChatContinuation", &to.id, &link)).unwrap();
            first.with_storage(|s| s.session_set_archive(&from.id, ArchiveState::Archived)).unwrap();
        }
        let listed = interrupted(&first).unwrap();
        assert_eq!(listed.iter().map(|job| (job.id.as_str(), job.agent_session_id.as_str())).collect::<Vec<_>>(), [("a", "three")]);
        drop(first);
        let second = state(&temp);
        second.open_jobs.load(&second);
        assert!(second.open_jobs.entries().iter().all(|entry| entry.row_id == three.id), "the live and the relaunching one too");
        assert_eq!(interrupted(&second).unwrap().len(), 3);
    }

    #[test]
    fn a_conversation_carried_on_elsewhere_takes_its_jobs_along() {
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        state.open_jobs.change(&state, |entries| entries.extend([open("Fix it"), OpenJob { id: "b".into(), job_id: "job-4".into(), row_id: "other".into(), ..open("Other") }]));
        state.open_jobs.move_row(&state, "row", "next");
        assert_eq!(state.open_jobs.entries().iter().map(|entry| entry.row_id.clone()).collect::<Vec<_>>(), ["next", "other"]);
    }

    #[tokio::test]
    async fn relaunching_a_big_thing_task_puts_the_new_job_on_it() {
        use thingmaker_supervisor::storage::{odyssey::{CheckKind, NewOdyssey, OdysseyState, StepState}, workspaces::SessionOrigin};
        let temp = tempfile::tempdir().unwrap();
        let state = state(&temp);
        let service = team(&temp, |_| {});
        service.number_jobs_after(5);
        let project = state.with_storage(|s| s.workspace_upsert("/project", "/project", "project")).unwrap();
        let row = |id: &str| state.with_storage(|s| s.session_upsert(&project.id, id, SessionOrigin::Desktop, Provider::Claude)).unwrap();
        let (lead, next) = (row("lead"), row("next"));
        let goal = state.with_storage(|s| s.odyssey_create(&NewOdyssey { workspace_id: project.id.clone(), session_id: Some(lead.id.clone()), title: "Goal".into(), max_continuations: 5, ..Default::default() })).unwrap();
        state.with_storage(|s| s.odyssey_set_state(&goal.id, OdysseyState::Running)).unwrap();
        let steps = state.with_storage(|s| {
            let milestone = s.milestone_add(&goal.id, "One", "", CheckKind::Manual, None, None)?;
            let steps = ["Work", "Reviewed", "Done"].map(|title| s.step_add(&milestone.id, title, "", &[]).unwrap().id);
            s.step_set_job(&steps[0], Some("job-3"))?;
            s.step_set_state(&steps[0], StepState::InProgress, None)?;
            s.step_set_job(&steps[1], Some("job-2"))?;
            s.step_set_review(&steps[1], Some("reviewing:job-4"))?;
            s.step_set_state(&steps[1], StepState::InProgress, None)?;
            s.step_set_job(&steps[2], Some("job-3"))?;
            s.step_set_state(&steps[2], StepState::Done, None)?;
            Ok::<_, thingmaker_supervisor::storage::StorageError>(steps)
        }).unwrap();
        let entry = |id: &str, job_id: &str| OpenJob { id: id.into(), job_id: job_id.into(), row_id: lead.id.clone(), live: false, ..open("Fix it") };
        state.open_jobs.change(&state, |entries| entries.extend([entry("a", "job-3"), entry("b", "job-4"), entry("c", "job-5")]));
        assert!(state.open_jobs.is_interrupted(&state, &lead.id, "job-3"), "the run waits for the person");

        relaunch(&state, &service, "lead", &lead.id, &["a".into(), "b".into()]);
        let step = |at: usize| state.with_storage(|s| s.step_get(&steps[at])).unwrap().unwrap();
        assert_eq!(step(0).job_id.as_deref(), Some("job-6"));
        assert_eq!((step(1).job_id.as_deref(), step(1).review.as_deref()), (Some("job-2"), Some("reviewing:job-7")));
        assert_eq!((step(2).job_id.as_deref(), step(2).state), (Some("job-3"), StepState::Done), "finished since: left alone");
        assert!(!state.open_jobs.is_interrupted(&state, &lead.id, "job-3") && !state.open_jobs.is_interrupted(&state, &lead.id, "job-6"));

        // The run moves to another session: its jobs go along, the rest stay.
        state.with_storage(|s| s.odyssey_repoint(&goal.id, &next.id)).unwrap();
        move_goal(&state, &goal.id);
        let rows: Vec<_> = state.open_jobs.entries().iter().map(|entry| (entry.job_id.clone(), entry.row_id == next.id)).collect();
        assert_eq!(rows, [("job-5".to_string(), false), ("job-6".to_string(), true), ("job-7".to_string(), true)]);
        state.open_jobs.freeze();
        assert!(state.open_jobs.is_interrupted(&state, &next.id, "job-6"), "quitting cuts it short: the task keeps it");
        state.with_storage(|s| s.session_set_archive(&next.id, ArchiveState::Archived)).unwrap();
        assert!(!state.open_jobs.is_interrupted(&state, &next.id, "job-6"), "nobody is shown it");
    }

    #[test]
    fn a_relaunch_starts_a_fresh_worker_that_checks_first() {
        let args = open("Fix it").relaunch();
        assert_eq!(args.continue_job, None, "the earlier worker is gone");
        assert_eq!((args.worker.as_deref(), args.files.len()), (Some("Coder"), 1));
        assert!(args.task.starts_with("Fix it"), "the task still leads: lists show its first line");
        // Interrupted again, it is not told twice.
        let again = OpenJob { request: args, ..open("") }.relaunch();
        assert_eq!(again.task.matches(RELAUNCH_NOTE).count(), 1);
    }

    #[test]
    fn a_relaunched_follow_up_carries_what_it_followed() {
        let job = OpenJob { follows: Some("Draw the map\n\nIts worker reported:\nDrawn".into()), ..open("Now colour it") };
        assert!(job.relaunch().task.contains("Draw the map"));
    }
}
