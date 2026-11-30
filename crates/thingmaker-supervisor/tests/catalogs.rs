//! A catalog fetched end to end from a local bare repository: the real git,
//! the real clone flags, the swap into place, the reader and a skill install.
//! Real sources refuse local paths; only `Remote::local_for_tests` builds one.

use std::{path::Path, process::Command};

use thingmaker_supervisor::catalogs::{self, FetchOptions, ItemKind, ProblemKind, Remote, install, location};

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git_available() -> bool {
    Command::new("git").arg("--version").output().is_ok_and(|output| output.status.success())
}

#[test]
fn a_local_bare_repository_is_fetched_read_updated_and_kept_on_failure() {
    if !git_available() {
        eprintln!("skipping: git unavailable");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let work = temp.path().join("work");
    let bare = temp.path().join("catalog.git");
    let data = temp.path().join("data/catalogs");
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q"]);
    write(&work.join("thingmaker-catalog.json"), r#"{ "format": "thingmaker.catalog", "version": 1, "name": "Local crew", "description": "For tests", "maintainer": "Tests", "allowsSkills": true }"#);
    write(&work.join("teams/crew.team.json"), r#"{"name":"crew"}"#);
    write(&work.join("helpers/fixer.helper.json"), r#"{"name":"fixer"}"#);
    write(&work.join("skills/scene-tools/SKILL.md"), "---\nname: scene-tools\ndescription: Builds scenes\n---\nUse it.\n");
    write(&work.join("skills/scene-tools/notes/tips.md"), "tips\n");
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "First catalog"]);
    git(temp.path(), &["clone", "-q", "--bare", work.to_str().unwrap(), bare.to_str().unwrap()]);

    // The command path refuses this location; only the test-only remote takes it.
    assert!(Remote::parse(bare.to_str().unwrap()).is_err());
    assert!(Remote::parse(&format!("file://{}", bare.display())).is_err());
    let remote = Remote::local_for_tests(&bare);
    let id = location::source_id(&remote, None);
    assert!(location::valid_source_id(&id));

    let snapshot = catalogs::refresh(&data, &id, &remote, None, &FetchOptions::default(), 1_000);
    assert_eq!(snapshot.problem, None, "{:?}", snapshot.problem);
    assert_eq!(snapshot.name.as_deref(), Some("Local crew"));
    assert_eq!(snapshot.maintainer.as_deref(), Some("Tests"));
    assert!(snapshot.allows_skills);
    assert_eq!(snapshot.refreshed_at, Some(1_000));
    assert_eq!((snapshot.counts.teams, snapshot.counts.helpers, snapshot.counts.skills), (1, 1, 1));
    assert_eq!(catalogs::load_snapshot(&data, &id), Some(snapshot));
    let copy = catalogs::copy_dir(&data, &id);
    assert!(!copy.join(".git").exists(), "the copy keeps no history");
    let items = catalogs::items(&data, &id);
    assert_eq!(items.iter().map(|item| (item.kind, item.path.as_str())).collect::<Vec<_>>(),
        [(ItemKind::Team, "teams/crew.team.json"), (ItemKind::Helper, "helpers/fixer.helper.json"), (ItemKind::Skill, "skills/scene-tools")]);

    // A skill is read, then installed into ThingMaker's own folder.
    let preview = install::skill_preview(&copy, "skills/scene-tools").unwrap();
    assert_eq!(preview.files, ["SKILL.md", "notes/tips.md"]);
    let skills_root = temp.path().join("home/.thingmaker/skills");
    assert_eq!(install::install_skill(&copy, "skills/scene-tools", &skills_root).unwrap(), "skill:thingmaker:scene-tools");
    assert_eq!(std::fs::read_to_string(skills_root.join("scene-tools/notes/tips.md")).unwrap(), "tips\n");

    // An update to the repository reaches the copy on the next refresh.
    write(&work.join("teams/second.team.json"), r#"{"name":"second"}"#);
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "Second team"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "HEAD:main"]);
    let snapshot = catalogs::refresh(&data, &id, &remote, None, &FetchOptions::default(), 2_000);
    assert_eq!((snapshot.counts.teams, snapshot.refreshed_at), (2, Some(2_000)));

    // A branch that does not exist fails, keeps the previous copy and says why.
    let snapshot = catalogs::refresh(&data, &id, &remote, Some("nope"), &FetchOptions::default(), 3_000);
    let problem = snapshot.problem.clone().unwrap();
    assert_eq!(problem.kind, ProblemKind::NotFound, "{problem:?}");
    assert_eq!((snapshot.counts.teams, snapshot.refreshed_at, snapshot.name.as_deref()), (2, Some(2_000), Some("Local crew")));
    assert_eq!(catalogs::items(&data, &id).len(), 4, "the previous copy is still offered");
    let leftovers: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with('.')).collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // A named branch is fetched on its own.
    git(&work, &["checkout", "-q", "-b", "next"]);
    std::fs::remove_file(work.join("teams/crew.team.json")).unwrap();
    git(&work, &["commit", "-q", "-am", "Only the second team"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "next"]);
    let branch_id = location::source_id(&remote, Some("next"));
    assert_ne!(branch_id, id);
    let snapshot = catalogs::refresh(&data, &branch_id, &remote, Some("next"), &FetchOptions::default(), 4_000);
    assert_eq!((snapshot.problem.clone(), snapshot.counts.teams), (None, 1));

    // A repository without a catalog file is fetched and reported invalid.
    write(&work.join("README.md"), "x");
    git(&work, &["rm", "-q", "thingmaker-catalog.json"]);
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-q", "-m", "No catalog file"]);
    git(&work, &["push", "-q", bare.to_str().unwrap(), "next"]);
    let snapshot = catalogs::refresh(&data, &branch_id, &remote, Some("next"), &FetchOptions::default(), 5_000);
    assert_eq!(snapshot.problem.map(|problem| problem.kind), Some(ProblemKind::Invalid));
    assert!(catalogs::items(&data, &branch_id).is_empty());

    catalogs::remove_copy(&data, &id).unwrap();
    assert!(!catalogs::copy_dir(&data, &id).exists());
    assert_eq!(catalogs::load_snapshot(&data, &id), None);
}
