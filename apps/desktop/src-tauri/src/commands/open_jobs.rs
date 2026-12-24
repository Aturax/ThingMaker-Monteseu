//! Unfinished team jobs, kept on disk.
//!
//! The delegation service holds jobs in memory: closing ThingMaker (or its
//! session) used to lose the ones under way, together with a pending choice
//! about a spent quota, without a word. Each job is written here when it is
//! given out and removed when it ends. Whatever is left belongs to a worker
//! that was cut short, and the person is offered to relaunch or discard it.
//! Nothing is relaunched by itself: that spends quota and may touch files.

use std::{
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
        JobView,
        jobs::{DelegateArgs, JobStatus, SESSION_ENDED, job_number},
    },
    storage::{settings::GLOBAL_SCOPE, workspaces::ArchiveState},
};

use super::{
    CommandResult,
    delegation::{delegation, row_id},
};
use crate::state::AppState;

/// The list of interrupted jobs changed; the renderer asks for it again.
pub const INTERRUPTED_JOBS_EVENT: &str = "thingmaker://interrupted-jobs";
const OPEN_JOBS_KEY: &str = "openJobs";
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
}

fn clip(text: &str) -> String {
    text.chars().take(CONTEXT_CHARS).collect()
}

#[derive(Default)]
pub struct OpenJobs {
    entries: Mutex<Vec<OpenJob>>,
    frozen: AtomicBool,
}

impl OpenJobs {
    fn entries(&self) -> MutexGuard<'_, Vec<OpenJob>> {
        self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reads what the last run left, and returns its highest job number.
    pub fn load(&self, state: &AppState) -> u64 {
        let kept: Vec<OpenJob> = state.with_storage(|s| s.setting_get(OPEN_JOBS_KEY, GLOBAL_SCOPE)).unwrap_or_else(|error| {
            tracing::warn!(%error, "the unfinished jobs of the last run could not be read");
            None
        }).unwrap_or_default();
        let last = kept.iter().filter_map(|job| job_number(&job.job_id)).max().unwrap_or(0);
        *self.entries() = kept;
        last
    }

    /// ThingMaker is quitting: jobs that end from now on were cut short.
    pub fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    /// Changes the list and writes it, under one lock so writes keep their order.
    fn change<T>(&self, state: &AppState, change: impl FnOnce(&mut Vec<OpenJob>) -> T) -> T {
        let mut entries = self.entries();
        let result = change(&mut entries);
        if let Err(error) = state.with_storage(|s| s.setting_set(OPEN_JOBS_KEY, GLOBAL_SCOPE, &*entries)) {
            tracing::warn!(%error, "the unfinished jobs were not saved; a restart would lose them");
        }
        result
    }
}

/// How a change to a job this process gave out affects its entry.
#[derive(Debug, PartialEq, Eq)]
enum Fate {
    Keep,
    /// Its session was closed under it.
    Interrupted,
    Forget,
    /// Forgotten unless ThingMaker is itself on its way out.
    ForgetSoon,
}

fn fate(job: &JobView) -> Fate {
    match job.status {
        status if !status.is_finished() => Fate::Keep,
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
    // A chat message's job is an answer to a message, not work given out.
    if job.chat || jobs.frozen.load(Ordering::SeqCst) {
        return;
    }
    let known = jobs.entries().iter().any(|entry| entry.live && entry.job_id == job.id);
    match (fate(job), known) {
        (Fate::Keep, false) => {
            let Some(service) = state.delegation.get() else { return };
            // Ultra-Review pins its reviewers and has its own resume.
            let Some(request) = service.request(&job.id).filter(|request| !request.pinned) else { return };
            let Some(row_id) = row_id(&state, &job.orchestrator) else { return };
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
            };
            jobs.change(&state, |entries| {
                if !entries.iter().any(|other| other.live && other.job_id == entry.job_id) {
                    entries.push(entry);
                }
            });
        }
        (Fate::Interrupted, true) => {
            jobs.change(&state, |entries| entries.iter_mut().filter(|entry| entry.live && entry.job_id == job.id).for_each(|entry| entry.live = false));
            let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
        }
        (Fate::Forget, true) => forget(&state, &job.id),
        (Fate::ForgetSoon, true) => {
            let (app, id) = (app.clone(), job.id.clone());
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(FAILURE_GRACE).await;
                if let Some(state) = app.try_state::<AppState>()
                    && !state.open_jobs.frozen.load(Ordering::SeqCst)
                {
                    forget(&state, &id);
                }
            });
        }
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
    let waiting: Vec<OpenJob> = state.open_jobs.entries().iter().filter(|entry| !entry.live).cloned().collect();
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
    // Taken off the list while they are given out, so pressing twice does
    // not start the same work twice.
    let taken: Vec<OpenJob> = state.open_jobs.change(&state, |entries| {
        let (taken, rest) = std::mem::take(entries).into_iter().partition(|entry| !entry.live && entry.row_id == row && request.ids.contains(&entry.id));
        *entries = rest;
        taken
    });
    let mut answers = Vec::new();
    let mut refused = Vec::new();
    for entry in taken {
        let (id, earlier_job_id) = (entry.id.clone(), entry.job_id.clone());
        let (job, error) = match service.delegate(&request.handle.id, entry.relaunch()) {
            Ok(job) => (Some(job), None),
            Err(error) => {
                refused.push(entry);
                (None, Some(error))
            }
        };
        answers.push(Relaunched { id, earlier_job_id, job, error });
    }
    if !refused.is_empty() {
        state.open_jobs.change(&state, |entries| {
            entries.extend(refused);
            entries.sort_by_key(|entry| entry.started_at_unix_ms);
        });
    }
    let _ = app.emit(INTERRUPTED_JOBS_EVENT, ());
    Ok(answers)
}

#[tauri::command]
pub fn interrupted_jobs_discard(ids: Vec<String>, app: AppHandle, state: State<'_, AppState>) -> CommandResult<()> {
    state.open_jobs.change(&state, |entries| entries.retain(|entry| entry.live || !ids.contains(&entry.id)));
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
        }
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
        let start = || AppState::initialize(&temp.path().join("data"), None).unwrap();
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
