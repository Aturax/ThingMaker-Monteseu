//! Reading a catalog's copy: `thingmaker-catalog.json`, `teams/*.team.json`,
//! `helpers/*.helper.json` and, when the catalog allows them,
//! `skills/<name>/`.
//!
//! The copy is someone else's repository, so nothing here follows a link or
//! reads outside it, and every file and folder is size-capped. A file over
//! its cap, not UTF-8, or a link is skipped rather than failing the catalog.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::Value;

use super::{CatalogCounts, CatalogItem, CatalogProblem, CatalogSkill, CatalogSnapshot, ItemKind};

pub const MANIFEST_FILE: &str = "thingmaker-catalog.json";
pub const MANIFEST_FORMAT: &str = "thingmaker.catalog";
pub const MANIFEST_VERSION: u64 = 1;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
/// The most a team or helper file, or a SKILL.md shown, may hold.
pub const MAX_TEXT_BYTES: u64 = 256 * 1024;
pub const MAX_SKILL_BYTES: u64 = 5 * 1024 * 1024;
pub const MAX_SKILL_FILES: usize = 200;
pub const MAX_ITEMS: usize = 500;
/// Folders deeper than this inside a skill are not walked.
const MAX_SKILL_DEPTH: usize = 16;

/// What a catalog says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub description: Option<String>,
    pub maintainer: Option<String>,
    pub allows_skills: bool,
}

/// What one copy offers, and how many files had to be skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogContents {
    pub manifest: Manifest,
    pub items: Vec<CatalogItem>,
    pub skipped: usize,
}

impl CatalogContents {
    pub fn counts(&self) -> CatalogCounts {
        let count = |kind| self.items.iter().filter(|item| item.kind == kind).count();
        CatalogCounts { teams: count(ItemKind::Team), helpers: count(ItemKind::Helper), skills: count(ItemKind::Skill) }
    }

    /// A problem only when every file failed: some skipped files among good
    /// ones are just left out.
    pub fn problem(&self) -> Option<CatalogProblem> {
        (self.items.is_empty() && self.skipped > 0).then(|| CatalogProblem::invalid(format!(
            "None of the {} files in this catalog could be read: each is over its size limit, not UTF-8 text, a link, or a skill folder over 5 MiB or 200 files.",
            self.skipped
        )))
    }

    pub fn snapshot(&self, refreshed_at: Option<u64>) -> CatalogSnapshot {
        CatalogSnapshot {
            name: Some(self.manifest.name.clone()),
            description: self.manifest.description.clone(),
            maintainer: self.manifest.maintainer.clone(),
            allows_skills: self.manifest.allows_skills,
            refreshed_at,
            counts: self.counts(),
            problem: self.problem(),
        }
    }
}

/// Reads a whole copy: its catalog file, then everything it offers.
pub fn read_catalog(root: &Path, catalog_id: &str) -> Result<CatalogContents, CatalogProblem> {
    let manifest = read_manifest(root)?;
    let mut items = Vec::new();
    let mut skipped = 0;
    for (folder, suffix, kind) in [("teams", ".team.json", ItemKind::Team), ("helpers", ".helper.json", ItemKind::Helper)] {
        for entry in real_children(&root.join(folder)) {
            let Some(name) = entry.name.as_deref() else { skipped += 1; continue };
            if !name.ends_with(suffix) || name.len() == suffix.len() {
                continue;
            }
            if !entry.is_file {
                skipped += 1;
                continue;
            }
            match read_text(&entry.path, MAX_TEXT_BYTES) {
                Some(text) => items.push(CatalogItem { catalog_id: catalog_id.into(), kind, path: format!("{folder}/{name}"), text: Some(text), skill: None }),
                None => skipped += 1,
            }
        }
    }
    if manifest.allows_skills {
        for entry in real_children(&root.join("skills")) {
            let Some(name) = entry.name.as_deref() else { skipped += 1; continue };
            if !entry.is_dir {
                continue;
            }
            match read_skill(&entry.path, name) {
                Some(skill) => items.push(CatalogItem { catalog_id: catalog_id.into(), kind: ItemKind::Skill, path: format!("skills/{name}"), text: None, skill: Some(skill) }),
                None => skipped += 1,
            }
        }
    }
    items.truncate(MAX_ITEMS);
    Ok(CatalogContents { manifest, items, skipped })
}

pub fn read_manifest(root: &Path) -> Result<Manifest, CatalogProblem> {
    let path = root.join(MANIFEST_FILE);
    let metadata = match std::fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(_) => return Err(CatalogProblem::invalid(format!("This repository has no {MANIFEST_FILE} at its root, so it is not a ThingMaker catalog."))),
    };
    if !metadata.is_file() {
        return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} must be a plain file, not a link or a folder.")));
    }
    let Some(text) = read_text(&path, MAX_MANIFEST_BYTES) else {
        return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} is over 64 KiB or not UTF-8 text.")));
    };
    let value: Value = serde_json::from_str(&text).map_err(|error| CatalogProblem::invalid(format!("{MANIFEST_FILE} is not valid JSON: {error}.")))?;
    let Some(object) = value.as_object() else {
        return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} must hold a JSON object.")));
    };
    match object.get("format").and_then(Value::as_str) {
        Some(MANIFEST_FORMAT) => {}
        Some(other) => return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} says its format is \"{other}\"; a catalog's is \"{MANIFEST_FORMAT}\"."))),
        None => return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} has no \"format\": a catalog's is \"{MANIFEST_FORMAT}\"."))),
    }
    match object.get("version") {
        Some(version) if version.as_u64() == Some(MANIFEST_VERSION) => {}
        Some(version) => return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} is version {version}, which this ThingMaker cannot read."))),
        None => return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} has no \"version\"."))),
    }
    let name = match object.get("name").and_then(Value::as_str).map(str::trim) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => return Err(CatalogProblem::invalid(format!("{MANIFEST_FILE} has no \"name\"."))),
    };
    let text_field = |key: &str| -> Result<Option<String>, CatalogProblem> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.trim().to_string()).filter(|text| !text.is_empty())),
            Some(_) => Err(CatalogProblem::invalid(format!("\"{key}\" in {MANIFEST_FILE} must be text."))),
        }
    };
    let description = text_field("description")?;
    let maintainer = text_field("maintainer")?;
    let allows_skills = match object.get("allowsSkills") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(allows)) => *allows,
        Some(_) => return Err(CatalogProblem::invalid(format!("\"allowsSkills\" in {MANIFEST_FILE} must be true or false."))),
    };
    Ok(Manifest { name, description, maintainer, allows_skills })
}

/// One file of a skill folder: its path relative to the folder, with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub relative: String,
    pub path: PathBuf,
    pub bytes: u64,
}

/// Every file of a skill folder, or why the folder cannot be used: a link or
/// special file anywhere in it, a name that is not UTF-8, or over 5 MiB or
/// 200 files.
pub fn scan_skill(dir: &Path) -> Result<Vec<SkillFile>, String> {
    fn walk(dir: &Path, prefix: &str, depth: usize, files: &mut Vec<SkillFile>, total: &mut u64) -> Result<(), String> {
        if depth > MAX_SKILL_DEPTH {
            return Err("its folders are nested too deeply".into());
        }
        let mut entries: Vec<_> = std::fs::read_dir(dir).map_err(|error| format!("it cannot be read: {error}"))?.collect::<Result<_, _>>().map_err(|error| format!("it cannot be read: {error}"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().into_string().map_err(|_| "it holds a file whose name is not UTF-8".to_string())?;
            let kind = entry.file_type().map_err(|error| format!("it cannot be read: {error}"))?;
            let relative = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if kind.is_symlink() {
                return Err(format!("{relative} is a link"));
            } else if kind.is_dir() {
                walk(&entry.path(), &relative, depth + 1, files, total)?;
            } else if kind.is_file() {
                let bytes = entry.metadata().map_err(|error| format!("it cannot be read: {error}"))?.len();
                *total += bytes;
                if *total > MAX_SKILL_BYTES {
                    return Err("it is over 5 MiB".into());
                }
                files.push(SkillFile { relative, path: entry.path(), bytes });
                if files.len() > MAX_SKILL_FILES {
                    return Err("it holds more than 200 files".into());
                }
            } else {
                return Err(format!("{relative} is not a plain file"));
            }
        }
        Ok(())
    }
    let metadata = std::fs::symlink_metadata(dir).map_err(|error| format!("it cannot be read: {error}"))?;
    if !metadata.is_dir() {
        return Err("it is not a folder".into());
    }
    let mut files = Vec::new();
    walk(dir, "", 0, &mut files, &mut 0)?;
    if !files.iter().any(|file| file.relative == "SKILL.md") {
        return Err("it has no SKILL.md".into());
    }
    Ok(files)
}

/// Whether a skill folder's name is safe to install under: letters, digits,
/// `.`, `_` and `-`, not starting with a dot.
pub fn valid_skill_folder(name: &str) -> bool {
    !name.is_empty() && name.len() <= 100 && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The skill folder `path` names in a copy (`skills/<name>`), checked: the
/// catalog allows skills, the name is safe, and the folder is usable.
pub fn skill_folder(root: &Path, path: &str) -> Result<(Manifest, String, Vec<SkillFile>), String> {
    let manifest = read_manifest(root).map_err(|problem| problem.message)?;
    if !manifest.allows_skills {
        return Err("This catalog does not offer skills.".into());
    }
    let name = path.strip_prefix("skills/").filter(|name| valid_skill_folder(name))
        .ok_or_else(|| "That is not a skill folder of this catalog.".to_string())?;
    let files = scan_skill(&root.join("skills").join(name)).map_err(|reason| format!("The skill {name} cannot be used: {reason}."))?;
    Ok((manifest, name.to_string(), files))
}

/// The name and description a SKILL.md gives itself, falling back to the
/// folder name and no description.
pub fn skill_identity(skill_md: &str, folder: &str) -> (String, String) {
    let front = crate::integrations::skills::parse_frontmatter(skill_md);
    let name = front.name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty()).unwrap_or_else(|| folder.to_string());
    (name, front.description.map(|text| text.trim().to_string()).unwrap_or_default())
}

fn read_skill(dir: &Path, folder: &str) -> Option<CatalogSkill> {
    if !valid_skill_folder(folder) {
        return None;
    }
    let files = scan_skill(dir).ok()?;
    let skill_md = files.iter().find(|file| file.relative == "SKILL.md")?;
    let text = read_prefix(&skill_md.path, MAX_TEXT_BYTES)?;
    let (name, description) = skill_identity(&String::from_utf8_lossy(&text), folder);
    Some(CatalogSkill { name, description, files: files.len(), bytes: files.iter().map(|file| file.bytes).sum() })
}

struct Child {
    name: Option<String>,
    path: PathBuf,
    is_file: bool,
    is_dir: bool,
}

/// The entries of a folder that is itself a real folder (not a link), sorted
/// by name. Links come back as neither file nor folder.
fn real_children(dir: &Path) -> Vec<Child> {
    if !std::fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Vec::new();
    }
    let mut children: Vec<Child> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| {
        let kind = entry.file_type().ok();
        Child {
            name: entry.file_name().into_string().ok(),
            path: entry.path(),
            is_file: kind.is_some_and(|kind| kind.is_file()),
            is_dir: kind.is_some_and(|kind| kind.is_dir()),
        }
    }).collect();
    children.sort_by(|a, b| a.path.cmp(&b.path));
    children
}

/// At most `cap + 1` bytes of a file, so a caller can tell it was over.
fn read_prefix(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// A whole file as UTF-8 text, or `None` when it is over `cap` or not UTF-8.
/// Callers check it is a plain file first.
pub fn read_text(path: &Path, cap: u64) -> Option<String> {
    let bytes = read_prefix(path, cap)?;
    if bytes.len() as u64 > cap {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn write(path: &Path, text: impl AsRef<[u8]>) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn manifest(allows_skills: bool) -> String {
        format!(r#"{{ "format": "thingmaker.catalog", "version": 1, "name": "Crew", "description": "Shared teams", "maintainer": "Someone", "allowsSkills": {allows_skills} }}"#)
    }

    /// A small catalog: one team, one helper, one skill.
    pub fn sample(root: &Path, allows_skills: bool) {
        write(&root.join(MANIFEST_FILE), manifest(allows_skills));
        write(&root.join("teams/crew.team.json"), r#"{"team":"crew"}"#);
        write(&root.join("helpers/fixer.helper.json"), r#"{"helper":"fixer"}"#);
        write(&root.join("skills/scene-tools/SKILL.md"), "---\nname: scene-tools\ndescription: Builds scenes\n---\nBody\n");
        write(&root.join("skills/scene-tools/scripts/run.sh"), "echo hi\n");
    }

    #[test]
    fn a_catalog_lists_its_teams_helpers_and_skills() {
        let temp = tempfile::tempdir().unwrap();
        sample(temp.path(), true);
        write(&temp.path().join("teams/README.md"), "not a team");
        let contents = read_catalog(temp.path(), "c1").unwrap();
        assert_eq!(contents.manifest, Manifest { name: "Crew".into(), description: Some("Shared teams".into()), maintainer: Some("Someone".into()), allows_skills: true });
        let paths: Vec<_> = contents.items.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, ["teams/crew.team.json", "helpers/fixer.helper.json", "skills/scene-tools"]);
        assert_eq!(contents.items[0].text.as_deref(), Some(r#"{"team":"crew"}"#));
        assert!(contents.items.iter().all(|item| item.catalog_id == "c1"));
        let skill = contents.items[2].skill.as_ref().unwrap();
        assert_eq!((skill.name.as_str(), skill.description.as_str(), skill.files), ("scene-tools", "Builds scenes", 2));
        assert_eq!(contents.counts(), CatalogCounts { teams: 1, helpers: 1, skills: 1 });
        assert_eq!(contents.problem(), None);
        let snapshot = contents.snapshot(Some(7));
        assert_eq!((snapshot.name.as_deref(), snapshot.refreshed_at, snapshot.allows_skills), (Some("Crew"), Some(7), true));
    }

    #[test]
    fn skills_are_left_out_when_the_catalog_does_not_allow_them() {
        let temp = tempfile::tempdir().unwrap();
        sample(temp.path(), false);
        let contents = read_catalog(temp.path(), "c").unwrap();
        assert_eq!(contents.counts(), CatalogCounts { teams: 1, helpers: 1, skills: 0 });
        assert_eq!(contents.skipped, 0);
        assert!(skill_folder(temp.path(), "skills/scene-tools").unwrap_err().contains("does not offer skills"));
    }

    #[test]
    fn a_skill_without_front_matter_is_named_after_its_folder() {
        let temp = tempfile::tempdir().unwrap();
        write(&temp.path().join(MANIFEST_FILE), manifest(true));
        write(&temp.path().join("skills/plain/SKILL.md"), "Just text\n");
        let contents = read_catalog(temp.path(), "c").unwrap();
        let skill = contents.items[0].skill.as_ref().unwrap();
        assert_eq!((skill.name.as_str(), skill.description.as_str()), ("plain", ""));
    }

    #[test]
    fn missing_or_invalid_catalog_files_say_what_is_wrong() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(read_catalog(root, "c").unwrap_err().message.contains("no thingmaker-catalog.json"));
        for (text, expected) in [
            ("not json", "not valid JSON"),
            ("[]", "JSON object"),
            (r#"{"version":1,"name":"x"}"#, "no \"format\""),
            (r#"{"format":"other","version":1,"name":"x"}"#, "format is \"other\""),
            (r#"{"format":"thingmaker.catalog","version":2,"name":"x"}"#, "version 2"),
            (r#"{"format":"thingmaker.catalog","version":1}"#, "no \"name\""),
            (r#"{"format":"thingmaker.catalog","version":1,"name":" "}"#, "no \"name\""),
            (r#"{"format":"thingmaker.catalog","version":1,"name":"x","description":3}"#, "\"description\""),
            (r#"{"format":"thingmaker.catalog","version":1,"name":"x","allowsSkills":"yes"}"#, "\"allowsSkills\""),
        ] {
            write(&root.join(MANIFEST_FILE), text);
            let problem = read_catalog(root, "c").unwrap_err();
            assert_eq!(problem.kind, super::super::ProblemKind::Invalid);
            assert!(problem.message.contains(expected), "{text}: {}", problem.message);
        }
        write(&root.join(MANIFEST_FILE), r#"{"format":"thingmaker.catalog","version":1,"name":"x"}"#);
        let contents = read_catalog(root, "c").unwrap();
        assert_eq!((contents.manifest.allows_skills, contents.manifest.description.clone()), (false, None));
    }

    #[test]
    fn oversized_and_non_utf8_files_are_skipped_and_named_only_when_all_fail() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join(MANIFEST_FILE), manifest(true));
        write(&root.join("teams/big.team.json"), vec![b'a'; MAX_TEXT_BYTES as usize + 1]);
        write(&root.join("helpers/latin.helper.json"), [0xff, 0xfe, b'x']);
        let contents = read_catalog(root, "c").unwrap();
        assert!(contents.items.is_empty());
        assert_eq!(contents.skipped, 2);
        assert!(contents.problem().unwrap().message.contains("None of the 2 files"));
        write(&root.join("teams/exact.team.json"), vec![b'a'; MAX_TEXT_BYTES as usize]);
        let contents = read_catalog(root, "c").unwrap();
        assert_eq!(contents.items.len(), 1);
        assert_eq!(contents.skipped, 2);
        assert_eq!(contents.problem(), None);
    }

    #[test]
    fn skill_folders_over_their_limits_are_skipped() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join(MANIFEST_FILE), manifest(true));
        write(&root.join("skills/many/SKILL.md"), "x");
        for index in 0..MAX_SKILL_FILES {
            write(&root.join(format!("skills/many/f{index}")), "x");
        }
        write(&root.join("skills/heavy/SKILL.md"), "x");
        write(&root.join("skills/heavy/blob.bin"), vec![0u8; MAX_SKILL_BYTES as usize]);
        write(&root.join("skills/no-skill-md/README.md"), "x");
        write(&root.join("skills/.hidden/SKILL.md"), "x");
        write(&root.join("skills/ok/SKILL.md"), "x");
        let contents = read_catalog(root, "c").unwrap();
        let paths: Vec<_> = contents.items.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, ["skills/ok"]);
        assert_eq!(contents.skipped, 4);
    }

    #[test]
    fn a_catalog_offers_at_most_500_items() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join(MANIFEST_FILE), manifest(false));
        for index in 0..MAX_ITEMS + 5 {
            write(&root.join(format!("teams/t{index:04}.team.json")), "{}");
        }
        assert_eq!(read_catalog(root, "c").unwrap().items.len(), MAX_ITEMS);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("secret.team.json"), "{\"secret\":true}");
        write(&outside.path().join("SKILL.md"), "outside");
        let root = temp.path();
        sample(root, true);
        symlink(outside.path().join("secret.team.json"), root.join("teams/link.team.json")).unwrap();
        symlink(outside.path(), root.join("skills/linked")).unwrap();
        symlink(outside.path().join("SKILL.md"), root.join("skills/scene-tools/extra.md")).unwrap();
        let contents = read_catalog(root, "c").unwrap();
        let paths: Vec<_> = contents.items.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, ["teams/crew.team.json", "helpers/fixer.helper.json"]);
        assert!(contents.items.iter().all(|item| !item.text.as_deref().unwrap_or("").contains("secret")));
        assert!(skill_folder(root, "skills/scene-tools").unwrap_err().contains("is a link"));

        // A linked folder or catalog file is not read either.
        let other = tempfile::tempdir().unwrap();
        write(&other.path().join(MANIFEST_FILE), manifest(false));
        std::fs::create_dir_all(other.path().join("x")).unwrap();
        symlink(outside.path(), other.path().join("teams")).unwrap();
        assert!(read_catalog(other.path(), "c").unwrap().items.is_empty());
        let linked = tempfile::tempdir().unwrap();
        symlink(other.path().join(MANIFEST_FILE), linked.path().join(MANIFEST_FILE)).unwrap();
        assert!(read_catalog(linked.path(), "c").unwrap_err().message.contains("plain file"));
    }

    #[test]
    fn skill_folder_paths_are_checked() {
        let temp = tempfile::tempdir().unwrap();
        sample(temp.path(), true);
        assert_eq!(skill_folder(temp.path(), "skills/scene-tools").unwrap().1, "scene-tools");
        for path in ["skills/../teams", "skills/", "teams/crew.team.json", "skills/scene-tools/scripts", "skills/missing", "/skills/scene-tools", "skills/.git"] {
            assert!(skill_folder(temp.path(), path).is_err(), "{path} should be refused");
        }
    }
}
