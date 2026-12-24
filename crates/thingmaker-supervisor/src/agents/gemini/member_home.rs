//! The private home one Gemini worker with Custom resources runs in.
//!
//! `agy` reads its skills and MCP servers from the home folder it is given, so
//! a worker that must see only what was selected for it gets a home of its own
//! for the run (docs/plans/gemini-member-resources.md). Its conversations stay
//! where the person's other Antigravity conversations are: four folders are
//! linked to the real home.
//!
//! **Those links lead to the person's history.** Everything here that deletes
//! follows one order, whatever state it finds:
//!
//! 1. end the run's processes, or leave the run alone;
//! 2. move the folder aside, which Windows refuses while any process still has
//!    something open in it;
//! 3. unlink every link in it, without ever going through one;
//! 4. look again, and only with no link left delete the folder.
//!
//! Any step that fails stops there and leaves the rest for the next sweep.

use std::{
    fs::{File, Metadata, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use crate::transport::ProcessJob;

/// What a run shares with the real home, under `.gemini/antigravity-cli`.
pub const SHARED: [&str; 4] = ["conversations", "brain", "knowledge", "implicit"];
const CLI: &str = ".gemini/antigravity-cli";
const ROOT_LOCK: &str = ".lock";

/// A live run's home. Cloned into whatever needs it to exist; the folder goes
/// when the last clone does.
#[derive(Clone)]
pub struct MemberHome(Arc<Run>);

struct Run {
    runs: PathBuf,
    id: String,
    environment: Vec<(String, String)>,
    secrets: Vec<String>,
    /// Held locked for as long as the run lives: another ThingMaker's sweep,
    /// or this one's, sees it and passes.
    lease: Option<File>,
    job: Option<ProcessJob>,
}

// Neither the secrets nor the environment belong in a log.
impl std::fmt::Debug for MemberHome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MemberHome").field(&self.0.id).finish()
    }
}

impl PartialEq for MemberHome {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for MemberHome {}

impl MemberHome {
    /// Makes a home under `runs`. `fill` writes the run's own configuration
    /// into it; `secrets` are values to keep out of anything shown.
    pub fn create(runs: &Path, real_home: &Path, mut secrets: Vec<String>, fill: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<Self> {
        // Longest first: one that is part of another must not break it up and
        // leave the rest of it to be read.
        secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
        std::fs::create_dir_all(runs)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let lease = {
            let _root = lock_root(runs)?;
            let lease = OpenOptions::new().write(true).create_new(true).open(runs.join(format!("{id}.lease")))?;
            lease.try_lock().map_err(io::Error::from)?;
            lease
        };
        let home = runs.join(&id);
        // Built first: from here on, a failure cleans up like any other end.
        let run = Run { runs: runs.to_path_buf(), environment: environment(&home, real_home), id, secrets, lease: Some(lease), job: Some(ProcessJob::new()?) };
        create_private(&home)?;
        for folder in ["AppData/Roaming", "AppData/Local", ".gemini/config", CLI] { std::fs::create_dir_all(home.join(folder))?; }
        fill(&home)?;
        // Last, so nothing above can be written through a link.
        for name in SHARED {
            let target = real_home.join(CLI).join(name);
            std::fs::create_dir_all(&target)?;
            let link = home.join(CLI).join(name);
            link_folder(&target, &link)?;
            if link.canonicalize()? != target.canonicalize()? { return Err(io::Error::other("a history folder could not be linked")); }
        }
        Ok(Self(Arc::new(run)))
    }

    pub fn path(&self) -> PathBuf {
        self.0.runs.join(&self.0.id)
    }

    pub fn environment(&self) -> Vec<(String, String)> {
        self.0.environment.clone()
    }

    /// What every process of the run is put in before it can do anything.
    pub(crate) fn job(&self) -> Option<&ProcessJob> {
        self.0.job.as_ref()
    }

    /// `text` without the values configured for the run's MCP servers.
    pub fn redact(&self, text: &str) -> String {
        self.0.secrets.iter().filter(|secret| secret.len() >= 6).fold(text.to_string(), |text, secret| text.replace(secret.as_str(), "[hidden]"))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let (runs, id, lease, job) = (self.runs.clone(), self.id.clone(), self.lease.take(), self.job.take());
        // Off the thread that dropped it: ending processes and deleting files
        // take a moment. Cut short by the application closing, the next start
        // sweeps what is left.
        let clean = move || {
            for attempt in 0..4 {
                if attempt > 0 { std::thread::sleep(Duration::from_millis(500)); }
                if job.as_ref().is_some_and(|job| !job.end(Duration::from_secs(5))) { continue }
                if remove(&runs, &id).is_ok() {
                    let _ = std::fs::remove_file(runs.join(format!("{id}.lease")));
                    break;
                }
            }
            drop(lease);
        };
        let _ = std::thread::Builder::new().name("member-home-cleanup".into()).spawn(clean);
    }
}

/// The variables that move `agy` into `home` and keep its tools on the
/// person's own configuration, by path. Never a value read from a file.
pub fn environment(home: &Path, real_home: &Path) -> Vec<(String, String)> {
    let mut env = super::launch::account_environment(Some(home));
    let mut point = |key: &str, default: PathBuf| {
        let path = std::env::var_os(key).map(PathBuf::from).unwrap_or(default);
        if path.exists() { env.push((key.into(), path.to_string_lossy().into_owned())); }
    };
    point("NPM_CONFIG_USERCONFIG", real_home.join(".npmrc"));
    let gh = match std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        Some(roaming) => PathBuf::from(roaming).join("GitHub CLI"),
        None => real_home.join(".config/gh"),
    };
    point("GH_CONFIG_DIR", gh);
    env
}

/// Deletes the homes a crash or an interrupted cleanup left behind. One in use,
/// here or by another process, is left alone. Returns how many went.
pub fn sweep(runs: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(runs) else { return 0 };
    let ids: std::collections::BTreeSet<String> = entries.flatten().filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        let id = name.strip_suffix(".lease").or_else(|| name.strip_suffix(".trash")).unwrap_or(&name);
        // Only what this module names.
        (id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| id.to_string())
    }).collect();
    ids.into_iter().filter(|id| match sweep_one(runs, id) {
        Ok(gone) => gone,
        Err(error) => {
            tracing::warn!(run = %id, %error, "a finished Gemini worker's folder was left for the next start");
            false
        }
    }).count()
}

fn sweep_one(runs: &Path, id: &str) -> io::Result<bool> {
    let _root = lock_root(runs)?;
    let path = runs.join(format!("{id}.lease"));
    let lease = OpenOptions::new().write(true).create(true).truncate(false).open(&path)?;
    match lease.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(false),
        Err(TryLockError::Error(error)) => return Err(error),
    }
    remove(runs, id)?;
    std::fs::remove_file(&path)?;
    Ok(true)
}

/// Held while a run is announced and while one is swept, so a sweep never
/// meets a run between its folder and its lease.
fn lock_root(runs: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create(true).truncate(false).open(runs.join(ROOT_LOCK))?;
    file.lock()?;
    Ok(file)
}

/// A folder only this person can open, from the moment it exists: what is
/// written in it can hold the tokens of the selected MCP servers, and the
/// application's own folder may be readable by a sandboxed agent. Set as it is
/// made, never later: changing it afterwards would spread through the links.
fn create_private(folder: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::{
            Foundation::LocalFree,
            Security::{Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES},
            Storage::FileSystem::CreateDirectoryW,
        };
        // Its owner, the system and administrators; nothing from the parent.
        let rules: Vec<u16> = "D:P(A;OICI;FA;;;OW)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)\0".encode_utf16().collect();
        let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: Windows allocates the descriptor; it stays alive until the
        // folder has been made with it, and is then released with LocalFree.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(rules.as_ptr(), 1, &mut descriptor, std::ptr::null_mut()) == 0 { return Err(io::Error::last_os_error()); }
            let attributes = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor, bInheritHandle: 0 };
            let made = CreateDirectoryW(path.as_ptr(), &attributes);
            let error = io::Error::last_os_error();
            LocalFree(descriptor);
            if made == 0 { return Err(error); }
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(folder)
    }
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Steps 2 to 4 for one run, from whichever of them it stopped at before.
fn remove(runs: &Path, id: &str) -> io::Result<()> {
    let home = runs.join(id);
    let aside = runs.join(format!("{id}.trash"));
    // One an earlier cleanup had already moved.
    clear(&aside)?;
    let Some(found) = metadata(&home)? else { return Ok(()) };
    if is_link(&found) { return unlink(&home, &found); }
    std::fs::rename(&home, &aside)?;
    clear(&aside)
}

fn clear(folder: &Path) -> io::Result<()> {
    let Some(found) = metadata(folder)? else { return Ok(()) };
    if is_link(&found) || !found.is_dir() { return unlink(folder, &found); }
    // The links to the history first, then any other a tool may have made.
    for name in SHARED {
        let link = folder.join(CLI).join(name);
        // Through a parent that is a link, this would be someone else's folder.
        let within = [".gemini", CLI].iter().all(|part| folder.join(part).symlink_metadata().is_ok_and(|found| !is_link(&found)));
        if within && let Some(found) = metadata(&link)? && is_link(&found) { unlink(&link, &found)?; }
    }
    unlink_within(folder)?;
    if holds_link(folder)? { return Err(io::Error::other("a link is still in the folder")); }
    std::fs::remove_dir_all(folder)
}

/// Every reparse point counts, whatever its kind and whether or not its target
/// still exists.
fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

/// Removes the link itself. `RemoveDirectory` on a junction takes away the
/// junction and never looks at its target.
fn unlink(path: &Path, found: &Metadata) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if found.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY != 0 { return std::fs::remove_dir(path); }
    }
    let _ = found;
    std::fs::remove_file(path)
}

fn unlink_within(folder: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let found = path.symlink_metadata()?;
        if is_link(&found) { unlink(&path, &found)?; }
        else if found.is_dir() { unlink_within(&path)?; }
    }
    Ok(())
}

fn holds_link(folder: &Path) -> io::Result<bool> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        let found = path.symlink_metadata()?;
        if is_link(&found) || (found.is_dir() && holds_link(&path)?) { return Ok(true); }
    }
    Ok(false)
}

fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(windows)]
    { junction::create(target, link) }
    #[cfg(not(windows))]
    { std::os::unix::fs::symlink(target, link) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary "real home" with history in every shared folder. Nothing
    /// here goes near the person's own.
    struct Fixture { _temp: tempfile::TempDir, real: PathBuf, runs: PathBuf }

    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let (real, runs) = (temp.path().join("real"), temp.path().join("data/member-runs"));
        for name in SHARED {
            std::fs::create_dir_all(real.join(CLI).join(name).join("nested")).unwrap();
            std::fs::write(real.join(CLI).join(name).join("nested/kept.db"), name).unwrap();
        }
        std::fs::create_dir_all(&runs).unwrap();
        Fixture { _temp: temp, real, runs }
    }

    impl Fixture {
        fn home(&self) -> MemberHome {
            MemberHome::create(&self.runs, &self.real, vec![], |home| std::fs::write(home.join(".gemini/config/mcp_config.json"), "{}")).unwrap()
        }
        /// A home whose ThingMaker crashed: the folder and links are there, no
        /// process holds its lease and no cleanup ran.
        fn crashed(&self) -> PathBuf {
            let home = self.home();
            let path = home.path();
            let mut run = Arc::into_inner(home.0).unwrap();
            run.lease = None;
            std::mem::forget(run);
            path
        }
        fn history_is_whole(&self) {
            for name in SHARED {
                assert_eq!(std::fs::read_to_string(self.real.join(CLI).join(name).join("nested/kept.db")).unwrap(), name, "the person's {name}");
            }
        }
        fn gone(&self, home: &Path) -> bool {
            let id = home.file_name().unwrap().to_str().unwrap();
            [id.to_string(), format!("{id}.trash"), format!("{id}.lease")].iter().all(|name| self.runs.join(name).symlink_metadata().is_err())
        }
        fn wait_gone(&self, home: &Path) {
            for _ in 0..200 {
                if self.gone(home) { return }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("the run was not cleaned up");
        }
    }

    #[test]
    fn a_run_writes_to_the_real_history_and_its_cleanup_leaves_that_there() {
        let f = fixture();
        let home = f.home();
        let path = home.path();
        std::fs::write(path.join(CLI).join("conversations/new.db"), "from the run").unwrap();
        std::fs::write(path.join(CLI).join("private.log"), "x").unwrap();
        let other = home.clone();
        drop(home);
        assert_eq!(sweep(&f.runs), 0, "a run in use is not swept");
        assert!(path.join(CLI).join("conversations/new.db").is_file(), "a clone keeps it alive");
        drop(other);
        f.wait_gone(&path);
        f.history_is_whole();
        assert_eq!(std::fs::read_to_string(f.real.join(CLI).join("conversations/new.db")).unwrap(), "from the run");
    }

    /// Read-only files, as a copied skill can have, must not keep a finished
    /// run and its configuration on the disk.
    #[test]
    fn read_only_files_do_not_stop_a_cleanup() {
        let f = fixture();
        let path = f.crashed();
        let file = path.join(".gemini/config/mcp_config.json");
        let mut permissions = file.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();
        assert_eq!(sweep(&f.runs), 1);
        assert!(f.gone(&path));
        f.history_is_whole();
    }

    #[cfg(windows)]
    #[test]
    fn a_home_inherits_no_access_from_the_folder_it_is_in() {
        let f = fixture();
        // Everyone may read the application's folder, by its well-known id.
        let icacls = |args: &[&std::ffi::OsStr]| {
            let output = std::process::Command::new("icacls").args(args).output().unwrap();
            assert!(output.status.success());
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        icacls(&[f.runs.as_os_str(), "/grant".as_ref(), "*S-1-1-0:(OI)(CI)(RX)".as_ref()]);
        let saved = f.runs.join("acl.txt");
        let rules = |path: &Path| {
            icacls(&[path.as_os_str(), "/save".as_ref(), saved.as_os_str()]);
            let bytes = std::fs::read(&saved).unwrap();
            String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect::<Vec<_>>())
        };
        assert!(rules(&f.runs).contains(";;;WD)"), "the parent is open");
        let home = f.home();
        for path in [home.path(), home.path().join(".gemini/config/mcp_config.json")] {
            let found = rules(&path);
            assert!(found.contains("FA;;;OW)") && !found.contains(";;;WD)"), "{found}");
        }
        // The person's own folders keep the access they had.
        assert!(!rules(&f.real.join(CLI).join("brain")).contains(";;;OW)"));
        f.history_is_whole();
    }

    #[test]
    fn missing_history_folders_are_made_in_the_real_home() {
        let temp = tempfile::tempdir().unwrap();
        let home = MemberHome::create(&temp.path().join("runs"), &temp.path().join("real"), vec![], |_| Ok(())).unwrap();
        std::fs::write(home.path().join(CLI).join("brain/a"), "1").unwrap();
        assert!(temp.path().join("real").join(CLI).join("brain/a").is_file());
    }

    #[test]
    fn a_crashed_run_is_swept_without_its_history() {
        let f = fixture();
        let path = f.crashed();
        assert!(path.join(CLI).join("brain/nested/kept.db").is_file());
        assert_eq!(sweep(&f.runs), 1);
        assert!(f.gone(&path));
        f.history_is_whole();
    }

    #[test]
    fn a_link_whose_target_is_gone_is_only_unlinked() {
        let f = fixture();
        let path = f.crashed();
        let moved = f.real.join("moved-away");
        std::fs::rename(f.real.join(CLI).join("brain"), &moved).unwrap();
        assert_eq!(sweep(&f.runs), 1);
        assert!(f.gone(&path));
        assert!(moved.join("nested/kept.db").is_file());
        std::fs::rename(moved, f.real.join(CLI).join("brain")).unwrap();
        f.history_is_whole();
    }

    #[test]
    fn a_cleanup_cut_short_anywhere_is_finished_by_the_next_sweep() {
        // Moved aside with every link still there; with some gone; and with a
        // new home of the same name beside the one already moved.
        for step in 0..3 {
            let f = fixture();
            let path = f.crashed();
            let aside = path.with_extension("trash");
            std::fs::rename(&path, &aside).unwrap();
            if step == 1 {
                let link = aside.join(CLI).join("conversations");
                unlink(&link, &link.symlink_metadata().unwrap()).unwrap();
            }
            if step == 2 {
                std::fs::create_dir_all(path.join(CLI)).unwrap();
                link_folder(&f.real.join(CLI).join("brain"), &path.join(CLI).join("brain")).unwrap();
                std::fs::remove_file(path.with_extension("lease")).unwrap();
            }
            assert_eq!(sweep(&f.runs), 1, "step {step}");
            assert!(f.gone(&path), "step {step}");
            f.history_is_whole();
        }
    }

    #[test]
    fn links_a_tool_made_are_unlinked_too_wherever_they_are() {
        let f = fixture();
        let path = f.crashed();
        let deep = path.join("AppData/Local/tool/deep");
        std::fs::create_dir_all(&deep).unwrap();
        link_folder(&f.real, &deep.join("whole-home")).unwrap();
        link_folder(&path, &deep.join("back-to-itself")).unwrap();
        assert_eq!(sweep(&f.runs), 1);
        assert!(f.gone(&path));
        f.history_is_whole();
    }

    #[test]
    fn a_home_or_its_parts_replaced_by_a_link_are_never_followed() {
        for part in ["", ".gemini", CLI] {
            let f = fixture();
            let path = f.crashed();
            let replaced = path.join(part);
            clear(&replaced).unwrap();
            // Laid out like a home, so following it would find real folders.
            link_folder(&f.real.join(part), &replaced).unwrap();
            assert_eq!(sweep(&f.runs), 1, "{part:?}");
            assert!(f.gone(&path), "{part:?}");
            f.history_is_whole();
        }
    }

    #[test]
    fn a_sweep_touches_only_what_this_module_names() {
        let f = fixture();
        std::fs::create_dir(f.runs.join("someone-elses")).unwrap();
        std::fs::write(f.runs.join("notes.lease"), "x").unwrap();
        assert_eq!(sweep(&f.runs), 0);
        assert!(f.runs.join("someone-elses").is_dir() && f.runs.join("notes.lease").is_file());
        assert_eq!(sweep(&f.runs.join("absent")), 0);
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_another_process_still_uses_is_left_whole_until_it_stops() {
        use std::os::windows::process::CommandExt;
        let f = fixture();
        let path = f.crashed();
        // No lease and no job, as if an `agy` had outlived both.
        let mut survivor = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).current_dir(path.join(CLI)).stdout(std::process::Stdio::null()).creation_flags(0x08000000).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(sweep(&f.runs), 0);
        assert!(path.join(CLI).join("brain/nested/kept.db").is_file(), "its links still work for it");
        f.history_is_whole();
        survivor.kill().unwrap();
        survivor.wait().unwrap();
        assert_eq!(sweep(&f.runs), 1);
        assert!(f.gone(&path));
        f.history_is_whole();
    }

    #[cfg(windows)]
    #[test]
    fn ending_a_run_ends_its_processes_before_it_deletes_anything() {
        use std::os::windows::{io::AsRawHandle, process::CommandExt};
        let f = fixture();
        let home = f.home();
        let path = home.path();
        let mut child = std::process::Command::new("cmd").args(["/c", "ping -n 60 127.0.0.1"]).current_dir(&path).stdout(std::process::Stdio::null()).creation_flags(0x08000000).spawn().unwrap();
        home.job().unwrap().assign(child.as_raw_handle()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop(home);
        f.wait_gone(&path);
        assert!(child.try_wait().unwrap().is_some(), "its process tree was ended");
        f.history_is_whole();
    }

    #[test]
    fn a_failed_setup_cleans_up_after_itself() {
        let f = fixture();
        assert!(MemberHome::create(&f.runs, &f.real, vec![], |_| Err(io::Error::other("no"))).is_err());
        for _ in 0..200 {
            if std::fs::read_dir(&f.runs).unwrap().count() <= 1 { break }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(std::fs::read_dir(&f.runs).unwrap().flatten().map(|entry| entry.file_name()).collect::<Vec<_>>(), [ROOT_LOCK]);
        f.history_is_whole();
    }

    #[test]
    fn what_is_shown_never_carries_a_configured_secret() {
        let temp = tempfile::tempdir().unwrap();
        let home = MemberHome::create(&temp.path().join("runs"), &temp.path().join("real"), vec!["s3cret".into(), "s3cret-token".into(), "1".into()], |_| Ok(())).unwrap();
        assert_eq!(home.redact("401 for s3cret-token after 1 try"), "401 for [hidden] after 1 try");
        assert!(!format!("{home:?}").contains("s3cret"));
    }
}
