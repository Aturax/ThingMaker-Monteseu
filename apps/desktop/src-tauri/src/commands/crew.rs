//! The crew outside the main window: the always-on-top desktop widget and
//! the phone's home-screen widgets.
//!
//! The main window already holds every open session, so it works out a small
//! digest (titles, one-line activity, plan progress, how each stands) and
//! publishes it here. The host keeps the latest one, sends it to the widget
//! window and, through the remote bridge, to a paired phone. A digest never
//! carries transcripts, commands or file contents; it is capped in size so a
//! renderer bug cannot flood the phone.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Window, WindowEvent};
use thingmaker_supervisor::{DesktopError, storage::settings::GLOBAL_SCOPE};

use super::CommandResult;
use super::app::{CrewWidgetCorner, CrewWidgetMode, load_settings, show_main_window};
use crate::state::AppState;

/// The latest digest, as the main window published it.
pub const CREW_EVENT: &str = "thingmaker://crew";
/// The widget asked the main window to open a session.
pub const CREW_OPEN_EVENT: &str = "thingmaker://crew-open";
/// The widget window's label. It loads the same bundle as the main window,
/// which renders the widget instead of the app when it finds this label.
pub const WIDGET_LABEL: &str = "crew";

/// A digest lists at most a dozen sessions with short lines; this is ample.
const MAX_DIGEST_BYTES: usize = 32 * 1024;
const WIDGET_WIDTH: f64 = 320.0;
const MIN_HEIGHT: f64 = 44.0;
const MAX_HEIGHT: f64 = 640.0;
/// Logical pixels between the widget and the screen's edges.
const MARGIN: f64 = 14.0;

static LATEST: Mutex<Option<String>> = Mutex::new(None);
/// Until when a move is ours (placing it in its corner or following its
/// height), not the person dragging it somewhere.
static PLACING_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Where the person dragged the widget, in screen pixels; kept apart from
/// the notification settings so saving those never forgets it.
const POSITION_KEY: &str = "crew_widget_position";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WidgetPosition {
    pub x: i32,
    pub y: i32,
}

fn saved_position(app: &AppHandle) -> Option<WidgetPosition> {
    app.try_state::<AppState>()?.with_storage(|storage| storage.setting_get::<WidgetPosition>(POSITION_KEY, GLOBAL_SCOPE)).ok().flatten()
}

/// Forgets where the widget was dragged: it goes back to its corner.
pub fn forget_position(app: &AppHandle) {
    if let Some(state) = app.try_state::<AppState>() {
        let _ = state.with_storage(|storage| storage.setting_delete(POSITION_KEY, GLOBAL_SCOPE));
    }
    if let Some(window) = app.get_webview_window(WIDGET_LABEL) {
        let height = window.inner_size().ok().zip(window.scale_factor().ok()).map(|(size, scale)| f64::from(size.height) / scale).unwrap_or(MIN_HEIGHT);
        place(&window, load_settings(&state_of(app)).crew_widget_corner, height);
    }
}

fn state_of(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

/// The widget window's own events: a move the person made is remembered.
pub fn window_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::Moved(position) = event else { return };
    let ours = PLACING_UNTIL.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|until| Instant::now() < until);
    if ours {
        return;
    }
    if let Some(state) = window.app_handle().try_state::<AppState>() {
        let _ = state.with_storage(|storage| storage.setting_set(POSITION_KEY, GLOBAL_SCOPE, &WidgetPosition { x: position.x, y: position.y }));
    }
}

/// The latest digest, serialized, for a phone that has just connected.
pub fn latest() -> Option<String> {
    LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Checks a digest before it is kept and passed on: an object, not too big.
fn checked(digest: &Value) -> Result<String, DesktopError> {
    if !digest.is_object() {
        return Err(DesktopError::io("a crew digest is an object"));
    }
    let text = serde_json::to_string(digest).map_err(|error| DesktopError::io(error.to_string()))?;
    if text.len() > MAX_DIGEST_BYTES {
        return Err(DesktopError::io("the crew digest is too large"));
    }
    Ok(text)
}

/// Whether anything in the digest is waiting on the person.
fn wants_attention(digest: &Value) -> bool {
    let counts = digest.get("counts");
    ["needs", "failed", "turn"].iter().any(|key| counts.and_then(|c| c.get(*key)).and_then(Value::as_u64).unwrap_or(0) > 0)
}

#[tauri::command]
pub async fn crew_publish(digest: Value, app: AppHandle) -> CommandResult<()> {
    let text = checked(&digest)?;
    *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some(text);
    let _ = app.emit(CREW_EVENT, &digest);
    apply_widget(&app);
    Ok(())
}

#[tauri::command]
pub fn crew_summary() -> Option<Value> {
    latest().and_then(|text| serde_json::from_str(&text).ok())
}

/// From the widget: bring the main window forward on a session.
#[tauri::command]
pub fn crew_open(session_id: String, app: AppHandle) -> CommandResult<()> {
    if session_id.is_empty() || session_id.len() > 256 || session_id.chars().any(char::is_control) {
        return Err(DesktopError::io("invalid session id"));
    }
    show_main_window(&app);
    let _ = app.emit_to("main", CREW_OPEN_EVENT, session_id);
    Ok(())
}

/// From the widget: its content's height changed, so the window follows and
/// stays in its corner.
#[tauri::command]
pub async fn crew_widget_fit(height: f64, app: AppHandle) -> CommandResult<()> {
    let Some(window) = app.get_webview_window(WIDGET_LABEL) else { return Ok(()) };
    let height = if height.is_finite() { height.clamp(MIN_HEIGHT, MAX_HEIGHT) } else { MIN_HEIGHT };
    window
        .set_size(tauri::LogicalSize::new(WIDGET_WIDTH, height))
        .map_err(|error| DesktopError::io(error.to_string()))?;
    let corner = app.try_state::<AppState>().map(|state| load_settings(&state).crew_widget_corner).unwrap_or_default();
    place(&window, corner, height);
    Ok(())
}

/// From Settings: put the widget back in its corner.
#[tauri::command]
pub fn crew_widget_reset(app: AppHandle) {
    forget_position(&app);
}

/// Shows, hides or closes the widget to match the setting and the latest
/// digest. Called after every publish, after Settings are saved and at start.
pub fn apply_widget(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let settings = load_settings(&state);
    let existing = app.get_webview_window(WIDGET_LABEL);
    let digest = latest().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let show = match settings.crew_widget {
        CrewWidgetMode::Off => false,
        CrewWidgetMode::Always => true,
        CrewWidgetMode::Needs => digest.as_ref().is_some_and(wants_attention),
    };
    tracing::debug!(mode = ?settings.crew_widget, show, open = existing.is_some(), "crew widget");
    if settings.crew_widget == CrewWidgetMode::Off {
        if let Some(window) = existing {
            let _ = window.close();
        }
        return;
    }
    match existing {
        Some(window) => {
            if show {
                if !window.is_visible().unwrap_or(false) {
                    let height = window.inner_size().ok().zip(window.scale_factor().ok()).map(|(size, scale)| f64::from(size.height) / scale).unwrap_or(MIN_HEIGHT);
                    place(&window, settings.crew_widget_corner, height);
                    let _ = window.show();
                }
            } else {
                let _ = window.hide();
            }
        }
        None if show => {
            // Windows are made off the command's thread: on Windows a window
            // built inside a synchronous command can deadlock the event loop.
            let app = app.clone();
            let corner = settings.crew_widget_corner;
            tauri::async_runtime::spawn(async move {
                match open_widget(&app, corner) {
                    Ok(window) => {
                        let _ = window.show();
                    }
                    Err(error) => tracing::warn!(%error, "crew widget unavailable"),
                }
            });
        }
        None => {}
    }
}

fn open_widget(app: &AppHandle, corner: CrewWidgetCorner) -> tauri::Result<WebviewWindow> {
    if let Some(window) = app.get_webview_window(WIDGET_LABEL) {
        return Ok(window);
    }
    let window = WebviewWindowBuilder::new(app, WIDGET_LABEL, WebviewUrl::App("index.html".into()))
        .title("ThingMaker crew")
        .inner_size(WIDGET_WIDTH, 120.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .shadow(true)
        .focused(false)
        .visible(false)
        .build()?;
    place(&window, corner, 120.0);
    Ok(window)
}

/// Puts the widget in its corner of the work area (the screen less the menu
/// bar, Dock or taskbar) of the monitor it is on, or the primary one.
fn place(window: &WebviewWindow, corner: CrewWidgetCorner, logical_height: f64) {
    *PLACING_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + Duration::from_millis(600));
    // Where the person left it, while that is still on a screen; kept
    // inside the screen as it grows.
    if let Some(saved) = saved_position(window.app_handle()) {
        let monitors = window.available_monitors().unwrap_or_default();
        let holder = monitors.iter().find(|monitor| {
            let area = monitor.work_area();
            let (x, y) = (i64::from(saved.x), i64::from(saved.y));
            x >= i64::from(area.position.x) - 40 && y >= i64::from(area.position.y) - 40 && x < i64::from(area.position.x) + i64::from(area.size.width) && y < i64::from(area.position.y) + i64::from(area.size.height)
        });
        if let Some(monitor) = holder {
            let area = monitor.work_area();
            let height = (logical_height * monitor.scale_factor()).round() as i32;
            let bottom = area.position.y + area.size.height as i32;
            let y = saved.y.min(bottom - height).max(area.position.y);
            let _ = window.set_position(PhysicalPosition::new(saved.x, y));
            return;
        }
    }
    let monitor = window.current_monitor().ok().flatten().or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (width, height, margin) = (WIDGET_WIDTH * scale, logical_height * scale, MARGIN * scale);
    let (left, top) = (f64::from(area.position.x), f64::from(area.position.y));
    let (right, bottom) = (left + f64::from(area.size.width), top + f64::from(area.size.height));
    let x = match corner {
        CrewWidgetCorner::TopLeft | CrewWidgetCorner::BottomLeft => left + margin,
        CrewWidgetCorner::TopRight | CrewWidgetCorner::BottomRight => right - width - margin,
    };
    let y = match corner {
        CrewWidgetCorner::TopLeft | CrewWidgetCorner::TopRight => top + margin,
        CrewWidgetCorner::BottomLeft | CrewWidgetCorner::BottomRight => bottom - height - margin,
    };
    let _ = window.set_position(PhysicalPosition::new(x.round() as i32, y.round() as i32));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_only_small_objects() {
        assert!(checked(&json!({ "at": 1, "counts": {}, "sessions": [] })).is_ok());
        assert!(checked(&json!([1, 2, 3])).is_err());
        assert!(checked(&json!("text")).is_err());
        let huge = "x".repeat(MAX_DIGEST_BYTES);
        assert!(checked(&json!({ "sessions": [{ "title": huge }] })).is_err());
    }

    #[test]
    fn attention_comes_from_needs_failed_or_a_finished_turn() {
        assert!(!wants_attention(&json!({ "counts": { "needs": 0, "failed": 0, "working": 3, "turn": 0, "idle": 1 } })));
        assert!(wants_attention(&json!({ "counts": { "needs": 1 } })));
        assert!(wants_attention(&json!({ "counts": { "failed": 2 } })));
        assert!(wants_attention(&json!({ "counts": { "turn": 1 } })));
        assert!(!wants_attention(&json!({})));
    }
}
