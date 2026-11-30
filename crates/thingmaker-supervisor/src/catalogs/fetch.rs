//! Fetching a catalog: a shallow clone with the computer's own git into a
//! fresh folder beside the copy, swapped in only once it succeeded.
//!
//! The repository is someone else's, so git runs with hooks off, local and
//! command transports refused, no prompts (a prompt nobody can answer would
//! hang the fetch), no submodules and a time limit. The person's own git
//! configuration still applies, so their credential helper, SSH keys and
//! proxy work as they do in a terminal. A token stored for a source goes to
//! git through its environment, never its command line, where other programs
//! on the computer could read it.

use std::{
    ffi::OsString,
    io::Read,
    path::Path,
    process::Stdio,
    sync::mpsc,
    time::{Duration, Instant},
};

use super::{CatalogProblem, CatalogSnapshot, ProblemKind, Remote, copy_dir, load_snapshot, reader, save_snapshot};

pub const FETCH_TIMEOUT: Duration = Duration::from_secs(90);
/// How much of git's stderr is kept: its last words are what matter.
const STDERR_TAIL_BYTES: usize = 64 * 1024;
const DETAIL_LINES: usize = 5;
const DETAIL_CHARS: usize = 1200;

#[derive(Debug, Clone)]
pub struct FetchOptions {
    pub timeout: Duration,
    /// An access token for an https source; ignored for SSH.
    pub token: Option<String>,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self { timeout: FETCH_TIMEOUT, token: None }
    }
}

/// Fetches one catalog and records what its copy holds now. A failed fetch
/// keeps the previous copy and what was known about it, with the problem.
pub fn refresh(catalogs_dir: &Path, id: &str, remote: &Remote, branch: Option<&str>, options: &FetchOptions, now_ms: u64) -> CatalogSnapshot {
    let snapshot = match fetch(catalogs_dir, id, remote, branch, options) {
        Ok(()) => match reader::read_catalog(&copy_dir(catalogs_dir, id), id) {
            Ok(contents) => contents.snapshot(Some(now_ms)),
            Err(problem) => CatalogSnapshot { refreshed_at: Some(now_ms), problem: Some(problem), ..Default::default() },
        },
        Err(problem) => CatalogSnapshot { problem: Some(problem), ..load_snapshot(catalogs_dir, id).unwrap_or_default() },
    };
    if let Err(error) = save_snapshot(catalogs_dir, id, &snapshot) {
        tracing::warn!(%error, catalog = id, "a catalog's status could not be saved");
    }
    snapshot
}

/// Clones into a temporary folder beside the copy and swaps it in.
pub fn fetch(catalogs_dir: &Path, id: &str, remote: &Remote, branch: Option<&str>, options: &FetchOptions) -> Result<(), CatalogProblem> {
    let local_problem = |error: std::io::Error| CatalogProblem { kind: ProblemKind::Other, message: "ThingMaker could not prepare a folder for this catalog.".into(), detail: Some(error.to_string()) };
    std::fs::create_dir_all(catalogs_dir).map_err(local_problem)?;
    sweep_leftovers(catalogs_dir, id);
    let temp = tempfile::Builder::new().prefix(&format!(".fetch-{id}-")).tempdir_in(catalogs_dir).map_err(local_problem)?;
    let clone = temp.path().join("repo");
    let token = options.token.as_deref().filter(|_| remote.https_origin().is_some());
    let environment = git_environment(remote, token, std::env::var_os("GIT_SSH_COMMAND").is_some_and(|value| !value.is_empty()));
    let result = run_git(&git_arguments(remote, branch, &clone), &environment, options.timeout);
    let secrets: Vec<String> = token.map(|token| vec![token.to_string(), basic_credentials(token)]).unwrap_or_default();
    let secrets: Vec<&str> = secrets.iter().map(String::as_str).collect();
    let outcome = match result {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(CatalogProblem::new(ProblemKind::GitMissing, "ThingMaker fetches catalogs with git, and git was not found on this computer. Install git, then refresh.")),
        Err(error) => Err(CatalogProblem { kind: ProblemKind::Other, message: "ThingMaker could not start git.".into(), detail: Some(error.to_string()) }),
        Ok(run) if run.timed_out => Err(CatalogProblem { kind: ProblemKind::Network, message: format!("Fetching took longer than {} seconds and was stopped. Check the connection, then refresh.", options.timeout.as_secs()), detail: detail(&run.stderr, &secrets) }),
        Ok(run) if !run.success => Err(classify(&run.stderr, &secrets)),
        Ok(_) => {
            // The copy is only content: its history is not needed.
            remove_tree(&clone.join(".git")).map_err(local_problem)?;
            swap_in(&clone, &copy_dir(catalogs_dir, id), catalogs_dir, id).map_err(local_problem)
        }
    };
    let _ = remove_tree(temp.path());
    outcome
}

/// `git clone` for one shallow branch, the URL after `--` so it can never be
/// read as an option.
pub fn git_arguments(remote: &Remote, branch: Option<&str>, target: &Path) -> Vec<OsString> {
    let file_protocol = if remote.is_local() { "protocol.file.allow=always" } else { "protocol.file.allow=never" };
    let mut args: Vec<OsString> = ["-c", "core.hooksPath=/dev/null", "-c", file_protocol, "-c", "protocol.ext.allow=never", "-c", "protocol.fd.allow=never",
        "clone", "--quiet", "--depth", "1", "--single-branch", "--no-tags", "--no-recurse-submodules"]
        .into_iter().map(OsString::from).collect();
    if let Some(branch) = branch {
        args.push("--branch".into());
        args.push(branch.into());
    }
    args.push("--".into());
    args.push(remote.url().into());
    args.push(target.as_os_str().to_owned());
    args
}

/// What git's environment needs on top of the person's: no prompts, SSH in
/// batch mode unless they chose their own SSH command, and the token, when
/// there is one, as an extra header for its https server only.
pub fn git_environment(remote: &Remote, token: Option<&str>, person_set_ssh_command: bool) -> Vec<(String, String)> {
    let mut environment = vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()), ("GCM_INTERACTIVE".to_string(), "never".to_string())];
    if !person_set_ssh_command {
        environment.push(("GIT_SSH_COMMAND".into(), "ssh -o BatchMode=yes".into()));
    }
    if let (Some(token), Some(origin)) = (token, remote.https_origin()) {
        environment.push(("GIT_CONFIG_COUNT".into(), "1".into()));
        environment.push(("GIT_CONFIG_KEY_0".into(), format!("http.{origin}/.extraheader")));
        environment.push(("GIT_CONFIG_VALUE_0".into(), format!("Authorization: Basic {}", basic_credentials(token))));
    }
    environment
}

/// `x-access-token:<token>` in base64, what GitHub and most git servers take
/// for a token over https.
fn basic_credentials(token: &str) -> String {
    base64(format!("x-access-token:{token}").as_bytes())
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Puts git's failure in plain words. `secrets` are blanked from the detail
/// should git ever repeat one.
pub fn classify(stderr: &str, secrets: &[&str]) -> CatalogProblem {
    const NO_ACCESS: &[&str] = &[
        "repository not found", "authentication failed", "could not read username", "could not read password", "permission denied (publickey",
        "permission denied, please try again", "returned error: 401", "returned error: 403", "http 401", "http 403", "invalid username or password",
        "terminal prompts disabled", "access denied", "access to this repository", "host key verification failed",
    ];
    const NOT_FOUND: &[&str] = &["remote branch", "couldn't find remote ref", "could not find remote branch", "not found in upstream"];
    const NETWORK: &[&str] = &[
        "could not resolve host", "could not resolve hostname", "temporary failure in name resolution", "nodename nor servname", "name or service not known",
        "failed to connect", "connection refused", "connection timed out", "operation timed out", "timed out", "network is unreachable", "no route to host",
        "connection reset", "connection closed by", "the remote end hung up unexpectedly", "early eof", "ssh: connect to host", "unable to connect",
    ];
    // SSH says this after both a refusal and a lost connection, so it only counts once neither matched.
    const GENERIC_NO_ACCESS: &[&str] = &["could not read from remote repository", "correct access rights"];
    let lower = stderr.to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|pattern| lower.contains(pattern));
    // Servers other than GitHub say only "repository '<url>' not found".
    let repository_not_found = lower.contains("repository '") && lower.contains("' not found");
    let (kind, message) = if has(NO_ACCESS) || repository_not_found {
        if lower.contains("host key verification failed") {
            (ProblemKind::NoAccess, "Your SSH does not trust this server yet. Connect to it once from a terminal to accept its key, then refresh.")
        } else {
            (ProblemKind::NoAccess, "Your git could not open this repository: it does not exist, or it is private and git has no access to it. Check that you can clone it from a terminal, or store an access token for it.")
        }
    } else if has(NOT_FOUND) {
        (ProblemKind::NotFound, "That branch does not exist in this repository.")
    } else if has(NETWORK) {
        (ProblemKind::Network, "ThingMaker could not reach the server. Check the connection and the address, then refresh.")
    } else if has(GENERIC_NO_ACCESS) {
        (ProblemKind::NoAccess, "Your git could not open this repository. Check that you can clone it from a terminal, or store an access token for it.")
    } else {
        (ProblemKind::Other, "git could not fetch this catalog.")
    };
    CatalogProblem { kind, message: message.into(), detail: detail(stderr, secrets) }
}

/// git's last few lines, with credentials taken out of any URL.
fn detail(stderr: &str, secrets: &[&str]) -> Option<String> {
    static CREDENTIALS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let credentials = CREDENTIALS.get_or_init(|| regex::Regex::new(r"(?i)\b([a-z][a-z0-9+.\-]*://)[^/\s@]*@").expect("valid pattern"));
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let mut text = lines[lines.len().saturating_sub(DETAIL_LINES)..].join("\n");
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret, "***");
    }
    let text = credentials.replace_all(&text, "$1").into_owned();
    let text: String = if text.chars().count() > DETAIL_CHARS { text.chars().skip(text.chars().count() - DETAIL_CHARS).collect() } else { text };
    (!text.is_empty()).then_some(text)
}

struct GitRun {
    success: bool,
    timed_out: bool,
    stderr: String,
}

fn run_git(args: &[OsString], environment: &[(String, String)], timeout: Duration) -> std::io::Result<GitRun> {
    let mut command = crate::platform::command("git");
    command.args(args).envs(environment.iter().map(|(key, value)| (key, value))).env("PATH", crate::platform::tool_path())
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // Its own process group, so a timeout stops the helpers git started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    let mut stderr = child.stderr.take().ok_or_else(|| std::io::Error::other("git's stderr is unavailable"))?;
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut tail = Vec::new();
        let mut buffer = [0u8; 8192];
        while let Ok(read) = stderr.read(&mut buffer) {
            if read == 0 {
                break;
            }
            tail.extend_from_slice(&buffer[..read]);
            if tail.len() > STDERR_TAIL_BYTES {
                tail.drain(..tail.len() - STDERR_TAIL_BYTES);
            }
        }
        let _ = sender.send(tail);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            if let Ok(group) = i32::try_from(child.id()) {
                // SAFETY: signals the process group this function created for git.
                unsafe { libc::kill(-group, libc::SIGKILL) };
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let tail = receiver.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    Ok(GitRun { success: status.is_some_and(|status| status.success()), timed_out: status.is_none(), stderr: String::from_utf8_lossy(&tail).into_owned() })
}

/// Puts a finished clone where the copy lives. The old copy is moved aside
/// first (Windows cannot rename onto a folder) and put back if that fails.
fn swap_in(fresh: &Path, target: &Path, catalogs_dir: &Path, id: &str) -> std::io::Result<()> {
    if std::fs::symlink_metadata(target).is_err() {
        return std::fs::rename(fresh, target);
    }
    let aside = catalogs_dir.join(format!(".old-{id}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::rename(target, &aside)?;
    if let Err(error) = std::fs::rename(fresh, target) {
        let _ = std::fs::rename(&aside, target);
        return Err(error);
    }
    let _ = remove_tree(&aside);
    Ok(())
}

/// Folders an interrupted fetch of this catalog left behind.
fn sweep_leftovers(catalogs_dir: &Path, id: &str) {
    let prefixes = [format!(".fetch-{id}-"), format!(".old-{id}-")];
    for entry in std::fs::read_dir(catalogs_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if prefixes.iter().any(|prefix| name.starts_with(prefix.as_str())) {
            let _ = remove_tree(&entry.path());
        }
    }
}

/// Removes a folder tree. git writes its objects read-only, which Windows
/// will not delete until that is cleared.
pub(crate) fn remove_tree(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(first) => {
            fn writable(path: &Path) {
                let Ok(metadata) = std::fs::symlink_metadata(path) else { return };
                if metadata.is_dir() {
                    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
                        writable(&entry.path());
                    }
                }
                if !metadata.file_type().is_symlink() {
                    let mut permissions = metadata.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = std::fs::set_permissions(path, permissions);
                }
            }
            writable(path);
            std::fs::remove_dir_all(path).map_err(|_| first)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"x-access-token:abc123"), "eC1hY2Nlc3MtdG9rZW46YWJjMTIz");
    }

    #[test]
    fn the_token_goes_through_the_environment_and_never_the_command_line() {
        let remote = Remote::parse("https://git.example.com:8443/team/catalog.git").unwrap();
        let token = "ghp_secretvalue";
        let args = git_arguments(&remote, Some("main"), Path::new("target"));
        let args: Vec<String> = args.iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
        assert!(args.iter().all(|arg| !arg.contains(token) && !arg.contains(&basic_credentials(token))));
        let separator = args.iter().position(|arg| arg == "--").unwrap();
        assert_eq!(&args[separator + 1..], ["https://git.example.com:8443/team/catalog.git", "target"]);
        for flag in ["core.hooksPath=/dev/null", "protocol.file.allow=never", "protocol.ext.allow=never", "--depth", "--single-branch", "--no-tags", "--no-recurse-submodules"] {
            assert!(args[..separator].iter().any(|arg| arg == flag), "{flag} missing");
        }
        assert_eq!(args[separator - 2..separator], ["--branch", "main"]);

        let environment = git_environment(&remote, Some(token), false);
        let get = |key: &str| environment.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str());
        assert_eq!(get("GIT_TERMINAL_PROMPT"), Some("0"));
        assert_eq!(get("GCM_INTERACTIVE"), Some("never"));
        assert_eq!(get("GIT_SSH_COMMAND"), Some("ssh -o BatchMode=yes"));
        assert_eq!(get("GIT_CONFIG_COUNT"), Some("1"));
        assert_eq!(get("GIT_CONFIG_KEY_0"), Some("http.https://git.example.com:8443/.extraheader"));
        assert_eq!(get("GIT_CONFIG_VALUE_0"), Some(format!("Authorization: Basic {}", base64(b"x-access-token:ghp_secretvalue")).as_str()));
        assert!(environment.iter().all(|(_, value)| !value.contains(token)), "the raw token is only ever sent encoded");

        let theirs = git_environment(&remote, None, true);
        assert!(theirs.iter().all(|(name, _)| name != "GIT_SSH_COMMAND" && name != "GIT_CONFIG_COUNT"));
        let ssh = git_environment(&Remote::parse("git@git.example.com:team/catalog.git").unwrap(), Some(token), false);
        assert!(ssh.iter().all(|(name, _)| name != "GIT_CONFIG_COUNT"), "a token is never sent over SSH");
    }

    #[test]
    fn git_failures_are_put_in_plain_words() {
        let cases = [
            ("remote: Repository not found.\nfatal: repository 'https://github.com/a/b.git/' not found", ProblemKind::NoAccess),
            ("fatal: could not read Username for 'https://github.com': terminal prompts disabled", ProblemKind::NoAccess),
            ("remote: Invalid username or password.\nfatal: Authentication failed for 'https://git.example.com/a/b.git/'", ProblemKind::NoAccess),
            ("git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights\nand the repository exists.", ProblemKind::NoAccess),
            ("fatal: unable to access 'https://git.example.com/a/b.git/': The requested URL returned error: 403", ProblemKind::NoAccess),
            ("Host key verification failed.\nfatal: Could not read from remote repository.", ProblemKind::NoAccess),
            ("warning: Could not find remote branch nope to clone.\nfatal: Remote branch nope not found in upstream origin", ProblemKind::NotFound),
            ("fatal: unable to access 'https://nope.invalid/a/b.git/': Could not resolve host: nope.invalid", ProblemKind::Network),
            ("ssh: Could not resolve hostname nope.invalid: nodename nor servname provided, or not known\nfatal: Could not read from remote repository.", ProblemKind::Network),
            ("ssh: connect to host git.example.com port 22: Connection refused\nfatal: Could not read from remote repository.\n\nPlease make sure you have the correct access rights", ProblemKind::Network),
            ("fatal: unable to access 'https://git.example.com/a/b.git/': Failed to connect to git.example.com port 443 after 3 ms: Couldn't connect to server", ProblemKind::Network),
            ("fatal: repository 'https://git.example.com/a/b.git/' not found", ProblemKind::NoAccess),
            ("fatal: Could not read from remote repository.", ProblemKind::NoAccess),
            ("fatal: destination path exists", ProblemKind::Other),
        ];
        for (stderr, kind) in cases {
            let problem = classify(stderr, &[]);
            assert_eq!(problem.kind, kind, "{stderr}");
            assert!(!problem.message.is_empty());
            assert!(problem.detail.is_some());
        }
        assert_eq!(classify("", &[]).detail, None);
    }

    #[test]
    fn the_detail_is_the_last_lines_without_credentials() {
        let stderr = "one\ntwo\nthree\nfour\nfive\nsix\nfatal: unable to access 'https://user:hunter2@git.example.com/a.git/': error with ghp_secret\n";
        let problem = classify(stderr, &["ghp_secret"]);
        let detail = problem.detail.unwrap();
        assert_eq!(detail.lines().count(), DETAIL_LINES);
        assert!(!detail.contains("one") && !detail.contains("two"));
        assert!(!detail.contains("hunter2") && !detail.contains("user:"));
        assert!(!detail.contains("ghp_secret"));
        assert!(detail.contains("https://git.example.com/a.git/"));
    }

    #[cfg(unix)]
    #[test]
    fn a_fetch_over_its_time_is_stopped_with_the_helpers_it_started() {
        let temp = tempfile::tempdir().unwrap();
        // The "SSH" git starts just waits, so nothing reaches the network.
        let args: Vec<OsString> = ["clone", "--", "git@example.invalid:a/b.git"].into_iter().map(OsString::from).chain([temp.path().join("x").into_os_string()]).collect();
        let started = Instant::now();
        let run = run_git(&args, &[("GIT_SSH_COMMAND".into(), "sleep 30; :".into())], Duration::from_millis(500)).unwrap();
        assert!(run.timed_out);
        assert!(!run.success);
        assert!(started.elapsed() < Duration::from_secs(10), "stopped promptly, not after the helper finished");
    }

    #[test]
    fn refusing_git_reports_git_missing_or_a_problem_without_touching_the_copy() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("catalogs");
        std::fs::create_dir_all(dir.join("abc/teams")).unwrap();
        std::fs::write(dir.join("abc/keep"), "previous").unwrap();
        let remote = Remote::local_for_tests(&temp.path().join("does-not-exist"));
        let problem = fetch(&dir, "abc", &remote, None, &FetchOptions::default()).unwrap_err();
        assert!(matches!(problem.kind, ProblemKind::Other | ProblemKind::GitMissing | ProblemKind::NoAccess), "{problem:?}");
        assert_eq!(std::fs::read_to_string(dir.join("abc/keep")).unwrap(), "previous");
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|entry| entry.file_name()).collect();
        assert_eq!(leftovers, [OsString::from("abc")]);
    }
}
