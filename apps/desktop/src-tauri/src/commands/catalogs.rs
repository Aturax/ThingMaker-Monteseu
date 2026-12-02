//! Team catalogs: the sources the person added, fetching them, what they
//! offer, and installing a catalog's skill.
//!
//! The sources list (and whether the person removed the default catalog)
//! lives in the settings; each catalog's copy and what its last fetch found
//! live under the data folder, in `catalogs/`. A token stored for a source
//! stays in the system keychain: the settings only say one exists, and it is
//! never logged, echoed back or put on a command line. None of these
//! commands is reachable from the phone.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::State;
use thingmaker_supervisor::{
    DesktopError,
    catalogs::{
        self, CatalogItem, CatalogProblem, CatalogSkillPreview, CatalogSnapshot, CatalogSource, CatalogStatus, DEFAULT_CATALOG_ID,
        DEFAULT_CATALOG_LOCATION, FetchOptions, Remote, install, location,
    },
    integrations::member_resources,
};

use super::{CommandResult, storage_error};
use crate::state::{AppState, StorageHandle};

const SETTINGS_KEY: &str = "catalog_sources";
const SETTINGS_SCOPE: &str = "catalogs";
const TOKEN_SERVICE: &str = "dev.thingmaker.desktop.catalog-token";
/// Credential Manager blobs are capped at 2560 bytes on Windows.
const MAX_TOKEN_BYTES: usize = 2048;
/// How many catalogs are fetched at once when all are refreshed.
const PARALLEL_FETCHES: usize = 4;

/// What the settings hold: the sources, the default among them unless the
/// person removed it, which is remembered so it does not come back.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogSettings {
    #[serde(default)]
    sources: Vec<StoredSource>,
    #[serde(default)]
    default_removed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSource {
    id: String,
    location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
    #[serde(default)]
    has_token: bool,
}

impl StoredSource {
    fn default_catalog() -> Self {
        Self { id: DEFAULT_CATALOG_ID.into(), location: DEFAULT_CATALOG_LOCATION.into(), branch: None, has_token: false }
    }

    fn view(&self) -> CatalogSource {
        CatalogSource { id: self.id.clone(), location: self.location.clone(), branch: self.branch.clone(), is_default: self.id == DEFAULT_CATALOG_ID, has_token: self.has_token }
    }
}

/// Serializes changes to the sources list, which are read, changed and written back.
static SETTINGS_LOCK: Mutex<()> = Mutex::new(());

/// One lock per catalog, so two fetches of it never swap copies at once.
fn fetch_lock(id: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(locks.entry(id.to_string()).or_default())
}

fn load(storage: &StorageHandle) -> CommandResult<CatalogSettings> {
    let mut settings = storage.with_storage(|s| s.setting_get::<CatalogSettings>(SETTINGS_KEY, SETTINGS_SCOPE)).map_err(storage_error)?.unwrap_or_default();
    // Only ids ThingMaker made are used as folder names.
    settings.sources.retain(|source| location::valid_source_id(&source.id));
    if !settings.default_removed && !settings.sources.iter().any(|source| source.id == DEFAULT_CATALOG_ID) {
        settings.sources.insert(0, StoredSource::default_catalog());
    }
    Ok(settings)
}

fn save(storage: &StorageHandle, settings: &CatalogSettings) -> CommandResult<()> {
    storage.with_storage(|s| s.setting_set(SETTINGS_KEY, SETTINGS_SCOPE, settings)).map_err(storage_error)
}

fn find(settings: &CatalogSettings, id: &str) -> CommandResult<StoredSource> {
    settings.sources.iter().find(|source| source.id == id).cloned().ok_or_else(|| DesktopError::not_ready("There is no catalog with that id."))
}

fn catalogs_dir(state: &AppState) -> PathBuf {
    state.data_dir.join("catalogs")
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_millis() as u64).unwrap_or(0)
}

fn status(dir: &Path, source: &StoredSource) -> CatalogStatus {
    CatalogStatus { source: source.view(), snapshot: catalogs::load_snapshot(dir, &source.id).unwrap_or_default() }
}

/// Fetches one source with its token, if it has one, and returns its status.
fn fetch_source(dir: &Path, source: &StoredSource) -> CatalogStatus {
    let lock = fetch_lock(&source.id);
    let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let snapshot = match Remote::parse(&source.location) {
        Ok(remote) => {
            let token = if source.has_token && remote.https_origin().is_some() {
                match token_store::get(&source.id) {
                    Ok(token) => token.and_then(|bytes| String::from_utf8(bytes).ok()),
                    Err(error) => {
                        tracing::warn!(catalog = %source.id, error = %error.message, "a catalog's token could not be read from the keychain");
                        None
                    }
                }
            } else {
                None
            };
            catalogs::refresh(dir, &source.id, &remote, source.branch.as_deref(), &FetchOptions { token, ..FetchOptions::default() }, now_ms())
        }
        // Stored before a rule tightened: shown, never fetched.
        Err(message) => CatalogSnapshot { problem: Some(CatalogProblem::invalid(message)), ..catalogs::load_snapshot(dir, &source.id).unwrap_or_default() },
    };
    CatalogStatus { source: source.view(), snapshot }
}

/// Fetches several sources, a few at a time, in their order.
fn fetch_all(dir: &Path, sources: &[StoredSource]) -> Vec<CatalogStatus> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<CatalogStatus>>> = Mutex::new(vec![None; sources.len()]);
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL_FETCHES.min(sources.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(source) = sources.get(index) else { break };
                    let status = fetch_source(dir, source);
                    results.lock().unwrap_or_else(|poisoned| poisoned.into_inner())[index] = Some(status);
                }
            });
        }
    });
    results.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner()).into_iter().flatten().collect()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> CommandResult<T> + Send + 'static) -> CommandResult<T> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|error| DesktopError::io(error.to_string()))?
}

/// The sources and what their last fetch found, from disk only.
#[tauri::command]
pub fn catalog_sources(state: State<'_, AppState>) -> CommandResult<Vec<CatalogStatus>> {
    let dir = catalogs_dir(&state);
    Ok(load(&state.inner_arc())?.sources.iter().map(|source| status(&dir, source)).collect())
}

/// Checks and stores a new source, then fetches it. A fetch that fails
/// still adds it, with the problem, so the person sees why.
#[tauri::command]
pub async fn catalog_source_add(location: String, branch: Option<String>, state: State<'_, AppState>) -> CommandResult<CatalogStatus> {
    let remote = Remote::parse(&location).map_err(DesktopError::unsupported)?;
    let branch = location::parse_branch(branch.as_deref()).map_err(DesktopError::unsupported)?;
    let id = location::source_id(&remote, branch.as_deref());
    let source = StoredSource { id: id.clone(), location: location.trim().to_string(), branch, has_token: false };
    let storage = state.inner_arc();
    {
        let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut settings = load(&storage)?;
        if settings.sources.iter().any(|existing| existing.id == id) {
            return Err(DesktopError::conflict("That catalog is already in the list."));
        }
        if id == DEFAULT_CATALOG_ID {
            settings.default_removed = false;
            settings.sources.insert(0, source.clone());
        } else {
            settings.sources.push(source.clone());
        }
        save(&storage, &settings)?;
    }
    let dir = catalogs_dir(&state);
    blocking(move || Ok(fetch_source(&dir, &source))).await
}

/// Removes a source, its token and its copy. The default catalog, once
/// removed, stays removed until the person adds it again.
#[tauri::command]
pub async fn catalog_source_remove(id: String, state: State<'_, AppState>) -> CommandResult<()> {
    let storage = state.inner_arc();
    let dir = catalogs_dir(&state);
    blocking(move || {
        let removed = {
            let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut settings = load(&storage)?;
            let source = find(&settings, &id)?;
            if source.has_token {
                token_store::delete(&source.id)?;
            }
            settings.sources.retain(|existing| existing.id != id);
            if id == DEFAULT_CATALOG_ID {
                settings.default_removed = true;
            }
            save(&storage, &settings)?;
            source
        };
        let lock = fetch_lock(&removed.id);
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Err(error) = catalogs::remove_copy(&dir, &removed.id) {
            tracing::warn!(catalog = %removed.id, %error, "a removed catalog's copy could not be deleted");
        }
        Ok(())
    })
    .await
}

/// Fetches one source, or all of them, and returns every status.
#[tauri::command]
pub async fn catalog_refresh(id: Option<String>, state: State<'_, AppState>) -> CommandResult<Vec<CatalogStatus>> {
    let storage = state.inner_arc();
    let dir = catalogs_dir(&state);
    blocking(move || {
        let settings = load(&storage)?;
        match id {
            Some(id) => {
                let fetched = fetch_source(&dir, &find(&settings, &id)?);
                Ok(settings.sources.iter().map(|source| if source.id == id { fetched.clone() } else { status(&dir, source) }).collect())
            }
            None => Ok(fetch_all(&dir, &settings.sources)),
        }
    })
    .await
}

/// Stores or deletes a source's access token in the system keychain. Only
/// https sources send one.
#[tauri::command]
pub fn catalog_token_set(id: String, token: Option<String>, state: State<'_, AppState>) -> CommandResult<()> {
    let storage = state.inner_arc();
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut settings = load(&storage)?;
    let source = find(&settings, &id)?;
    let token = token.map(|token| token.trim().to_string()).filter(|token| !token.is_empty());
    match &token {
        Some(token) => {
            if Remote::parse(&source.location).ok().and_then(|remote| remote.https_origin().map(str::to_string)).is_none() {
                return Err(DesktopError::unsupported("A token is only sent to https catalogs. For SSH, your SSH keys are used."));
            }
            if token.len() > MAX_TOKEN_BYTES || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(DesktopError::unsupported(format!("A token is one line of at most {MAX_TOKEN_BYTES} characters, without spaces.")));
            }
            token_store::set(&id, token.as_bytes())?;
        }
        None => token_store::delete(&id)?,
    }
    for stored in settings.sources.iter_mut().filter(|stored| stored.id == id) {
        stored.has_token = token.is_some();
    }
    save(&storage, &settings)
}

/// Everything the readable catalogs, or one, offer, from their copies.
#[tauri::command]
pub async fn catalog_items(id: Option<String>, state: State<'_, AppState>) -> CommandResult<Vec<CatalogItem>> {
    let storage = state.inner_arc();
    let dir = catalogs_dir(&state);
    blocking(move || {
        let settings = load(&storage)?;
        let sources = match &id {
            Some(id) => vec![find(&settings, id)?],
            None => settings.sources,
        };
        Ok(sources.iter().flat_map(|source| catalogs::items(&dir, &source.id)).collect())
    })
    .await
}

/// A catalog skill's SKILL.md and files, for reading before installing it.
#[tauri::command]
pub async fn catalog_skill_read(catalog_id: String, path: String, state: State<'_, AppState>) -> CommandResult<CatalogSkillPreview> {
    let storage = state.inner_arc();
    let dir = catalogs_dir(&state);
    blocking(move || {
        let source = find(&load(&storage)?, &catalog_id)?;
        install::skill_preview(&catalogs::copy_dir(&dir, &source.id), &path)
    })
    .await
}

/// Copies a catalog skill into ThingMaker's own skills folder and returns
/// the id the skills catalog lists it under (`skill:thingmaker:<folder>`).
#[tauri::command]
pub async fn catalog_skill_install(catalog_id: String, path: String, state: State<'_, AppState>) -> CommandResult<String> {
    let storage = state.inner_arc();
    let dir = catalogs_dir(&state);
    let home = state.home.clone().ok_or_else(|| DesktopError::not_ready("HOME is not set"))?;
    blocking(move || {
        let source = find(&load(&storage)?, &catalog_id)?;
        let lock = fetch_lock(&source.id);
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        install::install_skill(&catalogs::copy_dir(&dir, &source.id), &path, &member_resources::thingmaker_skills_root(&home))
    })
    .await
}

/// Per-source tokens in the system keychain, one item per source id.
#[cfg(target_os = "macos")]
mod token_store {
    use super::TOKEN_SERVICE;
    use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};
    use thingmaker_supervisor::DesktopError;

    const NOT_FOUND: i32 = -25300; // errSecItemNotFound

    pub fn set(id: &str, value: &[u8]) -> Result<(), DesktopError> {
        set_generic_password(TOKEN_SERVICE, id, value).map_err(|error| DesktopError::io(format!("The keychain refused to store the token: {error}")))
    }

    pub fn get(id: &str) -> Result<Option<Vec<u8>>, DesktopError> {
        match get_generic_password(TOKEN_SERVICE, id) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.code() == NOT_FOUND => Ok(None),
            Err(error) => Err(DesktopError::io(format!("The keychain could not be read: {error}"))),
        }
    }

    pub fn delete(id: &str) -> Result<(), DesktopError> {
        match delete_generic_password(TOKEN_SERVICE, id) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == NOT_FOUND => Ok(()),
            Err(error) => Err(DesktopError::io(format!("The token could not be removed from the keychain: {error}"))),
        }
    }
}

#[cfg(windows)]
mod token_store {
    use super::TOKEN_SERVICE;
    use thingmaker_supervisor::DesktopError;
    use windows_sys::Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*};

    fn target(id: &str) -> Vec<u16> {
        format!("{TOKEN_SERVICE}/{id}\0").encode_utf16().collect()
    }

    pub fn set(id: &str, value: &[u8]) -> Result<(), DesktopError> {
        let mut target = target(id);
        let mut user: Vec<u16> = "ThingMaker\0".encode_utf16().collect();
        // SAFETY: every buffer lives for the call; Credential Manager copies the blob.
        unsafe {
            let mut credential: CREDENTIALW = std::mem::zeroed();
            credential.Type = CRED_TYPE_GENERIC;
            credential.TargetName = target.as_mut_ptr();
            credential.UserName = user.as_mut_ptr();
            credential.CredentialBlobSize = value.len() as u32;
            credential.CredentialBlob = value.as_ptr() as *mut u8;
            credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
            if CredWriteW(&credential, 0) == 0 {
                return Err(DesktopError::io(format!("Credential Manager refused to store the token: {}", std::io::Error::last_os_error())));
            }
        }
        Ok(())
    }

    pub fn get(id: &str) -> Result<Option<Vec<u8>>, DesktopError> {
        let target = target(id);
        let mut credential = std::ptr::null_mut();
        // SAFETY: CredReadW allocates a valid CREDENTIALW on success; the blob
        // is copied before the allocation is freed with CredFree.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
                let error = std::io::Error::last_os_error();
                return if error.raw_os_error() == Some(ERROR_NOT_FOUND as i32) { Ok(None) } else { Err(DesktopError::io(format!("Credential Manager could not be read: {error}"))) };
            }
            let bytes = if (*credential).CredentialBlobSize == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts((*credential).CredentialBlob, (*credential).CredentialBlobSize as usize).to_vec()
            };
            CredFree(credential as *const _);
            Ok(Some(bytes))
        }
    }

    pub fn delete(id: &str) -> Result<(), DesktopError> {
        let target = target(id);
        // SAFETY: target is a NUL-terminated UTF-16 buffer valid for the call.
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_NOT_FOUND as i32) {
                return Err(DesktopError::io(format!("The token could not be removed from Credential Manager: {error}")));
            }
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod token_store {
    use thingmaker_supervisor::DesktopError;

    pub fn set(_id: &str, _value: &[u8]) -> Result<(), DesktopError> {
        Err(DesktopError::unsupported("Catalog tokens need the macOS Keychain or Windows Credential Manager, which this system does not have."))
    }
    pub fn get(_id: &str) -> Result<Option<Vec<u8>>, DesktopError> {
        Ok(None)
    }
    pub fn delete(_id: &str) -> Result<(), DesktopError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> (tempfile::TempDir, StorageHandle) {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::initialize(temp.path(), None).unwrap();
        (temp, state.inner_arc())
    }

    #[test]
    fn the_default_catalog_is_listed_until_it_is_removed_and_comes_back_when_added() {
        let (_temp, storage) = storage();
        let settings = load(&storage).unwrap();
        assert_eq!(settings.sources.len(), 1);
        assert_eq!(settings.sources[0].view(), CatalogSource { id: "default".into(), location: DEFAULT_CATALOG_LOCATION.into(), branch: None, is_default: true, has_token: false });

        let mut settings = load(&storage).unwrap();
        settings.sources.retain(|source| source.id != DEFAULT_CATALOG_ID);
        settings.default_removed = true;
        save(&storage, &settings).unwrap();
        assert!(load(&storage).unwrap().sources.is_empty(), "a removed default stays removed");

        let mut settings = load(&storage).unwrap();
        settings.default_removed = false;
        save(&storage, &settings).unwrap();
        assert_eq!(load(&storage).unwrap().sources[0].id, DEFAULT_CATALOG_ID);
    }

    #[test]
    fn stored_sources_never_hold_a_token_and_bad_ids_are_dropped() {
        let (_temp, storage) = storage();
        let settings = CatalogSettings {
            sources: vec![
                StoredSource { id: "0123456789ab".into(), location: "owner/name".into(), branch: Some("main".into()), has_token: true },
                StoredSource { id: "../escape".into(), location: "owner/other".into(), branch: None, has_token: false },
            ],
            default_removed: true,
        };
        save(&storage, &settings).unwrap();
        let raw: serde_json::Value = storage.with_storage(|s| s.setting_get(SETTINGS_KEY, SETTINGS_SCOPE)).unwrap().unwrap();
        assert_eq!(raw["sources"][0], serde_json::json!({ "id": "0123456789ab", "location": "owner/name", "branch": "main", "hasToken": true }));
        let loaded = load(&storage).unwrap();
        assert_eq!(loaded.sources.iter().map(|source| source.id.as_str()).collect::<Vec<_>>(), ["0123456789ab"]);
    }

    #[test]
    fn a_source_that_no_longer_parses_is_reported_without_fetching() {
        let temp = tempfile::tempdir().unwrap();
        let source = StoredSource { id: "0123456789ab".into(), location: "file:///tmp/x".into(), branch: None, has_token: false };
        let status = fetch_source(temp.path(), &source);
        assert_eq!(status.snapshot.problem.unwrap().kind, catalogs::ProblemKind::Invalid);
        assert!(!temp.path().join("0123456789ab").exists());
    }

    #[test]
    fn fetching_none_returns_nothing() {
        let temp = tempfile::tempdir().unwrap();
        assert!(fetch_all(temp.path(), &[]).is_empty());
    }
}
