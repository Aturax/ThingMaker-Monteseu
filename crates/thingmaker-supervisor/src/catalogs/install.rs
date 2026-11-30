//! Reading a catalog's skill before installing it, and copying it into
//! ThingMaker's own skills folder (`~/.thingmaker/skills`), where every
//! agent's selector already finds it.
//!
//! The copy is assembled in a temporary folder beside the target and renamed
//! into place, so a half-copied skill is never listed. Only plain files and
//! folders are copied, within the same caps the reader applies.

use std::path::Path;

use crate::error::DesktopError;

use super::{
    CatalogSkillPreview,
    reader::{self, MAX_TEXT_BYTES, SkillFile},
};

/// The member-resource id the skills catalog lists a skill installed in
/// ThingMaker's folder under.
pub fn installed_skill_id(folder: &str) -> String {
    format!("skill:thingmaker:{folder}")
}

/// A skill's SKILL.md (at most 256 KiB of it) and its files, from a copy.
pub fn skill_preview(copy: &Path, path: &str) -> Result<CatalogSkillPreview, DesktopError> {
    let (_, folder, files) = reader::skill_folder(copy, path).map_err(DesktopError::not_ready)?;
    let skill_md = files.iter().find(|file| file.relative == "SKILL.md").ok_or_else(|| DesktopError::not_ready("The skill has no SKILL.md."))?;
    let mut bytes = std::fs::read(&skill_md.path).map_err(|error| DesktopError::io(format!("The skill could not be read: {error}")))?;
    bytes.truncate(MAX_TEXT_BYTES as usize);
    let skill_md = String::from_utf8_lossy(&bytes).into_owned();
    let (name, _) = reader::skill_identity(&skill_md, &folder);
    Ok(CatalogSkillPreview { name, skill_md, files: files.into_iter().map(|file| file.relative).collect() })
}

/// Copies one of a copy's skills into `skills_root` and returns its id. A
/// skill of that name already there is fine when it is identical, and
/// refused when it differs: it may be the person's own.
pub fn install_skill(copy: &Path, path: &str, skills_root: &Path) -> Result<String, DesktopError> {
    let (_, folder, files) = reader::skill_folder(copy, path).map_err(DesktopError::not_ready)?;
    let id = installed_skill_id(&folder);
    let target = skills_root.join(&folder);
    if std::fs::symlink_metadata(&target).is_ok() {
        return if same_files(&files, &target) {
            Ok(id)
        } else {
            Err(DesktopError::conflict(format!("A different skill named {folder} is already in ThingMaker's skills folder. Rename or remove it there first.")))
        };
    }
    std::fs::create_dir_all(skills_root).map_err(|error| DesktopError::io(format!("ThingMaker's skills folder could not be created: {error}")))?;
    let temp = tempfile::Builder::new().prefix(".catalog-install-").tempdir_in(skills_root)
        .map_err(|error| DesktopError::io(format!("The skill could not be copied: {error}")))?;
    let staged = temp.path().join(&folder);
    copy_files(&files, &staged).map_err(|error| DesktopError::io(format!("The skill could not be copied: {error}")))?;
    std::fs::rename(&staged, &target).map_err(|error| {
        if std::fs::symlink_metadata(&target).is_ok() {
            DesktopError::conflict(format!("A skill named {folder} appeared in ThingMaker's skills folder while this one was being copied."))
        } else {
            DesktopError::io(format!("The skill could not be put in place: {error}"))
        }
    })?;
    Ok(id)
}

fn copy_files(files: &[SkillFile], staged: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(staged)?;
    for file in files {
        // Each was checked to be a plain file inside the skill; check again
        // in case the copy changed since.
        if !std::fs::symlink_metadata(&file.path)?.is_file() {
            return Err(std::io::Error::other(format!("{} is no longer a plain file", file.relative)));
        }
        let destination = staged.join(&file.relative);
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&file.path, &destination)?;
    }
    Ok(())
}

/// Whether an installed folder holds exactly these files, byte for byte.
fn same_files(files: &[SkillFile], installed: &Path) -> bool {
    let Ok(existing) = reader::scan_skill(installed) else { return false };
    existing.len() == files.len()
        && existing.iter().zip(files).all(|(have, want)| {
            have.relative == want.relative && have.bytes == want.bytes
                && matches!((std::fs::read(&have.path), std::fs::read(&want.path)), (Ok(a), Ok(b)) if a == b)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogs::reader::tests::{manifest, sample, write};
    use crate::error::ErrorCode;

    #[test]
    fn a_skill_is_previewed_with_its_files() {
        let temp = tempfile::tempdir().unwrap();
        sample(temp.path(), true);
        let preview = skill_preview(temp.path(), "skills/scene-tools").unwrap();
        assert_eq!(preview.name, "scene-tools");
        assert!(preview.skill_md.contains("Builds scenes"));
        assert_eq!(preview.files, ["SKILL.md", "scripts/run.sh"]);
    }

    #[test]
    fn a_long_skill_md_is_cut_for_the_preview() {
        let temp = tempfile::tempdir().unwrap();
        write(&temp.path().join(reader::MANIFEST_FILE), manifest(true));
        write(&temp.path().join("skills/long/SKILL.md"), "a".repeat(MAX_TEXT_BYTES as usize + 10));
        assert_eq!(skill_preview(temp.path(), "skills/long").unwrap().skill_md.len(), MAX_TEXT_BYTES as usize);
    }

    #[test]
    fn installing_copies_the_folder_and_returns_its_id() {
        let catalog = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        sample(catalog.path(), true);
        let root = home.path().join(".thingmaker/skills");
        assert_eq!(install_skill(catalog.path(), "skills/scene-tools", &root).unwrap(), "skill:thingmaker:scene-tools");
        assert_eq!(std::fs::read_to_string(root.join("scene-tools/scripts/run.sh")).unwrap(), "echo hi\n");
        assert!(root.join("scene-tools/SKILL.md").is_file());
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["scene-tools"], "the temporary folder is gone");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(catalog.path().join("skills/scene-tools/scripts/run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::remove_dir_all(root.join("scene-tools")).unwrap();
            install_skill(catalog.path(), "skills/scene-tools", &root).unwrap();
            assert_eq!(std::fs::metadata(root.join("scene-tools/scripts/run.sh")).unwrap().permissions().mode() & 0o111, 0o111, "a script stays runnable");
        }

        // Installing the same skill again is fine; a different one of that name is not.
        assert_eq!(install_skill(catalog.path(), "skills/scene-tools", &root).unwrap(), "skill:thingmaker:scene-tools");
        std::fs::write(root.join("scene-tools/SKILL.md"), "edited by the person").unwrap();
        let error = install_skill(catalog.path(), "skills/scene-tools", &root).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(std::fs::read_to_string(root.join("scene-tools/SKILL.md")).unwrap(), "edited by the person");
        std::fs::write(root.join("scene-tools/SKILL.md"), std::fs::read(catalog.path().join("skills/scene-tools/SKILL.md")).unwrap()).unwrap();
        std::fs::write(root.join("scene-tools/extra.txt"), "x").unwrap();
        assert_eq!(install_skill(catalog.path(), "skills/scene-tools", &root).unwrap_err().code, ErrorCode::Conflict);
    }

    #[test]
    fn installing_is_refused_outside_a_catalog_that_allows_skills() {
        let catalog = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("skills");
        sample(catalog.path(), false);
        assert!(install_skill(catalog.path(), "skills/scene-tools", &root).unwrap_err().message.contains("does not offer skills"));
        sample(catalog.path(), true);
        for path in ["teams/crew.team.json", "skills/../teams", "skills/missing", "skills/scene-tools/scripts", "../outside"] {
            assert!(install_skill(catalog.path(), path, &root).is_err(), "{path} should be refused");
        }
        write(&catalog.path().join("skills/heavy/SKILL.md"), "x");
        write(&catalog.path().join("skills/heavy/blob"), vec![0u8; reader::MAX_SKILL_BYTES as usize]);
        assert!(install_skill(catalog.path(), "skills/heavy", &root).unwrap_err().message.contains("over 5 MiB"));
        assert!(!root.exists(), "nothing was written");
    }

    #[cfg(unix)]
    #[test]
    fn a_skill_holding_a_link_is_never_installed() {
        let catalog = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        sample(catalog.path(), true);
        std::os::unix::fs::symlink("/etc/hosts", catalog.path().join("skills/scene-tools/hosts")).unwrap();
        let root = home.path().join("skills");
        assert!(install_skill(catalog.path(), "skills/scene-tools", &root).unwrap_err().message.contains("is a link"));
        assert!(!root.join("scene-tools").exists());
    }
}
