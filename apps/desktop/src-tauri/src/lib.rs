//! ThingMaker Tauri host.
//!
//! This crate is deliberately thin (ADR-03): it wires the narrow command
//! surface in [`commands`] to the native supervisor and manages application
//! state (storage, live session actors, provider resolution). No generic RPC
//! tunnel, shell execution or unrestricted filesystem access is exposed.
//!
//! Window lifecycle (ARCH-02): closing the last window never silently stops
//! local work. Depending on the stored preference the window hides to the
//! tray, the app quits after stopping agents, or the renderer asks.

pub mod commands;
pub mod instance;
pub mod keep_awake;
pub mod titles;
pub mod remote;
pub mod state;

use tauri::{
    Emitter, Manager, RunEvent, WindowEvent,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};

use commands::app::{CloseBehavior, ask_or_quit, load_settings, show_main_window};

pub const CLOSE_REQUESTED_EVENT: &str = "thingmaker://close-requested";

/// Handle used to attach the rolling file layer once the data directory is
/// known (REL-05). Logs never carry prompt content or credentials.
type FileLayer = Option<Box<dyn tracing_subscriber::Layer<tracing_subscriber::Registry> + Send + Sync>>;

/// Brings data over from before the app was called ThingMaker.
///
/// The bundle identifier was `dev.claudex.desktop` and the database
/// `claudex.db`; a new identifier is a new data directory, which would start
/// the app empty. On the first start without a database, the old directory
/// is copied (never moved: it stays as it was, as a backup) and its database
/// renamed. The team socket is not copied: the running app makes its own.
fn migrate_legacy_data(data_dir: &std::path::Path) {
    if data_dir.join("thingmaker.db").exists() {
        return;
    }
    let Some(parent) = data_dir.parent() else { return };
    let legacy_id = if data_dir.ends_with("dev.thingmaker.desktop.dev") { "dev.claudex.desktop.dev" } else { "dev.claudex.desktop" };
    let legacy = parent.join(legacy_id);
    if !legacy.join("claudex.db").is_file() {
        return;
    }
    fn copy_tree(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().ends_with(".sock") {
                continue;
            }
            let kind = entry.file_type()?;
            let target = to.join(&name);
            if kind.is_dir() {
                copy_tree(&entry.path(), &target)?;
            } else if kind.is_file() {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }
    match copy_tree(&legacy, data_dir) {
        Ok(()) => {
            for suffix in ["", "-wal", "-shm"] {
                let old = data_dir.join(format!("claudex.db{suffix}"));
                if old.exists() {
                    let _ = std::fs::rename(&old, data_dir.join(format!("thingmaker.db{suffix}")));
                }
            }
            eprintln!("ThingMaker: brought data over from {}", legacy.display());
        }
        Err(error) => eprintln!("ThingMaker: could not bring data over from {}: {error}", legacy.display()),
    }
}

pub fn run() {
    use tracing_subscriber::{Layer, layer::SubscriberExt, util::SubscriberInitExt};
    // One global filter for both outputs: per-layer filters cannot live inside
    // a reloadable slot that starts empty (they would have no FilterId).
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let (file_layer, file_handle) = tracing_subscriber::reload::Layer::<FileLayer, tracing_subscriber::Registry>::new(None);
    let file_handle = std::sync::Arc::new(file_handle);
    tracing_subscriber::registry()
        .with(file_layer)
        .with(tracing_subscriber::fmt::layer().with_target(false))
        .with(filter)
        .init();
    // Kept alive for the process lifetime so buffered log lines are flushed.
    static LOG_GUARD: std::sync::OnceLock<tracing_appender::non_blocking::WorkerGuard> = std::sync::OnceLock::new();
    // Held for the process lifetime: this is the one ThingMaker on its data.
    static INSTANCE: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();

    let app = tauri::Builder::default()
        .on_page_load(|webview, payload| {
            if webview.label() == "main" && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
                && let Some(state) = webview.try_state::<state::AppState>()
            {
                let mut sessions = state.web_sessions.lock().unwrap_or_else(|e| e.into_inner());
                for (_, session) in sessions.extract_if(|id, _| id.starts_with("browser-")) {
                    if let Ok(session) = session {
                        tauri::async_runtime::spawn(async move { session.lock().await.close().await; });
                    }
                }
            }
        })
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let file_handle = std::sync::Arc::clone(&file_handle);
            let data_dir = app
                .path()
                .app_data_dir()
                .map_err(|error| format!("app data dir unavailable: {error}"))?;
            let mut instance = instance::hold(&data_dir);
            if let Ok(None) = instance {
                let window = app.get_webview_window("main");
                if let Some(window) = &window {
                    let _ = window.hide();
                }
                let Some(lock) = instance::ask_to_show(&data_dir, instance::PATIENCE) else {
                    tracing::info!("ThingMaker is already open on this data; closing this one");
                    std::process::exit(0);
                };
                instance = Ok(Some(lock));
                if let Some(window) = &window {
                    let _ = window.show();
                }
            }
            migrate_legacy_data(&data_dir);
            let logs_dir = data_dir.join("logs");
            if std::fs::create_dir_all(&logs_dir).is_ok() {
                commands::support::prune_logs(&data_dir);
                let appender = tracing_appender::rolling::daily(&logs_dir, "desktop.log");
                let (writer, guard) = tracing_appender::non_blocking(appender);
                let _ = LOG_GUARD.set(guard);
                let layer = tracing_subscriber::fmt::layer().with_ansi(false).with_target(true).with_writer(writer).boxed();
                let _ = file_handle.modify(|slot| *slot = Some(layer));
            }
            match instance {
                Ok(lock) => {
                    if let Some(lock) = lock {
                        let _ = INSTANCE.set(lock);
                    }
                    instance::answer(app.handle(), &data_dir);
                }
                // A disk without locks must not keep ThingMaker from opening.
                Err(error) => tracing::warn!(%error, "the data folder could not be locked; a second ThingMaker on it would not be noticed"),
            }
            let resource_dir = app.path().resource_dir().ok();
            let state = state::AppState::initialize(&data_dir, resource_dir.as_deref())
                .map_err(|error| format!("could not initialize desktop state: {error}"))?;
            commands::member_resources::install_bundled_skills(state.home.as_deref());
            app.manage(std::sync::Arc::new(thingmaker_voice::Service::new(&data_dir)));
            commands::member_resources::sweep_runs(&data_dir);
            app.manage(state);
            app.manage(commands::screen_stream::ScreenStreams::default());
            titles::set_app(app.handle());
            // Delegation is an addition, not a precondition: without its
            // socket, sessions open as plain ones.
            if let Err(error) = commands::delegation::start(app.handle()) {
                tracing::warn!(%error, "delegation unavailable");
            }
            // Big Thing runs in the host, whether or not a window is open.
            commands::bigthing::start(app.handle());
            commands::ultrareview::start(app.handle());
            // Temporary quick chats a crash left behind.
            commands::quick::mark_start();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Some(state) = handle.try_state::<state::AppState>() {
                    commands::quick::delete_temporary(&state, true).await;
                }
            });
            // Holds off idle sleep while anything above is working.
            keep_awake::start(app.handle());
            // Phone access through the Cloudflare relay; off until turned on in Settings.
            remote::start(app.handle(), data_dir.clone());
            // The crew widget, if Settings ask for it always.
            commands::crew::apply_widget(app.handle());

            let show = MenuItem::with_id(app, "show", "Show ThingMaker", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit and stop local tasks", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            let mut tray = TrayIconBuilder::with_id("main")
                .menu(&menu)
                .tooltip("ThingMaker")
                .show_menu_on_left_click(true)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main_window(app),
                    "quit" => {
                        ask_or_quit(app);
                    }
                    _ => {}
                });
            // A transparent silhouette, not the Dock tile. macOS template rendering
            // automatically supplies the right color for light and dark menu bars.
            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon.png"))?;
            tray = tray.icon(tray_icon).icon_as_template(cfg!(target_os = "macos"));
            tray.build(app)?;
            Ok(())
        })
        .on_page_load(|window, payload| {
            // React state is gone after navigation/reload. A sign-in process
            // must not outlive the renderer that owns its terminal.
            if window.label() == "main" && matches!(payload.event(), tauri::webview::PageLoadEvent::Started)
                && let Some(state) = window.try_state::<state::AppState>()
            {
                let mut generation = state.auth_terminal_generation.lock().unwrap_or_else(|p| p.into_inner());
                *generation += 1;
                state.terminals.close_private();
                state.auth_terminal_profiles.lock().unwrap_or_else(|p| p.into_inner()).clear();
            }
        })
        .on_window_event(|window, event| {
            if window.label() == commands::crew::WIDGET_LABEL {
                commands::crew::window_event(window, event);
                return;
            }
            if window.label() != "main" {
                return;
            }
            if matches!(event, WindowEvent::CloseRequested { .. } | WindowEvent::Focused(false))
                && let Some(voice) = window.app_handle().try_state::<std::sync::Arc<thingmaker_voice::Service>>()
            {
                voice.cancel_capture();
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let behavior = app
                    .try_state::<state::AppState>()
                    .map(|state| load_settings(&state).close_behavior)
                    .unwrap_or_default();
                match behavior {
                    CloseBehavior::Tray => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    CloseBehavior::Quit => {
                        api.prevent_close();
                        ask_or_quit(&app);
                    }
                    CloseBehavior::Ask => {
                        api.prevent_close();
                        let _ = window.emit(CLOSE_REQUESTED_EVENT, ());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::screen::screen_devices,
            commands::screen::screen_capture,
            commands::screen_stream::screen_stream_start,
            commands::screen_stream::screen_stream_stop,
            commands::screen_stream::screen_stream_ack,
            commands::screen_stream::screen_stream_heartbeat,
            commands::screen_tools::screen_tools_status,
            commands::screen_tools::screen_tools_install,
            commands::screen_tools::screen_tools_cancel,
            commands::workspace::execution_profiles,
            commands::workspace::workspace_inspect,
            commands::workspace::workspace_trust,
            commands::workspace::workspace_list,
            commands::workspace::workspace_remove,
            commands::workspace::workspace_pick,
            commands::workspace::reveal_in_finder,
            commands::workspace::open_in_terminal,
            commands::workspace::reveal_path,
            commands::workspace::quick_look,
            commands::wipe::workspace_wipe_sessions,
            commands::quick::quick_chat_list,
            commands::quick::quick_chat_create,
            commands::quick::quick_chat_set_temporary,
            commands::quick::quick_chat_delete,
            commands::rename::workspace_rename_folder,
            remote::remote_status,
            remote::remote_set_enabled,
            remote::remote_pair_start,
            remote::remote_pair_cancel,
            remote::remote_device_revoke,
            remote::remote_pick_apk,
            remote::remote_send_apk,
            remote::remote_set_connection,
            remote::remote_clear_access,
            commands::session::session_open,
            commands::session::session_subscribe,
            commands::session::session_snapshot,
            commands::session::session_background_output,
            commands::session::session_background_stop,
            commands::session::session_submit,
            commands::session::session_steer,
            commands::session::session_enqueue,
            keep_awake::keep_awake_status,
            commands::providers::provider_versions,
            commands::providers::provider_update,
            commands::providers::provider_install,
            commands::update::app_update_check,
            commands::update::app_update_install,
            keep_awake::keep_awake_refresh,
            commands::session::session_queue,
            commands::session::session_cancel,
            commands::session::session_set_config_option,
            commands::session::session_stop,
            commands::web::web_control,
            commands::web::web_browser_open,
            commands::artifact_view::artifact_view_show,
            commands::artifact_view::artifact_view_bounds,
            commands::artifact_view::artifact_view_hide,
            commands::session::session_list_open,
            commands::session::session_history,
            commands::session::session_token_usage,
            commands::session::outbox_list,
            commands::session::outbox_resolve,
            commands::terminal::terminal_open,
            commands::terminal::terminal_list,
            commands::terminal::terminal_subscribe,
            commands::terminal::terminal_write,
            commands::terminal::terminal_resize,
            commands::terminal::terminal_close,
            commands::terminal::terminal_export,
            commands::terminal::save_text_file,
            commands::skills::context_sources_for_workspace,
            commands::member_resources::member_resources_catalog,
            commands::member_resources::imported_skills_setup,
            commands::skills::config_read_file,
            commands::skills::config_write_file,
            commands::skills::skill_create,
            commands::skills::skill_import_pick,
            commands::skills::skill_import_from_paths,
            commands::skills::skill_import_annotate,
            commands::skills::skill_import_apply,
            commands::skills::skill_import_discard,
            commands::skills::skill_remove,
            commands::runtime_env::runtime_env_list,
            commands::runtime_env::runtime_env_set,
            commands::runtime_env::runtime_env_remove,
            commands::catalogs::catalog_sources,
            commands::catalogs::catalog_source_add,
            commands::catalogs::catalog_source_remove,
            commands::catalogs::catalog_refresh,
            commands::catalogs::catalog_token_set,
            commands::catalogs::catalog_items,
            commands::catalogs::catalog_skill_read,
            commands::catalogs::catalog_skill_install,
            commands::review::workspace_image,
            commands::review::generated_image,
            commands::review::local_image,
            commands::attachments::attachment_pick,
            commands::attachments::attachment_add_paths,
            commands::attachments::attachment_add_bytes,
            commands::attachments::attachment_preview,
            commands::attachments::workspace_search_files,
            commands::artifacts::artifacts_refresh,
            commands::artifacts::artifacts_list,
            commands::artifacts::artifact_read,
            commands::artifacts::artifacts_export_preview,
            commands::artifacts::artifacts_export,
            commands::support::support_bundle_preview,
            commands::support::storage_inspect,
            commands::support::cleanup_preview,
            commands::support::cleanup_run,
            commands::app::pref_get,
            commands::app::pref_set,
            commands::session::session_archive,
            commands::session::session_pin,
            commands::session::session_rename,
            commands::session::session_nest,
            commands::forks::session_nested_reports,
            commands::forks::session_reporting,
            commands::forks::session_set_reporting,
            commands::mcp::mcp_overview,
            commands::mcp::mcp_catalog,
            commands::mcp::mcp_parse,
            commands::mcp::mcp_install,
            commands::mcp::mcp_remove,
            commands::mcp::mcp_test,
            commands::ultrareview::ultra_review_list,
            commands::ultrareview::ultra_review_start,
            commands::ultrareview::ultra_review_cancel,
            commands::ultrareview::ultra_review_resume,
            commands::ultrareview::ultra_review_note,
            commands::ultrareview::ultra_review_decide,
            commands::ultrareview::ultra_review_delete,
            commands::ultrareview::ultra_review_pull_requests,
            commands::local::local_status,
            commands::local::local_start,
            commands::local::local_pull,
            commands::local::local_pull_cancel,
            commands::local::local_delete,
            commands::local::local_allow_loopback,
            commands::local::local_set_window,
            commands::local_images::local_images_status,
            commands::local_images::local_images_install,
            commands::local_images::local_images_install_cancel,
            commands::local_images::local_images_pull,
            commands::local_images::local_images_pull_cancel,
            commands::local_images::local_images_delete,
            commands::local_images::local_images_try,
            commands::accounts::accounts_list,
            commands::accounts::account_add,
            commands::accounts::account_rename,
            commands::accounts::account_remove,
            commands::accounts::account_set_active,
            commands::ultrareview::ultra_review_markdown,
            commands::ultrareview::ultra_review_post,
            commands::ultrareview::ultra_review_track_record,
            commands::bigthing::bigthing_start,
            commands::bigthing::bigthing_pause,
            commands::bigthing::bigthing_tick,
            commands::bigthing::bigthing_move,
            commands::bigthing::bigthing_verify,
            commands::bigthing::bigthing_run_check,
            commands::bigthing::bigthing_request_plan,
            commands::bigthing::bigthing_amend,
            commands::bigthing::bigthing_decide_plan_change,
            commands::bigthing::bigthing_answer,
            commands::bigthing::bigthing_decide_approval,
            commands::bigthing::bigthing_runtime,
            commands::bigthing::bigthing_briefing,
            commands::bigthing::bigthing_commits,
            commands::bigthing::bigthing_rollback,
            commands::bigthing::bigthing_merge,
            commands::bigthing::memory_list,
            commands::bigthing::memory_write,
            commands::bigthing::memory_delete,
            commands::odyssey::odyssey_read_plan,
            commands::odyssey::odyssey_adopt_plan,
            commands::odyssey::odyssey_for_session,
            commands::odyssey::odyssey_view,
            commands::odyssey::odyssey_repoint,
            commands::odyssey::odyssey_claude_preflight,
            commands::odyssey::odyssey_install_delegate,
            commands::odyssey::odyssey_list,
            commands::odyssey::odyssey_create,
            commands::odyssey::odyssey_edit_goal,
            commands::odyssey::odyssey_delete,
            commands::odyssey::odyssey_add_milestone,
            commands::odyssey::odyssey_edit_milestone,
            commands::odyssey::odyssey_reorder_milestones,
            commands::odyssey::odyssey_delete_milestone,
            commands::odyssey::odyssey_set_state,
            commands::odyssey::odyssey_record_continuation,
            commands::odyssey::odyssey_set_milestone_state,
            commands::odyssey::odyssey_record_report,
            commands::odyssey::odyssey_record_check,
            commands::odyssey::odyssey_run_check,
            commands::odyssey::odyssey_install_skill,
            commands::odyssey::odyssey_set_plan,
            commands::odyssey::odyssey_plan_document,
            commands::odyssey::odyssey_inspect_refs,
            commands::odyssey::odyssey_amend_add,
            commands::odyssey::odyssey_amend_list,
            commands::odyssey::odyssey_amend_document,
            commands::odyssey::odyssey_amend_set_state,
            commands::odyssey::odyssey_amend_mark_told,
            commands::odyssey::odyssey_journal_append,
            commands::odyssey::odyssey_add_step,
            commands::odyssey::odyssey_set_step_state,
            commands::odyssey::odyssey_delete_step,
            commands::odyssey::odyssey_edit_step,
            commands::odyssey::odyssey_assign_step,
            commands::odyssey::odyssey_reorder_steps,
            commands::odyssey::odyssey_plan_change_add,
            commands::odyssey::odyssey_plan_change_list,
            commands::odyssey::odyssey_plan_change_decide,
            commands::odyssey::odyssey_question_add,
            commands::odyssey::odyssey_question_list,
            commands::odyssey::odyssey_question_settle,
            commands::odyssey::odyssey_checkpoint,
            commands::odyssey::odyssey_usage_sample_add,
            commands::odyssey::odyssey_spend_model,
            commands::odyssey::odyssey_workspace_notes,
            commands::session::session_records,
            commands::providers::open_external,
            commands::providers::providers_status,
            commands::providers::provider_set_location,
            commands::providers::provider_login_start,
            commands::providers::provider_login_terminal,
            commands::providers::provider_login_cancel,
            commands::providers::provider_models,
            commands::providers::provider_quota,
            commands::providers::provider_account_quota,
            commands::providers::provider_logout,
            commands::delegation::delegation_combo_get,
            commands::continuity::continuity_save,
            commands::continuity::continuity_attach,
            commands::continuity::continuity_read,
            commands::delegation::delegation_combo_set,
            commands::delegation::delegation_default_combo_get,
            commands::delegation::delegation_default_combo_set,
            commands::delegation::delegation_chat,
            commands::delegation::delegation_jobs,
            commands::delegation::delegation_job_cancel,
            commands::delegation::delegation_quota,
            commands::delegation::delegation_job_retry,
            commands::open_jobs::interrupted_jobs,
            commands::open_jobs::interrupted_jobs_relaunch,
            commands::open_jobs::interrupted_jobs_discard,
            commands::delegation::delegation_job_quota_targets,
            commands::delegation::session_quota_targets,
            commands::delegation::delegation_job_quota_resolve,
            commands::delegation::delegation_retry_policy_get,
            commands::delegation::delegation_retry_policy_set,
            commands::delegation::delegation_wait_out_limits,
            commands::suggestions::reply_suggest,
            commands::voice::voice_status,
            commands::voice::voice_permission,
            commands::voice::voice_remove,
            commands::voice::voice_download,
            commands::voice::voice_cancel_download,
            commands::voice::voice_devices,
            commands::voice::voice_start,
            commands::voice::voice_stop,
            commands::voice::voice_cleanup,
            commands::app::settings_get,
            commands::app::settings_set,
            commands::delegation::quota_cooldowns_get,
            commands::delegation::quota_cooldowns_reset,
            commands::crew::crew_publish,
            commands::crew::crew_summary,
            commands::crew::crew_open,
            commands::crew::crew_widget_fit,
            commands::crew::crew_widget_reset,
            commands::app::app_hide_to_tray,
            commands::app::app_quit,
            commands::app::app_quit_dismissed,
            commands::app::confirm_dialog,
            commands::app::app_activity,
            commands::review::workspace_list_dir,
            commands::review::file_read,
            commands::review::file_write_checked,
            commands::review::review_capture_baseline,
            commands::review::review_baselines,
            commands::review::review_diff,
            commands::git::git_info,
            commands::git::git_stage,
            commands::git::git_unstage,
            commands::git::git_revert_file,
            commands::git::git_apply_hunk,
            commands::git::git_commit,
            commands::git::git_push,
            commands::git::review_file_versions,
            commands::git::worktree_list,
            commands::git::worktree_create,
            commands::git::worktree_remove_preview,
            commands::git::worktree_remove,
            commands::git::worktree_pin,
            commands::git::open_in_editor,
        ])
        .build(tauri::generate_context!())
        .expect("error while building ThingMaker");

    app.run(|app, event| {
        // Quitting from the app menu (⌘Q) goes through the same quit as the
        // tray's, so temporary quick chats are deleted first. `app.exit` at
        // its end comes back with a code and is let through.
        if let RunEvent::ExitRequested { code: None, api, .. } = &event {
            api.prevent_exit();
            ask_or_quit(app);
        }
        // A restart (an update) starts the next ThingMaker right after this.
        if let RunEvent::Exit = &event {
            commands::app::note_quitting();
        }
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = event {
            show_main_window(app);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (app, event);
    });
}
