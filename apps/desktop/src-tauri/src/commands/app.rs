//! Desktop preferences, tray/close behaviour and confirmations (UX-10, ARCH-02).
//!
//! Closing the last window never silently kills local work: the stored close
//! behaviour is `ask` by default and the choices are explicit ("keep running
//! in tray" or "quit and stop local tasks"). Quitting stops every attached Kit
//! helper through the actors' bounded shutdown before the process exits.

use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use thingmaker_supervisor::{DesktopError, storage::settings::GLOBAL_SCOPE};

use super::{CommandResult, storage_error};
use crate::state::AppState;

pub use thingmaker_supervisor::quota_fallback::NOTIFICATION_SETTINGS_KEY as SETTINGS_KEY;
use thingmaker_supervisor::quota_fallback::QuotaFallbackMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CloseBehavior {
    #[default]
    Ask,
    Tray,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub notify_completed: bool,
    pub notify_failed: bool,
    pub notify_needs_input: bool,
    pub quiet_hours_start: String,
    pub quiet_hours_end: String,
    pub muted_workspace_ids: Vec<String>,
    pub close_behavior: CloseBehavior,
    /// Big Thing defaults for a new goal (docs/plans/odyssey.md §7). Held low
    /// until a full run has been watched; a goal keeps whatever ceiling it was
    /// created with, so raising this never loosens a running goal.
    pub odyssey_max_continuations: i64,
    pub odyssey_token_budget: Option<i64>,
    /// What a Claude session runs on when nothing else is asked for, by the
    /// adapter's own ids. Read by `session_open`; `None` is the built-in
    /// preference. Missing from this struct, a choice in Settings was
    /// dropped on save and the picker snapped back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_orchestrator_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_orchestrator_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_suggestion_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_suggestion_provider: Option<thingmaker_supervisor::agents::Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_fallback_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_fallback_mode: Option<QuotaFallbackMode>,
    pub voice_cleanup_model: Option<String>,
    pub voice_cleanup_provider: Option<thingmaker_supervisor::agents::Provider>,
    pub voice_input_device: Option<String>,
    /// Hold off idle sleep while sessions, Big Things or team jobs work.
    pub keep_awake: bool,
    /// ...and on battery too. Off by default: an overnight run on battery
    /// is a flat battery in the morning.
    pub keep_awake_on_battery: bool,
    /// The crew widget: a small always-on-top window outside the app. Off
    /// until turned on; it is a window on someone's screen.
    pub crew_widget: CrewWidgetMode,
    pub crew_widget_corner: CrewWidgetCorner,
    /// A short chime when a session needs you or finishes its turn. The
    /// renderer plays it and keeps to the quiet hours above.
    pub crew_chime: bool,
}

/// When the crew widget shows (Settings › Notifications).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CrewWidgetMode {
    /// Whenever ThingMaker runs.
    Always,
    /// Only while a session needs you, stopped, or finished its turn.
    Needs,
    #[default]
    Off,
}

/// Which corner of the screen the crew widget sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CrewWidgetCorner {
    #[default]
    TopRight,
    BottomRight,
    TopLeft,
    BottomLeft,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            notify_completed: true,
            notify_failed: true,
            notify_needs_input: true,
            quiet_hours_start: "00:00".into(),
            quiet_hours_end: "00:00".into(),
            muted_workspace_ids: Vec::new(),
            close_behavior: CloseBehavior::Ask,
            odyssey_max_continuations: 10,
            odyssey_token_budget: None,
            claude_orchestrator_model: None,
            claude_orchestrator_effort: None,
            reply_suggestion_model: None,
            reply_suggestion_provider: None,
            quota_fallback_enabled: None,
            quota_fallback_mode: None,
            voice_cleanup_model: None,
            voice_cleanup_provider: None,
            voice_input_device: None,
            keep_awake: true,
            keep_awake_on_battery: false,
            crew_widget: CrewWidgetMode::Off,
            crew_widget_corner: CrewWidgetCorner::TopRight,
            crew_chime: true,
        }
    }
}

impl NotificationSettings {
    fn normalize_quota_fallback(&mut self, previous: &Self) {
        // The legacy toggle echoes the settings it read and changes only the bool.
        if self.quota_fallback_mode == previous.quota_fallback_mode
            && self.quota_fallback_enabled.is_some()
            && self.quota_fallback_enabled != previous.quota_fallback_enabled
        {
            self.quota_fallback_mode = None;
        }
        if let Some(mode) = self.quota_fallback_mode {
            self.quota_fallback_enabled = Some(mode == QuotaFallbackMode::Auto);
        }
    }
}

fn valid_clock(value: &str) -> bool {
    let mut parts = value.split(':');
    let (Some(h), Some(m), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    matches!((h.parse::<u8>(), m.parse::<u8>()), (Ok(h), Ok(m)) if h < 24 && m < 60)
}

pub fn load_settings(state: &AppState) -> NotificationSettings {
    let mut settings = state
        .with_storage(|storage| storage.setting_get::<NotificationSettings>(SETTINGS_KEY, GLOBAL_SCOPE))
        .ok()
        .flatten()
        .unwrap_or_default();
    if let Some(mode) = settings.quota_fallback_mode {
        settings.quota_fallback_enabled = Some(mode == QuotaFallbackMode::Auto);
    }
    settings
}

#[tauri::command]
pub fn settings_get(state: State<'_, AppState>) -> CommandResult<NotificationSettings> {
    Ok(load_settings(&state))
}

#[tauri::command]
pub fn settings_set(mut settings: NotificationSettings, state: State<'_, AppState>, app: AppHandle) -> CommandResult<NotificationSettings> {
    // Choosing a corner puts a dragged widget back in it.
    let previous = load_settings(&state);
    let corner_changed = previous.crew_widget_corner != settings.crew_widget_corner;
    settings.normalize_quota_fallback(&previous);
    if !valid_clock(&settings.quiet_hours_start) || !valid_clock(&settings.quiet_hours_end) {
        return Err(DesktopError::io("quiet hours must be HH:MM (24-hour)"));
    }
    if settings.muted_workspace_ids.len() > 1000 || settings.muted_workspace_ids.iter().any(|id| id.len() > 128) {
        return Err(DesktopError::io("invalid muted workspace list"));
    }
    // A goal that could not continue at all, or a nonsense budget, would be a
    // setting that quietly breaks the runner.
    if settings.odyssey_max_continuations < 1 || settings.odyssey_max_continuations > 10_000 {
        return Err(DesktopError::io("the Big Thing continuation limit must be between 1 and 10000"));
    }
    if settings.odyssey_token_budget.is_some_and(|budget| budget < 1) {
        return Err(DesktopError::io("a Big Thing token budget must be positive, or unset"));
    }
    if [&settings.claude_orchestrator_model, &settings.claude_orchestrator_effort].iter().any(|value| value.as_ref().is_some_and(|text| text.len() > 128)) {
        return Err(DesktopError::io("the Claude model or effort is not a valid id"));
    }
    if settings.voice_input_device.as_ref().is_some_and(|id| id.len() > 1024 || id.chars().any(char::is_control)) { return Err(DesktopError::io("invalid voice input device")); }
    if settings.voice_cleanup_model.as_ref().is_some_and(|id| id.len() > 128 || id.chars().any(char::is_control)) { return Err(DesktopError::io("invalid voice cleanup model")); }
    if settings.reply_suggestion_model.as_ref().is_some_and(|model| model.len() > 128 || model.chars().any(char::is_control)) {
        return Err(DesktopError::io("invalid reply suggestion model"));
    }
    state
        .with_storage(|storage| storage.setting_set(SETTINGS_KEY, GLOBAL_SCOPE, &settings))
        .map_err(storage_error)?;
    if let Some(delegation) = state.delegation.get() { delegation.quota_mode_changed(); }
    // The widget follows its setting at once.
    if corner_changed {
        super::crew::forget_position(&app);
    }
    super::crew::apply_widget(&app);
    Ok(settings)
}

/// Hides the main window; session actors keep running (ARCH-02).
#[tauri::command]
pub fn app_hide_to_tray(app: AppHandle) -> CommandResult<()> {
    app_quit_dismissed();
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|error| DesktopError::io(error.to_string()))?;
    }
    Ok(())
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// How long after being asked about unfinished jobs a second quit is taken as
/// the answer.
const QUIT_AGAIN: Duration = Duration::from_secs(30);
/// ...and how soon it is still the same press, a double click say.
const SAME_PRESS: Duration = Duration::from_secs(2);
/// When the person was asked, until they answer.
static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
/// On its way out, whichever way that started.
static QUITTING: AtomicBool = AtomicBool::new(false);

pub fn quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}

pub fn note_quitting() {
    QUITTING.store(true, Ordering::SeqCst);
}

#[derive(Debug, PartialEq, Eq)]
enum OnQuit {
    Quit,
    Ask,
    Ignore,
}

fn on_quit(asked: &mut Option<Instant>, busy: bool, now: Instant) -> OnQuit {
    let since = asked.map(|at| now.saturating_duration_since(at)).filter(|since| *since <= QUIT_AGAIN);
    match since {
        _ if !busy => OnQuit::Quit,
        Some(since) if since < SAME_PRESS => OnQuit::Ignore,
        Some(_) => OnQuit::Quit,
        None => {
            *asked = Some(now);
            OnQuit::Ask
        }
    }
}

/// The person closed the question without quitting: the next quit asks again.
#[tauri::command]
pub fn app_quit_dismissed() {
    *ASKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Quits, unless a team still has jobs under way: then the window asks first.
/// Quitting again soon after does quit, so a window that cannot answer never
/// keeps ThingMaker open.
pub fn ask_or_quit(app: &AppHandle) {
    let busy = app.try_state::<AppState>().and_then(|state| state.delegation.get().map(|delegation| delegation.open_job_count())).unwrap_or(0) > 0;
    let next = on_quit(&mut ASKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()), busy, Instant::now());
    match next {
        OnQuit::Quit => {
            tauri::async_runtime::spawn(quit_and_stop(app.clone(), true));
        }
        OnQuit::Ask => {
            show_main_window(app);
            let _ = app.emit_to("main", crate::CLOSE_REQUESTED_EVENT, ());
        }
        OnQuit::Ignore => {}
    }
}

/// Stops every attached helper within a bounded budget, then exits.
pub async fn quit_and_stop(app: AppHandle, stop_sessions: bool) {
    // Pressing Quit twice must not run two quits side by side.
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    // From here on a job that fails was cut short by quitting, so it stays on
    // disk to be offered again.
    if let Some(state) = app.try_state::<AppState>() {
        state.open_jobs.freeze();
    }
    // Temporary quick chats go with the app, whichever way it quits; any
    // left by a crash are deleted at the next start.
    if let Some(state) = app.try_state::<AppState>() {
        let _ = tokio::time::timeout(Duration::from_secs(20), super::quick::delete_temporary(&state, false)).await;
    }
    if stop_sessions
        && let Some(state) = app.try_state::<AppState>()
    {
        state.terminals.close_all();
        let ids = state.actor_ids();
        // Registered until they have stopped: a job one gives out meanwhile is
        // saved under its conversation.
        let actors: Vec<_> = ids.iter().filter_map(|id| state.actor(id)).collect();
        let stops = actors.iter().map(|actor| actor.stop());
        let _ = tokio::time::timeout(Duration::from_secs(12), futures_join_all(stops)).await;
        for id in &ids {
            state.remove_actor(id);
        }
    }
    app.exit(0);
}

async fn futures_join_all<F: std::future::Future>(futures: impl IntoIterator<Item = F>) -> Vec<F::Output> {
    let mut handles = Vec::new();
    for future in futures {
        handles.push(Box::pin(future));
    }
    let mut outputs = Vec::new();
    for handle in handles {
        outputs.push(handle.await);
    }
    outputs
}

#[tauri::command]
pub async fn app_quit(stop_sessions: bool, app: AppHandle) -> CommandResult<()> {
    tauri::async_runtime::spawn(quit_and_stop(app, stop_sessions));
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmRequest {
    pub title: String,
    pub message: String,
    pub ok_label: String,
    pub cancel_label: String,
    #[serde(default)]
    pub warning: bool,
}

/// Native confirmation dialog for mediated actions (SEC-06). Returns true when
/// the user picked the confirming button.
#[tauri::command]
pub async fn confirm_dialog(request: ConfirmRequest, app: AppHandle) -> CommandResult<bool> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    if request.title.len() > 200 || request.message.len() > 2000 {
        return Err(DesktopError::io("dialog text too long"));
    }
    let confirmed = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(request.message)
            .title(request.title)
            .kind(if request.warning { MessageDialogKind::Warning } else { MessageDialogKind::Info })
            .buttons(MessageDialogButtons::OkCancelCustom(request.ok_label, request.cancel_label))
            .blocking_show()
    })
    .await
    .map_err(|error| DesktopError::io(format!("dialog failed: {error}")))?;
    Ok(confirmed)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionActivity {
    pub id: String,
    pub active: bool,
    pub detached_calls: usize,
    /// Jobs its team has not finished: running, or waiting for a limit or a choice.
    pub open_jobs: usize,
}

/// Summarizes live helpers for the close dialog.
#[tauri::command]
pub async fn app_activity(state: State<'_, AppState>) -> CommandResult<Vec<SessionActivity>> {
    let mut activity = Vec::new();
    for id in state.actor_ids() {
        if let Some(actor) = state.actor(&id)
            && let Ok(snapshot) = actor.snapshot().await
        {
            activity.push(SessionActivity {
                active: snapshot.foreground.is_active() || !snapshot.autonomous_turns.is_empty(),
                detached_calls: snapshot
                    .detached_calls
                    .values()
                    .filter(|s| matches!(s, thingmaker_supervisor::supervisor::DetachedCallState::Active | thingmaker_supervisor::supervisor::DetachedCallState::CancellationRequested))
                    .count(),
                open_jobs: state.delegation.get().map_or(0, |delegation| delegation.jobs(&id).iter().filter(|job| !job.status.is_finished()).count()),
                id,
            });
        }
    }
    Ok(activity)
}

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_quota_toggle_can_change_an_echoed_mode() {
        let previous = super::NotificationSettings {
            quota_fallback_mode: Some(super::QuotaFallbackMode::Ask),
            quota_fallback_enabled: Some(false),
            ..Default::default()
        };
        // Saving another setting while in ask keeps ask.
        let mut unrelated = previous.clone();
        unrelated.normalize_quota_fallback(&previous);
        assert_eq!(unrelated.quota_fallback_mode, Some(super::QuotaFallbackMode::Ask));
        assert_eq!(unrelated.quota_fallback_enabled, Some(false));
        let mut toggled = super::NotificationSettings { quota_fallback_enabled: Some(true), ..previous.clone() };
        toggled.normalize_quota_fallback(&previous);
        assert_eq!(toggled.quota_fallback_mode, None);
        assert_eq!(toggled.quota_fallback_enabled, Some(true));
        let mut changed = super::NotificationSettings { quota_fallback_mode: Some(super::QuotaFallbackMode::Auto), quota_fallback_enabled: Some(false), ..previous.clone() };
        changed.normalize_quota_fallback(&previous);
        assert_eq!(changed.quota_fallback_mode, Some(super::QuotaFallbackMode::Auto));
        assert_eq!(changed.quota_fallback_enabled, Some(true));
    }

    use super::*;

    #[test]
    fn a_double_press_does_not_answer_the_question_and_a_dismissed_one_is_asked_again() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut asked = None;
        assert_eq!(on_quit(&mut asked, true, start), OnQuit::Ask);
        assert_eq!(on_quit(&mut asked, true, after(300)), OnQuit::Ignore);
        assert_eq!(on_quit(&mut asked, true, after(3_000)), OnQuit::Quit, "a window that cannot answer keeps nothing open");
        assert_eq!(on_quit(&mut asked, true, after(60_000)), OnQuit::Ask);
        assert_eq!(on_quit(&mut asked, false, after(60_100)), OnQuit::Quit, "nothing left to ask about");
        asked = None; // dismissed
        assert_eq!(on_quit(&mut asked, true, after(65_000)), OnQuit::Ask);
    }

    #[test]
    fn clock_validation_and_defaults() {
        assert!(valid_clock("00:00") && valid_clock("23:59") && valid_clock("7:05"));
        assert!(!valid_clock("24:00") && !valid_clock("12") && !valid_clock("12:60") && !valid_clock("a:b"));
        let defaults = NotificationSettings::default();
        assert!(defaults.enabled && defaults.close_behavior == CloseBehavior::Ask);
        assert!(defaults.reply_suggestion_model.is_none());
        assert!(defaults.reply_suggestion_provider.is_none());
        let selected = NotificationSettings { reply_suggestion_model: Some("selected-model".into()), reply_suggestion_provider: Some(thingmaker_supervisor::agents::Provider::Codex), ..defaults.clone() };
        assert_eq!(serde_json::from_value::<NotificationSettings>(serde_json::to_value(&selected).unwrap()).unwrap(), selected);
        let parsed: NotificationSettings = serde_json::from_str("{\"enabled\": false}").unwrap();
        assert!(!parsed.enabled && parsed.notify_failed);
        assert_eq!(parsed.quota_fallback_enabled, None);
        assert!(parsed.keep_awake && !parsed.keep_awake_on_battery, "settings saved before keep-awake existed turn it on, on mains power only");
    }
}


/// Small, non-secret UI preferences (composer keys, context bundles, layout)
/// stored in the metadata database under the `ui` scope.
#[tauri::command]
pub fn pref_get(key: String, state: State<'_, AppState>) -> CommandResult<Option<serde_json::Value>> {
    if key.is_empty() || key.len() > 200 {
        return Err(thingmaker_supervisor::DesktopError::io("invalid preference key"));
    }
    state.with_storage(|s| s.setting_get::<serde_json::Value>(&key, "ui")).map_err(super::storage_error)
}

#[tauri::command]
pub fn pref_set(key: String, value: serde_json::Value, state: State<'_, AppState>) -> CommandResult<()> {
    if key.is_empty() || key.len() > 200 {
        return Err(thingmaker_supervisor::DesktopError::io("invalid preference key"));
    }
    if serde_json::to_vec(&value).map(|v| v.len()).unwrap_or(usize::MAX) > 256 * 1024 {
        return Err(thingmaker_supervisor::DesktopError::limit_exceeded("preference exceeds 256 KiB"));
    }
    state.with_storage(|s| s.setting_set(&key, "ui", &value)).map_err(super::storage_error)
}
