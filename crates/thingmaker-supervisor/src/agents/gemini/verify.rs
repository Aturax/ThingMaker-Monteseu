//! Whether the installed `agy` really loads what a private home holds and
//! nothing else. Asked once per build of the program (it updates itself), with
//! questions that need no model turn: `agy mcp list` for the MCP servers and
//! ACP's `available_commands_update` for the skills.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard, mpsc},
    time::{Duration, Instant, SystemTime},
};

use serde_json::{Value, json};

use crate::{
    agents::{auth::run_bounded, versions},
    delegation::start::{GEMINI_RESOURCES_MIN_VERSION, StartBlock},
    transport::ProcessJob,
};

const SKILL: &str = "tm-check-selected";
const WORKSPACE_SKILL: &str = "tm-check-workspace";
const SERVER: &str = "tm-check-server";
/// A failure is asked about again after this long: signing in or updating
/// `agy` may have fixed it.
const RETRY_AFTER: Duration = Duration::from_secs(300);
/// A check that could not be carried through is no answer; this only keeps
/// several askers in a row from each repeating it.
const RETRY_UNFINISHED_AFTER: Duration = Duration::from_secs(5);
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

struct Answer {
    modified: SystemTime,
    at: Instant,
    result: Result<(), StartBlock>,
}

impl Answer {
    fn stands(&self) -> bool {
        match &self.result {
            Ok(()) => true,
            Err(block) => self.at.elapsed() < if block.is_temporary() { RETRY_UNFINISHED_AFTER } else { RETRY_AFTER },
        }
    }
}

/// `agy` did something other than what a private home needs.
fn failed(reason: impl Into<String>) -> StartBlock {
    StartBlock::EnvironmentCheckFailed { reason: reason.into().trim_end_matches('.').to_string() }
}

/// The question could not be asked, or was not answered in time.
fn unfinished(reason: impl ToString) -> StartBlock {
    StartBlock::EnvironmentCheckUnfinished { reason: reason.to_string().trim_end_matches('.').to_string() }
}

fn answers() -> MutexGuard<'static, HashMap<PathBuf, Answer>> {
    static ANSWERS: std::sync::OnceLock<Mutex<HashMap<PathBuf, Answer>>> = std::sync::OnceLock::new();
    ANSWERS.get_or_init(Default::default).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn build(program: &Path) -> Option<(PathBuf, SystemTime)> {
    let binary = program.canonicalize().ok()?;
    let modified = binary.metadata().and_then(|metadata| metadata.modified()).ok()?;
    Some((binary, modified))
}

/// What is known about this build of `agy`. Runs nothing.
pub fn known(program: &Path) -> Result<(), StartBlock> {
    let Some((binary, modified)) = build(program) else { return Err(StartBlock::CliTooOld { version: None }) };
    match answers().get(&binary) {
        Some(answer) if answer.modified == modified => answer.result.clone(),
        _ => Err(StartBlock::EnvironmentCheckPending),
    }
}

/// Asks this build of `agy`, unless it already answered. Blocking: seconds the
/// first time. Two askers at once share one answer.
pub fn ensure(program: &Path) -> Result<(), StartBlock> {
    static ASKING: Mutex<()> = Mutex::new(());
    let _asking = ASKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((binary, modified)) = build(program) else { return Err(StartBlock::CliTooOld { version: None }) };
    if let Some(answer) = answers().get(&binary)
        && answer.modified == modified && answer.stands()
    {
        return answer.result.clone();
    }
    let result = ask(program);
    if let Err(block) = &result { tracing::warn!(reason = %block.reason(), "Gemini cannot use custom member resources on this computer"); }
    answers().insert(binary, Answer { modified, at: Instant::now(), result: result.clone() });
    result
}

fn ask(program: &Path) -> Result<(), StartBlock> {
    let mut command = Command::new(program);
    command.arg("--version").env_clear().envs(super::launch::environment().resolve(std::env::vars())).stdin(Stdio::null());
    let output = run_bounded(command, ANSWER_WITHIN).map_err(unfinished)?;
    let version = versions::version_in(&String::from_utf8_lossy(&output.stdout));
    if version.as_deref().is_none_or(|version| versions::newer(GEMINI_RESOURCES_MIN_VERSION, version)) {
        return Err(StartBlock::CliTooOld { version });
    }
    let folder = tempfile::tempdir().map_err(unfinished)?;
    let job = ProcessJob::new().map_err(unfinished)?;
    let result = std::thread::scope(|scope| {
        let servers = scope.spawn(|| listed_servers(program, folder.path()));
        let empty = scope.spawn(|| discovered_skills(program, &folder.path().join("empty"), false, &job));
        let selected = scope.spawn(|| discovered_skills(program, &folder.path().join("selected"), true, &job));
        let stopped = || Err(unfinished("the check stopped"));
        (servers.join().unwrap_or_else(|_| Err(unfinished("the check stopped"))), empty.join().unwrap_or_else(|_| stopped()), selected.join().unwrap_or_else(|_| stopped()))
    });
    // Before the temporary folder goes: whatever `agy` started may be in it.
    job.end(Duration::from_secs(5));
    let (servers, empty, selected) = (result.0?, result.1?, result.2?);
    let real = std::env::home_dir().map(|home| own_skills(&home)).unwrap_or_default();
    judge(&servers, &empty, &selected, &real).map_err(failed)
}

/// What `agy` announces, or a folder holds: each skill with its description.
type Skills = BTreeMap<String, String>;

/// The skills in the person's own home, which a private one must not show.
/// Only read. Those a plugin brings are not looked for.
fn own_skills(home: &Path) -> Skills {
    [".gemini/config/skills", ".gemini/skills", ".agents/skills"].iter()
        .filter_map(|folder| std::fs::read_dir(home.join(folder)).ok()).flatten().flatten()
        .filter_map(|entry| {
            let found = crate::integrations::skills::parse_frontmatter(&std::fs::read_to_string(entry.path().join("SKILL.md")).ok()?);
            let name = found.name.filter(|name| !name.is_empty()).unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
            Some((name, found.description.unwrap_or_default()))
        }).collect()
}

/// Whether an announced skill is the person's `own` of the same name, rather
/// than one built into `agy`: those have a description of their own. One that
/// announces none cannot be told apart, and counts.
fn same_skill(announced: &str, own: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (announced, own) = (words(announced), words(own));
    announced.contains(&own) || own.starts_with(announced.trim_end_matches(['.', '…']))
}

/// Exactly the server configured, and exactly the skill put there on top of
/// what an empty home already has, which is nothing of the workspace's or of
/// the person's `own`.
fn judge(servers: &BTreeSet<String>, empty: &Skills, selected: &Skills, own: &Skills) -> Result<(), String> {
    if *servers != BTreeSet::from([SERVER.to_string()]) { return Err("it did not list exactly the MCP server it was given".into()); }
    for found in [empty, selected] {
        if found.contains_key(WORKSPACE_SKILL) { return Err("it loaded a skill of the workspace that was left out".into()); }
        if let Some((name, _)) = found.iter().find(|(name, announced)| own.get(*name).is_some_and(|own| same_skill(announced, own))) {
            return Err(format!("it loaded the skill {name} from your own home folder"));
        }
    }
    let mut expected: BTreeSet<_> = empty.keys().map(String::as_str).collect();
    if !expected.insert(SKILL) { return Err("an empty home already had the test skill".into()); }
    if selected.keys().map(String::as_str).collect::<BTreeSet<_>>() != expected { return Err("it did not load exactly the skill it was given".into()); }
    Ok(())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, text)).map_err(|error| error.to_string())
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: ThingMaker's own check. Never use it.\n---\n")
}

fn environment(home: &Path) -> Result<BTreeMap<String, String>, String> {
    for folder in ["AppData/Roaming", "AppData/Local", ".gemini/config"] { std::fs::create_dir_all(home.join(folder)).map_err(|error| error.to_string())?; }
    let real = std::env::home_dir().unwrap_or_default();
    Ok(super::member_home::environment(home, &real).into_iter().fold(super::launch::environment(), |profile, (name, value)| profile.with_set(name, value)).resolve(std::env::vars()))
}

fn listed_servers(program: &Path, folder: &Path) -> Result<BTreeSet<String>, StartBlock> {
    let home = folder.join("servers/home");
    let env = environment(&home).map_err(unfinished)?;
    write(&home.join(".gemini/config/mcp_config.json"), &json!({ "mcpServers": { SERVER: { "command": "tm-check-never-started" } } }).to_string()).map_err(unfinished)?;
    let mut command = Command::new(program);
    command.args(["mcp", "list"]).env_clear().envs(env).current_dir(&home).stdin(Stdio::null());
    let output = run_bounded(command, ANSWER_WITHIN).map_err(unfinished)?;
    if !output.status.success() { return Err(failed("it could not list its MCP servers")); }
    server_names(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| failed("its list of MCP servers was not understood"))
}

/// The names in `agy mcp list`: a header line, then a row for each server.
fn server_names(output: &str) -> Option<BTreeSet<String>> {
    let mut lines = output.lines().filter(|line| !line.trim().is_empty()).skip_while(|line| !line.trim_start().starts_with("NAME"));
    lines.next()?;
    Some(lines.filter_map(|line| line.split_whitespace().next()).map(str::to_string).collect())
}

/// The skills `agy` announces for a new session in a home and a workspace that
/// has a skill of its own, which the home leaves out.
fn discovered_skills(program: &Path, folder: &Path, with_skill: bool, job: &ProcessJob) -> Result<Skills, StartBlock> {
    let (home, workspace) = (folder.join("home"), folder.join("workspace"));
    let env = environment(&home).map_err(unfinished)?;
    let config = home.join(".gemini/config");
    let own = workspace.join(".agents/skills").join(WORKSPACE_SKILL);
    write(&own.join("SKILL.md"), &skill(WORKSPACE_SKILL)).map_err(unfinished)?;
    let workspace = workspace.canonicalize().map_err(unfinished)?;
    let excluded = crate::integrations::member_resources::gemini::workspace_excludes(&workspace).map_err(|block| failed(block.reason()))?;
    write(&config.join("skills.json"), &json!({ "exclude": excluded }).to_string()).map_err(unfinished)?;
    if with_skill { write(&config.join("skills").join(SKILL).join("SKILL.md"), &skill(SKILL)).map_err(unfinished)?; }
    let workspace = crate::integrations::member_resources::gemini::plain(&workspace);

    let mut command = Command::new(program);
    command.arg("acp").env_clear().envs(env).current_dir(&workspace).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = crate::platform::no_window(&mut command).spawn().map_err(unfinished)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        if let Err(error) = job.assign(child.as_raw_handle()) {
            let _ = child.kill();
            return Err(unfinished(error));
        }
    }
    #[cfg(not(windows))]
    let _ = job;
    let result = announced(&mut child, &workspace);
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn announced(child: &mut std::process::Child, workspace: &Path) -> Result<Skills, StartBlock> {
    let mut input = child.stdin.take().ok_or_else(|| unfinished("it took no input"))?;
    let output = child.stdout.take().ok_or_else(|| unfinished("it gave no output"))?;
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(output).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            let answer = match commands(&message) {
                Some(names) => Ok(names),
                // Never the provider's own text: it can quote configuration.
                None if message.get("error").is_some() => Err(failed("it would not open a test session")),
                None => continue,
            };
            if sent.send(answer).is_err() { break }
        }
    });
    for (id, method, params) in [(1, "initialize", json!({ "protocolVersion": 1, "clientCapabilities": {} })), (2, "session/new", json!({ "cwd": workspace, "mcpServers": [] }))] {
        writeln!(input, "{}", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).map_err(unfinished)?;
    }
    input.flush().map_err(unfinished)?;
    let mut names = received.recv_timeout(ANSWER_WITHIN).map_err(|_| unfinished("it did not say which skills it has"))??;
    // A later, fuller announcement replaces the first.
    while let Ok(more) = received.recv_timeout(Duration::from_millis(700)) { names = more?; }
    Ok(names)
}

fn commands(message: &Value) -> Option<Skills> {
    let update = message.pointer("/params/update")?;
    if update.get("sessionUpdate")?.as_str()? != "available_commands_update" { return None; }
    Some(update.get("availableCommands")?.as_array()?.iter().filter_map(|command| {
        Some((command.get("name")?.as_str()?.to_string(), command.get("description").and_then(Value::as_str).unwrap_or_default().to_string()))
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn skills(names: &[&str]) -> Skills {
        names.iter().map(|name| (name.to_string(), format!("About {name}"))).collect()
    }

    #[test]
    fn only_an_exact_match_passes() {
        let empty = skills(&["plan", "browser"]);
        let ok = |servers: &[&str], selected: &[&str]| judge(&set(servers), &empty, &skills(selected), &Skills::new()).is_ok();
        assert!(ok(&[SERVER], &["plan", "browser", SKILL]));
        assert!(!ok(&[], &["plan", "browser", SKILL]), "its server was not loaded");
        assert!(!ok(&[SERVER, "from-elsewhere"], &["plan", "browser", SKILL]), "another server came along");
        assert!(!ok(&[SERVER], &["plan", "browser"]), "its skill was not loaded");
        assert!(!ok(&[SERVER], &["plan", "browser", SKILL, WORKSPACE_SKILL]), "the workspace's skill came along");
    }

    #[test]
    fn a_skill_that_leaks_into_both_homes_is_still_a_leak() {
        let judge = |empty: &Skills, selected: &Skills, own: &Skills| judge(&set(&[SERVER]), empty, selected, own);
        let error = judge(&skills(&["plan", WORKSPACE_SKILL]), &skills(&["plan", WORKSPACE_SKILL, SKILL]), &Skills::new()).unwrap_err();
        assert!(error.contains("workspace"), "{error}");

        // The same for one of the person's own.
        let temp = tempfile::tempdir().unwrap();
        write(&temp.path().join(".gemini/skills/folder/SKILL.md"), "---\nname: mine\ndescription: Does what I need, at length\n---\n").unwrap();
        write(&temp.path().join(".agents/skills/plan/SKILL.md"), "---\ndescription: My way to plan\n---\n").unwrap();
        let own = own_skills(temp.path());
        assert_eq!(own.keys().collect::<Vec<_>>(), ["mine", "plan"]);
        let home = |announced: &str, extra: &[&str]| {
            let mut found = skills(extra);
            found.insert("mine".into(), announced.into());
            found
        };
        for announced in ["Does what I need, at length", "Does what I need...", "(user) Does what I need, at length", ""] {
            let error = judge(&home(announced, &[]), &home(announced, &[SKILL]), &own).unwrap_err();
            assert!(error.contains("skill mine"), "{error}");
        }
        // One built into `agy` that only shares its name is not the person's.
        assert_eq!(judge(&skills(&["plan"]), &skills(&["plan", SKILL]), &own), Ok(()));
    }

    #[test]
    fn the_answers_agy_gives_are_read() {
        assert_eq!(server_names("NAME  TYPE   STATUS   COMMAND/URL\nloc   stdio  enabled  cmd /c\n\nweb   http   enabled  https://x\n"), Some(set(&["loc", "web"])));
        assert_eq!(server_names("Something else"), None);
        let update = json!({ "method": "session/update", "params": { "update": { "sessionUpdate": "available_commands_update", "availableCommands": [{ "name": "plan" }] } } });
        assert_eq!(commands(&update), Some(Skills::from([("plan".into(), String::new())])));
        assert_eq!(commands(&json!({ "id": 1, "result": {} })), None);
    }

    #[test]
    fn an_unknown_build_is_pending_and_a_missing_one_has_no_version() {
        let temp = tempfile::tempdir().unwrap();
        let program = temp.path().join("agy.exe");
        assert_eq!(known(&program), Err(StartBlock::CliTooOld { version: None }));
        std::fs::write(&program, "x").unwrap();
        assert_eq!(known(&program), Err(StartBlock::EnvironmentCheckPending));
        // It could not even be started: no answer about it, so not a final one.
        let block = ensure(&program).unwrap_err();
        assert!(matches!(block, StartBlock::EnvironmentCheckUnfinished { .. }) && block.is_temporary(), "{block:?}");
        assert_eq!(known(&program), Err(block));
    }

    #[test]
    fn only_a_real_answer_is_kept() {
        let ago = |seconds, result| Answer { modified: SystemTime::now(), at: Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap(), result };
        assert!(ago(400, Ok(())).stands());
        assert!(ago(60, Err(failed("it loaded more"))).stands() && !ago(301, Err(failed("it loaded more"))).stands());
        assert!(ago(1, Err(unfinished("it took too long"))).stands() && !ago(6, Err(unfinished("it took too long"))).stands());
    }

    /// The installed `agy`, asked nothing that spends a turn. Opt-in all the
    /// same: it runs the person's program.
    #[test]
    #[ignore = "runs the agy named by THINGMAKER_AGY; no model turn"]
    fn the_installed_agy_loads_only_what_it_is_given() {
        let program = PathBuf::from(std::env::var_os(super::super::launch::PROGRAM_ENV).expect("THINGMAKER_AGY"));
        assert_eq!(ensure(&program), Ok(()));
        assert_eq!(known(&program), Ok(()));
    }
}
