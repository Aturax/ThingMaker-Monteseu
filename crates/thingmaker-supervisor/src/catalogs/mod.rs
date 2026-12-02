//! Team catalogs: git repositories of shareable teams, helpers and skills.
//!
//! A catalog is fetched with the git already on the computer, so a private
//! repository works for anyone whose git can clone it; ThingMaker never asks
//! for GitHub credentials. Each copy lives in its own folder under the data
//! folder, with a small JSON file beside it saying what the last fetch found,
//! so listing the sources needs no network.
//!
//! - [`location`]: what the person typed, checked and turned into a git URL.
//! - [`fetch`]: a hardened shallow clone swapped into place, and git's
//!   failures put in plain words.
//! - [`reader`]: the catalog file, teams, helpers and skills of a copy.
//! - [`install`]: copying one of a catalog's skills into ThingMaker's own
//!   skills folder.
//!
//! The shapes here serialize exactly as the "Team catalogs" block of the
//! contracts describes them.

pub mod fetch;
pub mod install;
pub mod location;
pub mod reader;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use fetch::{FetchOptions, refresh};
pub use location::{DEFAULT_CATALOG_ID, DEFAULT_CATALOG_LOCATION, Remote};

/// A catalog the person added. `location` is as typed; a token, when there is
/// one, stays in the system keychain and only `has_token` says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSource {
    pub id: String,
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub is_default: bool,
    pub has_token: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProblemKind {
    NoAccess,
    NotFound,
    GitMissing,
    Network,
    Invalid,
    Other,
}

/// Why a catalog could not be read. `detail` is git's own words, when it said any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogProblem {
    pub kind: ProblemKind,
    pub message: String,
    pub detail: Option<String>,
}

impl CatalogProblem {
    pub fn new(kind: ProblemKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), detail: None }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ProblemKind::Invalid, message)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogCounts {
    pub teams: usize,
    pub helpers: usize,
    pub skills: usize,
}

/// What the last fetch of one catalog found: everything in its status but
/// the source, which the settings hold. Kept in `<id>.json` beside the copy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSnapshot {
    pub name: Option<String>,
    pub description: Option<String>,
    pub maintainer: Option<String>,
    pub allows_skills: bool,
    /// Unix ms of the last fetch that succeeded.
    pub refreshed_at: Option<u64>,
    pub counts: CatalogCounts,
    pub problem: Option<CatalogProblem>,
}

/// A catalog as it was last fetched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStatus {
    pub source: CatalogSource,
    #[serde(flatten)]
    pub snapshot: CatalogSnapshot,
}

/// A skill a catalog carries: its folder under `skills/` and its SKILL.md front matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSkill {
    pub name: String,
    pub description: String,
    pub files: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    Team,
    Helper,
    Skill,
}

/// One thing a catalog offers. A team or helper is passed on unparsed as
/// `text`, for the interface's own team-file reader; a skill as `skill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub catalog_id: String,
    pub kind: ItemKind,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<CatalogSkill>,
}

/// A skill's SKILL.md and the files beside it, shown before it is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogSkillPreview {
    pub name: String,
    pub skill_md: String,
    pub files: Vec<String>,
}

/// Where one catalog's copy lives.
pub fn copy_dir(catalogs_dir: &Path, id: &str) -> PathBuf {
    catalogs_dir.join(id)
}

fn snapshot_file(catalogs_dir: &Path, id: &str) -> PathBuf {
    catalogs_dir.join(format!("{id}.json"))
}

/// What the last fetch found, from disk only. `None` before the first fetch.
pub fn load_snapshot(catalogs_dir: &Path, id: &str) -> Option<CatalogSnapshot> {
    let bytes = std::fs::read(snapshot_file(catalogs_dir, id)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn save_snapshot(catalogs_dir: &Path, id: &str, snapshot: &CatalogSnapshot) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(catalogs_dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(catalogs_dir)?;
    temp.write_all(&serde_json::to_vec_pretty(snapshot).map_err(std::io::Error::other)?)?;
    temp.persist(snapshot_file(catalogs_dir, id)).map_err(|error| error.error)?;
    Ok(())
}

/// Removes a catalog's copy and what its last fetch found.
pub fn remove_copy(catalogs_dir: &Path, id: &str) -> std::io::Result<()> {
    let copy = copy_dir(catalogs_dir, id);
    match std::fs::symlink_metadata(&copy) {
        Ok(_) => std::fs::remove_dir_all(&copy)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match std::fs::remove_file(snapshot_file(catalogs_dir, id)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Everything one catalog's copy offers, when it has one and its catalog
/// file is valid. A copy kept from an earlier fetch still counts.
pub fn items(catalogs_dir: &Path, id: &str) -> Vec<CatalogItem> {
    let copy = copy_dir(catalogs_dir, id);
    if !copy.is_dir() {
        return Vec::new();
    }
    reader::read_catalog(&copy, id).map(|contents| contents.items).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn status_serializes_as_the_contracts_describe_it() {
        let status = CatalogStatus {
            source: CatalogSource { id: "default".into(), location: "Monteseu/thingmaker-teams".into(), branch: None, is_default: true, has_token: false },
            snapshot: CatalogSnapshot {
                name: Some("Teams".into()),
                allows_skills: true,
                refreshed_at: Some(5),
                counts: CatalogCounts { teams: 1, helpers: 2, skills: 3 },
                problem: Some(CatalogProblem::new(ProblemKind::NoAccess, "No access")),
                ..Default::default()
            },
        };
        assert_eq!(serde_json::to_value(&status).unwrap(), json!({
            "source": { "id": "default", "location": "Monteseu/thingmaker-teams", "isDefault": true, "hasToken": false },
            "name": "Teams", "description": null, "maintainer": null, "allowsSkills": true, "refreshedAt": 5,
            "counts": { "teams": 1, "helpers": 2, "skills": 3 },
            "problem": { "kind": "noAccess", "message": "No access", "detail": null },
        }));
        let item = CatalogItem { catalog_id: "a".into(), kind: ItemKind::Skill, path: "skills/x".into(), text: None,
            skill: Some(CatalogSkill { name: "x".into(), description: String::new(), files: 1, bytes: 2 }) };
        assert_eq!(serde_json::to_value(&item).unwrap(), json!({
            "catalogId": "a", "kind": "skill", "path": "skills/x", "skill": { "name": "x", "description": "", "files": 1, "bytes": 2 },
        }));
        let preview = CatalogSkillPreview { name: "x".into(), skill_md: "md".into(), files: vec!["SKILL.md".into()] };
        assert_eq!(serde_json::to_value(&preview).unwrap(), json!({ "name": "x", "skillMd": "md", "files": ["SKILL.md"] }));
    }

    #[test]
    fn snapshots_round_trip_and_are_removed_with_the_copy() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("catalogs");
        assert_eq!(load_snapshot(&dir, "abc"), None);
        let snapshot = CatalogSnapshot { name: Some("n".into()), refreshed_at: Some(1), ..Default::default() };
        save_snapshot(&dir, "abc", &snapshot).unwrap();
        std::fs::create_dir_all(dir.join("abc/teams")).unwrap();
        assert_eq!(load_snapshot(&dir, "abc"), Some(snapshot));
        remove_copy(&dir, "abc").unwrap();
        assert!(!dir.join("abc").exists());
        assert_eq!(load_snapshot(&dir, "abc"), None);
        remove_copy(&dir, "abc").unwrap();
    }
}
