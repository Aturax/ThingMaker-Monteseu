//! Shared Claude/Codex/Gemini member-resource catalog. Server secrets stay in Rust.
use std::path::{Path, PathBuf};
use serde::Serialize;
use std::collections::HashMap;
use tauri::State;
use thingmaker_supervisor::{DesktopError, agents::{Provider, accounts, gemini}, delegation::{StartBlock, WorkerSlot, start_block},
    integrations::member_resources::{self, ResourceCatalog, ResolvedResources}};
use crate::state::AppState;
use super::{CommandResult, storage_error};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogView {
    #[serde(flatten)]
    catalog: ResourceCatalog,
    problem: Option<String>,
}

/// Skills shipped inside ThingMaker, installed in its own skills folder so
/// every agent's selector offers them.
const BUNDLED_SKILLS: [(&str, &str); 1] = [("big-thing", super::odyssey::SKILL_MD)];

/// Once, when the application starts: listing resources never writes. A
/// skill the person edited or removed there is left as they left it.
pub fn install_bundled_skills(home: Option<&Path>) {
    let Some(home) = home else { return };
    if let Err(error) = member_resources::install_bundled_skills(&member_resources::thingmaker_skills_root(home), &BUNDLED_SKILLS) {
        tracing::warn!(%error, "ThingMaker's own skills could not be installed");
    }
}

/// The person's home and the folders of the Claude and Codex accounts in use.
fn homes(state: &AppState) -> CommandResult<(PathBuf, PathBuf, PathBuf)> {
    let home = state.home.as_deref().ok_or_else(|| DesktopError::not_ready("HOME is not set"))?;
    let folder = state.try_account_folder(Provider::Claude, None)?.or_else(|| accounts::main_folder(Provider::Claude, home))
        .ok_or_else(|| DesktopError::not_ready("Claude account folder is unavailable"))?;
    let codex_folder = state.try_account_folder(Provider::Codex, None)?.or_else(|| accounts::main_folder(Provider::Codex, home))
        .ok_or_else(|| DesktopError::not_ready("Codex account folder is unavailable"))?;
    Ok((home.to_path_buf(), folder, codex_folder))
}

fn workspace_root(state: &AppState, workspace_id: Option<String>) -> CommandResult<Option<PathBuf>> {
    workspace_id.map(|id| state.with_storage(|s| s.workspace_get(&id)).map_err(storage_error)?
        .map(|record| PathBuf::from(record.canonical_root)).ok_or_else(|| DesktopError::not_ready("Workspace not found"))).transpose()
}

fn catalog_for(state: &AppState, root: Option<&Path>) -> CommandResult<ResourceCatalog> {
    let (home, folder, codex_folder) = homes(state)?;
    let images = thingmaker_supervisor::agents::local::images::ImageHome::new(&state.data_dir);
    Ok(member_resources::catalog_with_homes(&home, &folder, &codex_folder, root)?.with_local_images(thingmaker_supervisor::agents::local::images::readiness(&images)))
}

/// The private homes of the Gemini workers with Custom resources now running.
fn runs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("member-runs")
}

/// Once, when the application starts: the homes a crash left behind. Off the
/// main thread, and never one still in use (`gemini::member_home`).
pub fn sweep_runs(data_dir: &Path) {
    let runs = runs_dir(data_dir);
    let _ = std::thread::Builder::new().name("member-home-sweep".into()).spawn(move || gemini::member_home::sweep(&runs));
}

/// Asks the installed `agy` whether it keeps to a private home, unless this
/// build of it already answered. Seconds the first time, and no model turn.
pub async fn check_gemini(state: &AppState) -> Result<(), StartBlock> {
    if !cfg!(windows) { return Err(StartBlock::PlatformUnsupported) }
    let program = gemini_program(state)?;
    tauri::async_runtime::spawn_blocking(move || gemini::verify::ensure(&program)).await
        .unwrap_or_else(|_| Err(StartBlock::EnvironmentCheckUnfinished { reason: "the check stopped".into() }))
}

fn gemini_program(state: &AppState) -> Result<PathBuf, StartBlock> {
    state.resolve_provider(Provider::Gemini).map(|resolved| resolved.program).map_err(|error| StartBlock::ResourceUnavailable { reason: error.message })
}

fn check_harness(state: &AppState, provider: Provider) -> CommandResult<()> {
    let resolved = state.resolve_provider(provider)?;
    if provider == Provider::Codex { return Ok(()) }
    let script = resolved.prefix_args.first().ok_or_else(|| DesktopError::not_ready("Claude ACP adapter script is unavailable"))?;
    member_resources::check_harness(Path::new(script))
}

fn local_catalog(state: &AppState, catalog: ResourceCatalog, root: Option<&Path>, harness: Provider, environment: &HashMap<String, String>) -> ResourceCatalog {
    let catalog = catalog.local_only();
    #[cfg(windows)]
    {
        let mut roots: Vec<_> = root.map(Path::to_owned).into_iter().collect();
        roots.push(thingmaker_supervisor::agents::local::local_home(&state.data_dir));
        roots.extend(["ProgramFiles", "ProgramFiles(x86)"].iter().filter_map(std::env::var_os).map(PathBuf::from));
        if let Some(windows) = std::env::var_os("SystemRoot") { roots.push(PathBuf::from(windows).join("System32")); }
        if let Some(user) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(user).join("Packages").join(thingmaker_appcontainer::PROFILE_NAME).join("AC"));
        }
        let mut env = environment.clone();
        if let Ok(provider) = state.resolve_provider(harness) {
            if let Some(dir) = provider.program.parent() {
                roots.push(dir.to_owned());
                let path = std::iter::once(dir.to_owned()).chain(std::env::split_paths(env.get("PATH").map(String::as_str).unwrap_or_default()));
                if let Ok(path) = std::env::join_paths(path) { env.insert("PATH".into(), path.to_string_lossy().into_owned()); }
            }
            if harness == Provider::Claude && let Some(dir) = provider.prefix_args.first().and_then(|script| super::session::adapter_package_root(Path::new(script))) {
                roots.push(dir);
            }
        }
        catalog.windows_stdio(root, &roots, &env)
    }
    #[cfg(not(windows))]
    { let _ = (state, root, harness, environment); catalog }
}

#[tauri::command]
pub async fn member_resources_catalog(workspace_id: Option<String>, provider: Provider, local: Option<bool>, state: State<'_, AppState>) -> CommandResult<CatalogView> {
    if !matches!(provider, Provider::Claude | Provider::Codex | Provider::Gemini) { return Err(DesktopError::unsupported("Member resources require Claude Code, Codex or Gemini")) }
    let root = workspace_root(&state, workspace_id)?;
    let catalog = catalog_for(&state, root.as_deref())?.for_provider(provider);
    let local = local.unwrap_or(false);
    let catalog = if local {
        let env = super::session::launch_environment(&state).resolve(std::env::vars()).into_iter().collect();
        local_catalog(&state, catalog, root.as_deref(), provider, &env)
    } else { catalog };
    let problem = if provider == Provider::Gemini {
        check_gemini(&state).await.err().or_else(|| root.as_deref().and_then(member_resources::gemini::workspace_problem)).map(|block| block.reason())
    } else { check_harness(&state, provider).err().map(|error| error.message) };
    Ok(CatalogView { catalog, problem })
}

/// Copies a provider's skills into ~/.thingmaker/imported-skills, or brings
/// those copies up to date. Only this writes them: listing the catalog and
/// starting a member read what the last import left. The workspace adds the
/// plugins installed for that project; copies made for other projects and
/// accounts stay. Off the main thread: a first import copies whole plugins.
#[tauri::command]
pub async fn imported_skills_setup(provider: String, workspace_id: Option<String>, state: State<'_, AppState>) -> CommandResult<member_resources::ImportStatus> {
    let (home, folder, codex_folder) = homes(&state)?;
    let root = workspace_root(&state, workspace_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        member_resources::import_skills(&home, &folder, &codex_folder, root.as_deref(), &provider)?.imports.into_iter().find(|status| status.provider == provider)
            .ok_or_else(|| DesktopError::unsupported("Skills cannot be imported from this provider"))
    }).await.map_err(|error| DesktopError::io(format!("The import did not finish: {error}")))?
}

pub fn resolve(state: &AppState, root: &Path, slot: &WorkerSlot) -> CommandResult<Option<ResolvedResources>> {
    if slot.provider == Provider::Gemini && slot.resources.is_some() {
        return resolve_gemini(state, root, slot).map_err(|block| DesktopError::unsupported(block.reason()));
    }
    resolve_for(state, root, slot.provider, slot.model.as_deref(), slot.resources.as_ref())
}

/// Whether a member can start as it is saved: the answer `list_workers`, job
/// routing, the quota picker and the launch itself share. `slot` carries the
/// account it resolves to. Runs nothing: `check_gemini` has asked `agy` before.
pub fn can_start(state: &AppState, root: &Path, slot: &WorkerSlot) -> Result<(), StartBlock> {
    if let Some(block) = start_block(slot.provider, slot.model.as_deref(), slot.account_id.as_deref(), slot.resources.as_ref()) { return Err(block) }
    match slot.provider {
        Provider::Gemini => { resolve_gemini(state, root, slot)?; }
        Provider::Claude | Provider::Codex => {
            preview_for(state, root, slot.provider, slot.model.as_deref(), slot.resources.as_ref())
                .map_err(|error| StartBlock::ResourceUnavailable { reason: error.message })?;
        }
        _ => {}
    }
    Ok(())
}

fn resolve_gemini(state: &AppState, root: &Path, slot: &WorkerSlot) -> Result<Option<ResolvedResources>, StartBlock> {
    let Some(selection) = &slot.resources else { return Ok(None) };
    let unavailable = |error: DesktopError| StartBlock::ResourceUnavailable { reason: error.message };
    gemini::verify::known(&gemini_program(state)?)?;
    check_size(selection).map_err(unavailable)?;
    let catalog = catalog_for(state, Some(root)).map_err(unavailable)?.for_provider(Provider::Gemini);
    let environment = super::session::launch_environment(state).resolve(std::env::vars()).into_iter().collect();
    let resolved = member_resources::gemini::resolve(&catalog, selection, &environment, root)?;
    check_names(&resolved).map_err(unavailable)?;
    #[cfg(any(windows, target_os = "macos"))]
    if resolved.builtin_web { super::web::installed_runtime(state).map_err(|reason| StartBlock::ResourceUnavailable { reason })?; }
    Ok(Some(resolved))
}

/// Why a session of its own, new, reopened or forked, cannot have this
/// selection. Workers go through [`can_start`] instead.
pub fn direct_session_block(provider: Provider, recorded: bool, selection: Option<&member_resources::ResourceSelection>) -> Option<StartBlock> {
    selection.filter(|_| provider == Provider::Gemini)?;
    Some(if recorded { StartBlock::ReopenUnsupported } else { StartBlock::DirectSessionUnsupported })
}

/// Makes a Gemini worker's private home and starts the launch on it, with
/// whatever servers of ThingMaker's own the session was given.
pub fn apply_gemini(state: &AppState, resolved: ResolvedResources, config: &mut thingmaker_supervisor::supervisor::SessionActorConfig) -> CommandResult<()> {
    let home = state.home.as_deref().ok_or_else(|| DesktopError::not_ready("HOME is not set"))?;
    let servers = std::mem::take(&mut config.mcp_servers);
    member_resources::gemini::apply(resolved, servers, &mut config.launch, &runs_dir(&state.data_dir), home)
}

fn check_size(selection: &member_resources::ResourceSelection) -> CommandResult<()> {
    if selection.skills.len() + selection.mcps.len() > 5000 { return Err(DesktopError::limit_exceeded("Too many selected resources")) }
    Ok(())
}

fn check_names(resolved: &ResolvedResources) -> CommandResult<()> {
    if resolved.mcps.contains_key(thingmaker_supervisor::delegation::mcp::SERVER_NAME) {
        return Err(DesktopError::conflict("A selected server uses ThingMaker's reserved team-server name"));
    }
    Ok(())
}

/// Refuses the launch when a built-in the worker selected did not make it into
/// the session's servers: a Gemini worker never starts with less than it was given.
pub fn require_builtins(web: Option<&Result<super::web::Connection, String>>, images: bool, servers: &[serde_json::Value]) -> CommandResult<()> {
    if let Some(Err(reason)) = web { return Err(DesktopError::not_ready(reason.clone())) }
    let name = thingmaker_supervisor::agents::local::images_mcp::SERVER_NAME;
    if images && !servers.iter().any(|server| server["name"] == name) {
        return Err(DesktopError::not_ready("Local images stopped being available on this computer."));
    }
    Ok(())
}

pub fn resolve_for(state: &AppState, root: &Path, provider: Provider, model: Option<&str>, selection: Option<&member_resources::ResourceSelection>) -> CommandResult<Option<ResolvedResources>> {
    let resolved = preview_for(state, root, provider, model, selection)?;
    if let Some(resolved) = &resolved { resolved.hold(); }
    Ok(resolved)
}

/// [`resolve_for`] for a question rather than a launch: it changes nothing.
fn preview_for(state: &AppState, root: &Path, provider: Provider, model: Option<&str>, selection: Option<&member_resources::ResourceSelection>) -> CommandResult<Option<ResolvedResources>> {
    let Some(selection) = selection else { return Ok(None) };
    // The same answer the team list uses. After it, the harness is Claude or
    // Codex: a Gemini worker is resolved above, and a session of its own never.
    if let Some(block) = direct_session_block(provider, false, Some(selection)).or_else(|| start_block(provider, model, None, Some(selection))) {
        return Err(DesktopError::unsupported(block.reason()));
    }
    let harness = if provider == Provider::Local { model.and_then(thingmaker_supervisor::agents::local::agent_harness).unwrap_or(provider) } else { provider };
    check_size(selection)?;
    check_harness(state, harness)?;
    let catalog = catalog_for(state, Some(root))?.for_provider(harness);
    let environment = super::session::launch_environment(state).resolve(std::env::vars()).into_iter().collect();
    let catalog = if provider == Provider::Local { local_catalog(state, catalog, Some(root), harness, &environment) } else { catalog };
    let resolved = member_resources::preview(&catalog, selection, &environment)?;
    check_names(&resolved)?;
    Ok(Some(resolved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gemini_selection_is_for_workers_only_and_inheriting_is_untouched() {
        let custom = member_resources::ResourceSelection::default();
        assert_eq!(direct_session_block(Provider::Gemini, false, Some(&custom)), Some(StartBlock::DirectSessionUnsupported));
        assert_eq!(direct_session_block(Provider::Gemini, true, Some(&custom)), Some(StartBlock::ReopenUnsupported));
        assert_eq!(direct_session_block(Provider::Gemini, true, None), None);
        for provider in [Provider::Claude, Provider::Codex, Provider::Local] {
            assert_eq!(direct_session_block(provider, true, Some(&custom)), None);
        }
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::initialize(dir.path(), None).unwrap();
        let slot = |account: Option<&str>, resources| WorkerSlot { name: "flash".into(), provider: Provider::Gemini, account_id: account.map(str::to_string), model: None, effort: None, capabilities: vec![], note: None, prompt: None, resources };
        // Asked of nothing: not the program, the account or the workspace.
        let nowhere = dir.path().join("gone");
        assert_eq!(can_start(&state, &nowhere, &slot(Some("work"), None)), Ok(()));
        assert!(resolve(&state, &nowhere, &slot(None, None)).unwrap().is_none());
        let refused = can_start(&state, &nowhere, &slot(Some("work"), Some(custom.clone())));
        assert_eq!(refused, Err(if cfg!(windows) { StartBlock::ExtraAccountUnsupported } else { StartBlock::PlatformUnsupported }));
        assert!(resolve_for(&state, dir.path(), Provider::Gemini, None, Some(&custom)).err().unwrap().message.contains("only as a team worker"));
    }

    #[test]
    fn a_codex_member_whose_skill_is_gone_is_blocked_before_it_is_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let (home, root) = (dir.path().join("home"), dir.path().join("project"));
        for folder in [home.join(".claude"), home.join(".codex"), root.clone()] { std::fs::create_dir_all(folder).unwrap(); }
        let mut state = AppState::initialize(&dir.path().join("data"), None).unwrap();
        state.home = Some(home);
        let location = crate::state::ProviderLocation { program: dir.path().join("unused-codex"), script: None };
        state.with_storage(|s| s.setting_set(crate::state::PROVIDER_LOCATION_KEY, "provider:codex", &location)).unwrap();
        let slot = |skills: &[&str]| WorkerSlot { name: "sol".into(), provider: Provider::Codex, account_id: None, model: None, effort: None, capabilities: vec![], note: None, prompt: None,
            resources: Some(member_resources::ResourceSelection { skills: skills.iter().map(|id| id.to_string()).collect(), ..Default::default() }) };
        assert_eq!(can_start(&state, &root, &slot(&[])), Ok(()));
        let block = can_start(&state, &root, &slot(&["skill:user:gone"])).unwrap_err();
        assert!(block.reason().contains("skill:user:gone is missing"), "{block:?}");
    }

    #[test]
    fn a_gemini_worker_is_not_started_without_a_built_in_it_selected() {
        let images = serde_json::json!({ "name": thingmaker_supervisor::agents::local::images_mcp::SERVER_NAME });
        assert!(require_builtins(None, false, &[]).is_ok());
        assert!(require_builtins(None, true, &[images]).is_ok());
        assert!(require_builtins(None, true, &[]).is_err());
        assert_eq!(require_builtins(Some(&Err("The web runtime is missing.".into())), false, &[]).unwrap_err().message, "The web runtime is missing.");
    }

    #[test]
    fn importing_skills_has_one_name_everywhere_and_none_on_the_phone() {
        let name = "imported_skills_setup";
        // The renderer calls the name the contracts give it, and the host registers that command.
        assert!(include_str!("../../../../../packages/contracts/src/index.ts").contains(&format!("importedSkillsSetup: \"{name}\"")));
        assert!(include_str!("../lib.rs").contains(&format!("commands::member_resources::{name},")));
        // It copies files into the person's home: a paired phone cannot ask for it.
        assert!(!crate::remote::dispatch::ALLOWED.contains(&name));
    }
}
