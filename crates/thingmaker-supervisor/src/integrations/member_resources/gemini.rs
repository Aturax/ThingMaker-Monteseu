//! Custom resources on Gemini. `agy` has no list of what to load: it reads its
//! home and the workspace. So a worker runs in a private home that holds copies
//! of the selected skills and only the selected MCP servers
//! (`agents::gemini::member_home`), and that home names every skill of the
//! workspace as left out. What the home cannot leave out is a reason not to
//! start: never a resource more, and never one silently less.

use std::{collections::{BTreeMap, BTreeSet, HashMap}, io, path::{Path, PathBuf}};

use serde_json::{Map, Value, json};

use super::{BUILTIN_IMAGES, BUILTIN_WEB, ResolvedResources, ResourceCatalog, ResourceEntry, ResourceSelection, SelectedSkill, copy_skill_files, expand_skills, skill_directory_hash};
use crate::{
    DesktopError,
    agents::{AgentLaunch, Provider, gemini::MemberHome},
    delegation::start::StartBlock,
    storage::content_hash,
};

const CODEX_SYSTEM: &str = "skill:codex-system:";
/// Every folder `agy` 1.6.3 takes customizations from, in the workspace and
/// each parent up to its repository.
const FOLDERS: [&str; 4] = [".agents", ".agent", "_agents", "_agent"];

fn other_transport(entry: &ResourceEntry) -> Option<String> {
    let kind = entry.config.get("type").and_then(Value::as_str)?;
    (entry.kind == "mcp" && !matches!(kind, "stdio" | "http" | "streamable-http" | "streamable_http" | "streamableHttp")).then(|| kind.to_uppercase())
}

/// Marks what this harness cannot carry, with why.
pub(super) fn limit(entries: &mut [ResourceEntry]) {
    for entry in entries {
        let problem = if entry.id.starts_with(CODEX_SYSTEM) {
            "Works only in Codex".to_string()
        } else if let Some(transport) = other_transport(entry) {
            format!("{transport} MCP transport is not supported by Gemini")
        } else { continue };
        entry.available = false;
        entry.problem = Some(problem);
    }
}

/// A path as Windows programs write it, without the `\\?\` of a canonical one.
pub(crate) fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => PathBuf::from(format!(r"\\{share}")),
        None => PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// What a home must name as left out so that nothing of `root`'s own loads, or
/// the reason it cannot. `agy` compares these literally: whole path, forward
/// slashes, and the letter case of the folder it was started in. By name
/// instead, a selected skill called the same would be left out too.
pub(crate) fn workspace_excludes(root: &Path) -> Result<Vec<String>, StartBlock> {
    let shown = |path: &Path| plain(path).to_string_lossy().replace('\\', "/");
    let mut folders = vec![root.to_path_buf()];
    // The nearest of each kind. With both, the one further up: what `agy` does
    // not read costs nothing to leave out.
    let git = |folder: &Path| { let git = folder.join(".git"); git.is_file() || git.join("HEAD").is_file() };
    let jj = |folder: &Path| folder.join(".jj").is_dir();
    let tops = [root.ancestors().find(|folder| git(folder)), root.ancestors().find(|folder| jj(folder))];
    if let Some(repository) = tops.into_iter().flatten().min_by_key(|folder| folder.components().count()) {
        folders.extend(root.ancestors().skip(1).take_while(|folder| folder.starts_with(repository)).map(Path::to_path_buf));
    }
    let mut excludes = BTreeSet::new();
    for folder in folders.iter().flat_map(|folder| FOLDERS.iter().map(|name| folder.join(name))) {
        let unreadable = |path: &Path| StartBlock::WorkspaceUnreadable { path: shown(path) };
        let defines = |path: &Path| StartBlock::WorkspaceDefines { path: shown(path) };
        let entries = |path: &Path| match std::fs::read_dir(path) {
            Ok(entries) => entries.map(|entry| entry.map(|entry| entry.path())).collect::<io::Result<Vec<_>>>().map_err(|_| unreadable(path)),
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(Vec::new()),
            Err(_) => Err(unreadable(path)),
        };
        if entries(&folder)?.is_empty() { continue }
        for name in ["mcp_config.json", "plugins.json"] {
            let file = folder.join(name);
            if file.symlink_metadata().is_ok() { return Err(defines(&file)); }
        }
        let plugins = folder.join("plugins");
        if !entries(&plugins)?.is_empty() { return Err(defines(&plugins)); }
        // This file can bring in skills from anywhere.
        let list = folder.join("skills.json");
        match std::fs::read(&list) {
            Ok(bytes) => {
                let list_value: Value = serde_json::from_slice(&bytes).map_err(|_| unreadable(&list))?;
                let brings = |key: &str| list_value.get(key).is_some_and(|value| !(value.is_null() || value == &json!(false) || value.as_array().is_some_and(Vec::is_empty) || value.as_object().is_some_and(Map::is_empty)));
                if !list_value.is_object() || brings("entries") || brings("inherits") { return Err(defines(&list)); }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(unreadable(&list)),
        }
        excludes.extend(entries(&folder.join("skills"))?.iter().map(|skill| shown(skill)));
    }
    Ok(excludes.into_iter().collect())
}

/// Why a worker could not run in `root` whatever its selection.
pub fn workspace_problem(root: &Path) -> Option<StartBlock> {
    workspace_excludes(root).err()
}

fn unavailable(error: DesktopError) -> StartBlock {
    StartBlock::ResourceUnavailable { reason: error.message }
}

/// The name `agy` will know a skill by.
fn skill_name(skill: &SelectedSkill) -> Option<String> {
    let text = std::fs::read_to_string(&skill.path).ok()?;
    super::super::skills::parse_frontmatter(&text).name.filter(|name| !name.is_empty())
        .or_else(|| Some(skill.path.parent()?.file_name()?.to_string_lossy().into_owned()))
}

/// Resolves a selection for a Gemini worker in `root`, or says why it cannot
/// start. Reads only: a launch calls [`ResolvedResources::hold`] as well.
pub fn resolve(catalog: &ResourceCatalog, selection: &ResourceSelection, environment: &HashMap<String, String>, root: &Path) -> Result<ResolvedResources, StartBlock> {
    let workspace_excludes = workspace_excludes(root)?;
    let chosen = expand_skills(catalog, selection);
    for id in chosen.iter().chain(&selection.mcps) {
        let entry = catalog.entries.iter().find(|entry| entry.id == *id);
        if let Some(name) = id.strip_prefix(CODEX_SYSTEM) {
            return Err(StartBlock::ResourceProviderOnly { name: entry.map_or(name, |entry| &entry.name).to_string(), provider: Provider::Codex });
        }
        if let Some(entry) = entry && let Some(transport) = other_transport(entry) {
            return Err(StartBlock::TransportUnsupported { name: entry.name.clone(), transport });
        }
    }
    // The other harnesses go without a built-in this computer cannot run.
    for (id, name) in [(BUILTIN_WEB, "ThingMaker Web"), (BUILTIN_IMAGES, "Local images")] {
        if !selection.mcps.iter().any(|selected| selected == id) { continue }
        let entry = catalog.entries.iter().find(|entry| entry.id == id);
        if entry.is_some_and(|entry| entry.available) { continue }
        let reason = entry.and_then(|entry| entry.problem.clone())
            .or_else(|| crate::agents::local::images::unsupported_reason().filter(|_| id == BUILTIN_IMAGES).map(str::to_string))
            .unwrap_or_else(|| format!("{name} is not available on this computer."));
        return Err(StartBlock::ResourceUnavailable { reason });
    }
    let mut resolved = super::preview(catalog, selection, environment).map_err(unavailable)?;
    let mut names = BTreeSet::new();
    for skill in &resolved.skill_sources {
        let name = skill_name(skill).ok_or_else(|| StartBlock::ResourceUnavailable { reason: format!("The selected skill {} could not be read.", skill.name) })?;
        // `agy` would keep one of them and say nothing.
        if !names.insert(name.to_lowercase()) {
            return Err(StartBlock::ResourceUnavailable { reason: format!("Two selected skills are called {name}, and Gemini can load only one of them. Select one.") });
        }
    }
    resolved.revision = content_hash(json!([resolved.revision, workspace_excludes]).to_string().as_bytes());
    resolved.workspace_excludes = workspace_excludes;
    Ok(resolved)
}

/// One server as `mcp_config.json` takes it.
fn server(config: &Value) -> Value {
    let mut out = Map::new();
    if let Some(url) = config.get("url").filter(|url| url.is_string()) {
        out.insert("serverUrl".into(), url.clone());
        out.insert("headers".into(), pairs(config.get("headers")));
        return Value::Object(out);
    }
    out.insert("command".into(), config["command"].clone());
    out.insert("args".into(), config.get("args").cloned().unwrap_or_else(|| json!([])));
    let mut env = pairs(config.get("env"));
    // The server runs as it does for any other agent: on the person's own
    // home, not on the one made to keep `agy` to this selection.
    if let Some(env) = env.as_object_mut() {
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
            let real = std::env::var(name).ok().or_else(|| (name == "HOME").then(|| std::env::home_dir().map(|home| home.to_string_lossy().into_owned())).flatten());
            if !env.keys().any(|key| key.eq_ignore_ascii_case(name)) && let Some(real) = real { env.insert(name.into(), json!(real)); }
        }
    }
    out.insert("env".into(), env);
    if let Some(cwd) = config.get("cwd").filter(|cwd| cwd.is_string()) { out.insert("cwd".into(), cwd.clone()); }
    Value::Object(out)
}

/// A map as configuration files write it, or ACP's list of names and values.
fn pairs(value: Option<&Value>) -> Value {
    match value {
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(Value::Array(list)) => Value::Object(list.iter().filter_map(|entry| Some((entry["name"].as_str()?.to_string(), entry["value"].clone()))).collect()),
        _ => json!({}),
    }
}

/// The values an MCP definition may keep secret: environment, headers (and the
/// token after their scheme), and whatever follows the path of a URL.
fn secrets(config: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["env", "headers"] {
        for value in pairs(config.get(key)).as_object().into_iter().flat_map(Map::values).filter_map(Value::as_str) {
            out.push(value.to_string());
            if let Some((_, token)) = value.split_once(' ') { out.push(token.trim().to_string()); }
        }
    }
    if let Some(url) = config.get("url").and_then(Value::as_str).and_then(|url| reqwest::Url::parse(url).ok()) {
        out.extend(url.query().map(str::to_string));
        out.extend(url.query_pairs().map(|(_, value)| value.into_owned()));
        out.extend(url.password().map(str::to_string));
    }
    // An argument's own value, for the ones named like a credential.
    let args: Vec<&str> = config.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
    let private = |name: &str| ["token", "key", "secret", "password", "auth"].iter().any(|word| name.to_ascii_lowercase().contains(word));
    for (index, arg) in args.iter().enumerate().filter(|(_, arg)| arg.starts_with('-') && private(arg)) {
        match arg.split_once('=') {
            Some((_, value)) => out.push(value.to_string()),
            None => out.extend(args.get(index + 1).map(|value| value.to_string())),
        }
    }
    out
}

fn stage(skill: &SelectedSkill, skills: &Path) -> io::Result<()> {
    let source = skill.path.parent().ok_or_else(|| io::Error::other("missing skill directory"))?;
    let folder = source.file_name().ok_or_else(|| io::Error::other("invalid skill directory"))?.to_string_lossy().into_owned();
    let mut target = skills.join(&folder);
    for index in 2.. {
        if !target.exists() { break }
        target = skills.join(format!("{folder}-{index}"));
    }
    copy_skill_files(source, &target)?;
    if skill.staged_revision.is_some_and(|expected| skill_directory_hash(&target).ok() != Some(expected)) {
        return Err(io::Error::other("it changed while it was being copied. Retry the launch"));
    }
    // `agy` passes over a skill with no header, which the others load. The
    // copy gets one; the person's file is not touched.
    let file = target.join("SKILL.md");
    let text = String::from_utf8_lossy(&std::fs::read(&file)?).into_owned();
    if !text.trim_start_matches('\u{feff}').trim_start().starts_with("---") {
        let mut permissions = file.metadata()?.permissions();
        if permissions.readonly() {
            // Only the copy, in a folder nobody else can open.
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            std::fs::set_permissions(&file, permissions)?;
        }
        std::fs::write(&file, format!("---\nname: {}\ndescription: {}\n---\n{text}", json!(folder), json!(skill.description)))?;
    }
    Ok(())
}

/// Writes, in a private home's `config`, what of `root`'s own is left out.
pub(crate) fn leave_out(config: &Path, root: &Path) -> Result<(), StartBlock> {
    write_excludes(config, &workspace_excludes(root)?).map_err(|error| StartBlock::ResourceUnavailable { reason: format!("Could not prepare this worker's private folder: {error}") })
}

fn write_excludes(config: &Path, excludes: &[String]) -> io::Result<()> {
    std::fs::write(config.join("skills.json"), json!({ "exclude": excludes }).to_string())
}

/// Makes the worker's private home under `runs` and points the launch at it.
/// `extra` are ThingMaker's own servers for this session, as ACP writes them.
pub fn apply(resources: ResolvedResources, extra: Vec<Value>, launch: &mut AgentLaunch, runs: &Path, real_home: &Path) -> Result<(), DesktopError> {
    let AgentLaunch::Gemini(options) = launch else { return Err(DesktopError::unsupported("This harness does not support member resources")) };
    if options.account_home.is_some() { return Err(DesktopError::unsupported(StartBlock::ExtraAccountUnsupported.reason())); }
    if options.resume.is_some() { return Err(DesktopError::unsupported(StartBlock::ReopenUnsupported.reason())); }
    resources.hold();
    let mut definitions: BTreeMap<String, Value> = crate::agents::codex::resources::server_names(resources.mcps);
    for entry in extra {
        let Some(name) = entry["name"].as_str() else { continue };
        definitions.insert(name.to_string(), entry);
    }
    let hidden = definitions.values().flat_map(secrets).collect();
    let servers: Map<String, Value> = definitions.iter().map(|(name, config)| (name.clone(), server(config))).collect();
    let home = MemberHome::create(runs, real_home, hidden, |home| {
        let config = home.join(".gemini/config");
        let skills = config.join("skills");
        std::fs::create_dir_all(&skills)?;
        for skill in &resources.skill_sources {
            stage(skill, &skills).map_err(|error| io::Error::other(format!("the skill {} could not be prepared: {error}", skill.name)))?;
        }
        write_excludes(&config, &resources.workspace_excludes)?;
        std::fs::write(config.join("mcp_config.json"), json!({ "mcpServers": servers }).to_string())
    }).map_err(|error| DesktopError::io(format!("Could not prepare this worker's private folder: {error}")))?;
    options.member_home = Some(home);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{super::catalog, *};

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn skill(name: &str) -> String {
        format!("---\nname: {name}\ndescription: About {name}\n---\n")
    }

    /// A temporary home and a repository in it with a workspace inside.
    struct Fixture { _temp: tempfile::TempDir, home: PathBuf, repository: PathBuf, root: PathBuf }

    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let base = plain(&temp.path().canonicalize().unwrap());
        let (home, repository) = (base.join("home"), base.join("outer/repo"));
        write(&repository.join(".git/HEAD"), "ref: refs/heads/main\n");
        let root = repository.join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        Fixture { _temp: temp, home, repository, root }
    }

    impl Fixture {
        fn catalog(&self) -> ResourceCatalog {
            catalog(&self.home, &self.home.join(".claude"), Some(&self.root)).unwrap().for_provider(Provider::Gemini)
        }
        fn resolve(&self, skills: &[&str], mcps: &[&str]) -> Result<ResolvedResources, StartBlock> {
            let list = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
            resolve(&self.catalog(), &ResourceSelection { skills: list(skills), mcps: list(mcps), ..Default::default() }, &HashMap::from([("TOKEN".into(), "tok-123456".into())]), &self.root)
        }
    }

    #[test]
    fn every_skill_agy_would_read_from_the_project_is_named_as_left_out() {
        let f = fixture();
        write(&f.root.join(".agents/skills/near/SKILL.md"), &skill("near"));
        write(&f.root.join("_agent/skills/odd name ñ/SKILL.md"), &skill("odd"));
        write(&f.repository.join(".agent/skills/up/SKILL.md"), &skill("up"));
        write(&f.repository.join("../.agents/skills/above/SKILL.md"), &skill("above the repository"));
        let slashes = |path: PathBuf| path.to_string_lossy().replace('\\', "/");
        let mut expected = vec![slashes(f.root.join(".agents/skills/near")), slashes(f.root.join("_agent/skills/odd name ñ")), slashes(f.repository.join(".agent/skills/up"))];
        expected.sort();
        assert_eq!(workspace_excludes(&f.root).unwrap(), expected);
        // The same through a canonical path, which Windows writes its own way.
        assert_eq!(workspace_excludes(&f.root.canonicalize().unwrap()).unwrap(), expected);
        // A jj repository counts, and the one further up decides.
        std::fs::create_dir(f.repository.join("../.jj")).unwrap();
        assert!(workspace_excludes(&f.root).unwrap().iter().any(|path| path.ends_with("/above")));
        std::fs::remove_dir(f.repository.join("../.jj")).unwrap();
        // An empty `.git` is no repository to agy, which looks further up.
        write(&f.repository.join("../.git/HEAD"), "ref: x\n");
        std::fs::remove_file(f.repository.join(".git/HEAD")).unwrap();
        assert!(workspace_excludes(&f.root).unwrap().iter().any(|path| path.ends_with("/above")));
    }

    #[test]
    fn a_project_that_brings_servers_plugins_or_skill_lists_blocks_the_worker() {
        for (file, text) in [("mcp_config.json", "{}"), ("plugins/tool/plugin.json", "{}"), ("plugins.json", "{}"), ("skills.json", r#"{"entries":[{"path":"../x"}]}"#), ("skills.json", r#"{"inherits":true}"#)] {
            for folder in ["app/.agents", "_agents"] {
                let f = fixture();
                write(&f.repository.join(folder).join(file), text);
                let block = f.resolve(&[], &[]).err();
                assert!(matches!(&block, Some(StartBlock::WorkspaceDefines { path }) if path.contains(folder) && !path.contains('\\')), "{folder}/{file}: {block:?}");
            }
        }
        let f = fixture();
        write(&f.root.join(".agents/skills.json"), r#"{"exclude":["x"],"entries":[]}"#);
        std::fs::create_dir_all(f.root.join(".agents/plugins")).unwrap();
        assert!(f.resolve(&[], &[]).is_ok(), "nothing is brought in");
        write(&f.root.join(".agents/skills.json"), "not json");
        assert!(matches!(f.resolve(&[], &[]), Err(StartBlock::WorkspaceUnreadable { .. })));
    }

    #[test]
    fn what_gemini_cannot_carry_is_named_never_dropped() {
        let f = fixture();
        write(&f.home.join(".codex/skills/.system/imagegen/SKILL.md"), &skill("imagegen"));
        write(&f.home.join(".claude/skills/draw/SKILL.md"), &skill("draw"));
        write(&f.home.join(".agents/skills/other/SKILL.md"), &skill("Draw"));
        write(&f.home.join(".claude.json"), r#"{"mcpServers":{"old":{"type":"sse","url":"https://example.test/sse"},"keyed":{"command":"x","env":{"K":"${ABSENT}"}}}}"#);
        let found = f.catalog();
        let entry = |id: &str| found.entries.iter().find(|entry| entry.id == id).unwrap();
        assert_eq!(entry("skill:codex-system:imagegen").problem.as_deref(), Some("Works only in Codex"));
        assert!(!entry("mcp:user:old").available && entry("skill:user:draw").available);

        assert_eq!(f.resolve(&["skill:codex-system:imagegen"], &[]).err(), Some(StartBlock::ResourceProviderOnly { name: "imagegen".into(), provider: Provider::Codex }));
        assert_eq!(f.resolve(&[], &["mcp:user:old"]).err(), Some(StartBlock::TransportUnsupported { name: "old".into(), transport: "SSE".into() }));
        let reason = |result: Result<ResolvedResources, StartBlock>| match result { Err(StartBlock::ResourceUnavailable { reason }) => reason, other => panic!("{:?}", other.err()) };
        assert!(reason(f.resolve(&["skill:user:gone"], &[])).contains("skill:user:gone is missing"));
        assert!(reason(f.resolve(&[], &["mcp:user:keyed"])).contains("ABSENT"));
        assert!(reason(f.resolve(&["skill:user:draw", "skill:agents-user:other"], &[])).contains("Two selected skills are called"));
    }

    #[test]
    fn a_built_in_that_is_not_ready_blocks_the_worker_with_its_reason() {
        let f = fixture();
        let ask = |catalog: &ResourceCatalog, id: &str| resolve(catalog, &ResourceSelection { mcps: vec![id.into()], ..Default::default() }, &HashMap::new(), &f.root);
        let entry = |id: &str, problem: Option<&str>| ResourceEntry { id: id.into(), kind: "mcp".into(), available: problem.is_none(), problem: problem.map(str::to_string), ..Default::default() };
        for id in [BUILTIN_IMAGES, BUILTIN_WEB] {
            let mut catalog = f.catalog();
            catalog.entries.retain(|entry| entry.id != id);
            assert!(matches!(ask(&catalog, id), Err(StartBlock::ResourceUnavailable { .. })), "{id} is not there at all");
            catalog.entries.push(entry(id, Some("Set it up first.")));
            assert_eq!(ask(&catalog, id).err(), Some(StartBlock::ResourceUnavailable { reason: "Set it up first.".into() }));
            catalog.entries.pop();
            catalog.entries.push(entry(id, None));
            assert!(ask(&catalog, id).is_ok());
        }
    }

    #[test]
    fn asking_whether_it_can_start_leaves_no_trace() {
        let f = fixture();
        write(&f.home.join(".claude/skills/draw/SKILL.md"), &skill("draw"));
        super::super::import_skills(&f.home, &f.home.join(".claude"), &f.home.join(".codex"), Some(&f.root), "claude").unwrap();
        let listing = || {
            fn walk(folder: &Path, out: &mut Vec<PathBuf>) {
                for entry in std::fs::read_dir(folder).unwrap().flatten() { out.push(entry.path()); if entry.path().is_dir() { walk(&entry.path(), out) } }
            }
            let mut out = Vec::new(); walk(&f.home, &mut out); out.sort(); out
        };
        let before = listing();
        f.resolve(&["skill:user:draw"], &[]).unwrap();
        assert_eq!(listing(), before);
    }

    #[cfg(windows)]
    #[test]
    fn a_worker_gets_a_home_with_exactly_its_selection() {
        use crate::agents::gemini::GeminiLaunchOptions;
        let f = fixture();
        write(&f.home.join(".claude/skills/draw/SKILL.md"), &skill("draw"));
        write(&f.home.join(".claude/skills/draw/scripts/run.py"), "print()");
        write(&f.home.join(".claude/skills/bare/SKILL.md"), "# No header\n");
        let bare = f.home.join(".claude/skills/bare/SKILL.md");
        let mut permissions = bare.metadata().unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&bare, permissions).unwrap();
        write(&f.home.join(".claude/skills/unselected/SKILL.md"), &skill("unselected"));
        write(&f.root.join(".agents/skills/draw/SKILL.md"), &skill("draw"));
        write(&f.home.join(".claude.json"), r#"{"mcpServers":{"files":{"command":"npx","args":["-y","x","--api-key","arg-secret"],"env":{"KEY":"${TOKEN}","AppData":"C:/mine"}},"web":{"type":"http","url":"https://example.test/mcp?k=url-secret","headers":{"Authorization":"Bearer head-secret"}},"unselected":{"command":"y"}}}"#);
        let resolved = f.resolve(&["skill:user:draw", "skill:user:bare"], &["mcp:user:files", "mcp:user:web"]).unwrap();
        let mut launch = AgentLaunch::Gemini(GeminiLaunchOptions::new(&f.root, "agy"));
        let own = json!({ "name": "local-images", "command": "tm", "args": ["x"], "env": [{ "name": "A", "value": "b" }] });
        let runs = f.home.join("data/member-runs");
        apply(resolved, vec![own], &mut launch, &runs, &f.home).unwrap();
        let AgentLaunch::Gemini(options) = &launch else { unreachable!() };
        let home = options.member_home.as_ref().unwrap();
        let config = home.path().join(".gemini/config");
        let mut skills: Vec<_> = std::fs::read_dir(config.join("skills")).unwrap().flatten().map(|entry| entry.file_name()).collect();
        skills.sort();
        assert_eq!(skills, ["bare", "draw"]);
        assert_eq!(std::fs::read_to_string(config.join("skills/draw/scripts/run.py")).unwrap(), "print()");
        assert!(std::fs::read_to_string(config.join("skills/bare/SKILL.md")).unwrap().starts_with("---\nname: \"bare\"\n"));
        assert_eq!(std::fs::read_to_string(f.home.join(".claude/skills/bare/SKILL.md")).unwrap(), "# No header\n");
        let read = |name: &str| serde_json::from_slice::<Value>(&std::fs::read(config.join(name)).unwrap()).unwrap();
        assert_eq!(read("skills.json"), json!({ "exclude": [f.root.join(".agents/skills/draw").to_string_lossy().replace('\\', "/")] }));
        let servers = &read("mcp_config.json")["mcpServers"];
        assert_eq!(servers.as_object().unwrap().keys().collect::<Vec<_>>(), ["files", "local-images", "web"]);
        assert_eq!(servers["web"], json!({ "serverUrl": "https://example.test/mcp?k=url-secret", "headers": { "Authorization": "Bearer head-secret" } }));
        assert_eq!((&servers["files"]["env"]["KEY"], &servers["files"]["env"]["AppData"]), (&json!("tok-123456"), &json!("C:/mine")));
        assert!(servers["files"]["env"].get("APPDATA").is_none(), "the person's own value stands");
        assert_eq!(servers["files"]["env"]["USERPROFILE"], json!(std::env::var("USERPROFILE").unwrap()), "a server runs on the real home");
        assert_eq!(servers["local-images"]["env"]["A"], "b");
        // The process, on the other hand, is on the private one.
        let env: BTreeMap<String, String> = launch.environment().into_iter().collect();
        for name in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"] { assert!(Path::new(&env[name]).starts_with(home.path()), "{name}"); }
        let shown = home.redact("tok-123456 arg-secret url-secret Bearer head-secret");
        assert!(!shown.contains("secret") && !shown.contains("tok-"), "{shown}");
        assert!(!format!("{launch:?}").contains("secret"));
    }

    #[test]
    fn an_extra_account_or_a_reopened_conversation_is_refused_again_at_launch() {
        use crate::agents::gemini::GeminiLaunchOptions;
        let f = fixture();
        let refused = |change: &dyn Fn(&mut GeminiLaunchOptions)| {
            let mut options = GeminiLaunchOptions::new(&f.root, "agy");
            change(&mut options);
            apply(f.resolve(&[], &[]).unwrap(), vec![], &mut AgentLaunch::Gemini(options), &f.home.join("runs"), &f.home).unwrap_err().message
        };
        assert!(refused(&|options| options.account_home = Some("other".into())).contains("default Antigravity account"));
        assert!(refused(&|options| options.resume = Some("c1".into())).contains("cannot be reopened or forked"));
        assert!(!f.home.join("runs").exists());
    }

    #[test]
    fn a_change_to_the_projects_own_skills_is_a_new_revision() {
        let f = fixture();
        let before = f.resolve(&[], &[]).unwrap().revision;
        assert_eq!(f.resolve(&[], &[]).unwrap().revision, before);
        write(&f.root.join(".agents/skills/new/SKILL.md"), &skill("new"));
        assert_ne!(f.resolve(&[], &[]).unwrap().revision, before);
    }
}
