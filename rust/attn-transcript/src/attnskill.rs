mod plugin_skills;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::FileType;
use std::io::ErrorKind;
use std::sync::LazyLock;

use attn_foundation::{config, toolhome};
use attn_rt::files::Fs;
use attn_rt::golang::filepath::{Walk, clean, dir, join, mkdir_all, rel, walk_dir};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::pausepoint;
use sha1::{Digest, Sha1};

use crate::prompts::{BundledSkill, Files, attn_skill_files, workflow_skills};
pub use plugin_skills::{PluginSkill, sync_plugin_skills};

const HARNESS_SKILL_SYNC_ENV: &str = "ATTN_HARNESS_SKILL_SYNC";
const RETIRED_SKILL_CHECKED: &str = "retired-skill-checked";

fn is_missing(err: &PathError) -> bool {
    err.err.kind() == ErrorKind::NotFound
}

fn read(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    fs.read(path).map_err(|err| {
        let is_open = err.kind() == ErrorKind::IsADirectory;
        PathError::new(if is_open { "read" } else { "open" }, path, err)
    })
}

fn write(fs: &Fs, path: &str, content: &[u8], mode: u32) -> Result<(), PathError> {
    fs.write(path, content, mode)
        .map_err(|err| PathError::new("open", path, err))
}

/// Go's os.Remove, of a file or an empty folder. What is not there is removed.
fn remove(fs: &Fs, path: &str) -> Result<(), PathError> {
    let is_dir = fs.symlink_metadata(path).is_ok_and(|info| info.is_dir());
    let removed = if is_dir {
        fs.remove_dir(path)
    } else {
        fs.remove_file(path)
    };
    let removed = removed.map_err(|err| PathError::new("remove", path, err));
    removed.or_else(|err| if is_missing(&err) { Ok(()) } else { Err(err) })
}

/// The folder of the skill and those below it, each before what it holds.
fn folders(files: &Files, skill_dir: &str) -> BTreeSet<String> {
    let mut folders = BTreeSet::from([clean(skill_dir)]);
    for (path, _) in files.iter() {
        let above = path.match_indices('/').map(|(end, _)| &path[..end]);
        folders.extend(above.map(|folder| join(&[skill_dir, folder])));
    }
    folders
}

fn install_bundled_skill(fs: &Fs, files: &Files, skill_dir: &str) -> Result<(), String> {
    let mut expected = BTreeSet::new();
    for (path, content) in files.iter() {
        let target = join(&[skill_dir, path]);
        let folder = dir(&target);
        if !expected.contains(&folder) {
            mkdir_all(fs, &folder, 0o755)
                .map_err(|err| format!("create attn skill directory {folder}: {err}"))?;
            expected.insert(folder);
        }
        let current = read(fs, &target);
        let installed = match &current {
            Ok(current) => current == content,
            Err(err) if is_missing(err) => false,
            Err(err) => return Err(format!("read installed attn skill file {target}: {err}")),
        };
        if !installed {
            write(fs, &target, content, 0o644)
                .map_err(|err| format!("write attn skill file {target}: {err}"))?;
        }
        expected.insert(target);
    }
    expected.extend(folders(files, skill_dir));
    prune_orphaned_skill_files(fs, skill_dir, &expected)
}

fn prune_orphaned_skill_files(
    fs: &Fs,
    skill_dir: &str,
    expected: &BTreeSet<String>,
) -> Result<(), String> {
    walk_dir(fs, skill_dir, &mut |path, kind| match kind {
        Err(err) if is_missing(&err) => Ok(Walk::On),
        Err(err) => Err(err.to_string()),
        Ok(_) if expected.contains(path) => Ok(Walk::On),
        Ok(kind) if kind.is_dir() => match fs.remove_dir_all(path) {
            Ok(()) => Ok(Walk::PastDir),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(Walk::PastDir),
            Err(err) => Err(format!(
                "remove orphaned attn skill directory {path}: {}",
                PathError::new("unlinkat", path, err)
            )),
        },
        Ok(_) => match fs.remove_file(path) {
            Ok(()) => Ok(Walk::On),
            Err(err) => Err(format!(
                "remove orphaned attn skill file {path}: {}",
                PathError::new("remove", path, err)
            )),
        },
    })
}

/// A file of the attn skill, or nothing when it has none by this path.
pub fn skill_file(relative: &str) -> Option<&'static [u8]> {
    attn_skill_files().read(&clean(relative))
}

pub fn skill_reference_names() -> Vec<&'static str> {
    let files = attn_skill_files();
    let names = files.iter().filter_map(|(path, _)| {
        let name = path.strip_prefix("references/")?.strip_suffix(".md")?;
        (!name.contains('/')).then_some(name)
    });
    names.collect()
}

fn user_global_skill_sync_enabled() -> bool {
    matches!(&config::instance()[..], "" | "dev")
        || config::env("ATTN_AUTOMATION") == "1"
            && config::env(HARNESS_SKILL_SYNC_ENV) == "1"
            && !config::trimmed_env(toolhome::ENV_VAR).is_empty()
}

/// The folders it kept, because they hold files that attn did not install. None when this instance syncs no skills.
pub fn replace_retired_attn_skill_with_pointer(fs: &Fs) -> Result<Option<Vec<String>>, String> {
    if !user_global_skill_sync_enabled() {
        return Ok(None);
    }
    let home = toolhome::dir()
        .map_err(|err| format!("resolve home directory for the retired attn skill: {err}"))?;
    let pointer = skill_file("SKILL.md").ok_or("read the attn skill pointer: it is not bundled")?;
    let mut kept = Vec::new();
    for root in [".claude", ".agents"] {
        let skill_dir = join(&[&home, root, "skills", "attn"]);
        if !replace_skill_with_pointer_if_attn_installed_all_of_it(fs, &skill_dir, pointer)? {
            kept.push(skill_dir);
        }
    }
    Ok(Some(kept))
}

static RETIRED_ATTN_SKILL_BLOBS: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    let blobs = include_str!("../../../internal/attnskill/retired_attn_skill_blobs.txt");
    blobs.trim().split('\n').collect()
});

fn git_blob_id(content: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", content.len()));
    hash.update(content);
    hex(&hash.finalize())
}

fn hex(sum: &[u8]) -> String {
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What a folder holds of the retired skill.
#[derive(Default)]
struct Retired {
    files: Vec<String>,
    /// Below the folder of the skill.
    dirs: Vec<String>,
    pointer_in_place: bool,
}

/// None when the folder holds something that attn did not install.
fn retired_skill_in(fs: &Fs, skill_dir: &str, pointer: &[u8]) -> Result<Option<Retired>, String> {
    let skill_file = join(&[skill_dir, "SKILL.md"]);
    let mut retired = Retired::default();
    let mut attn_installed_all = true;
    walk_dir(fs, skill_dir, &mut |path, kind: Result<FileType, _>| {
        let kind = kind.map_err(|err| err.to_string())?;
        if kind.is_dir() {
            if path != skill_dir {
                retired.dirs.push(path.into());
            }
            return Ok(Walk::On);
        }
        if kind.is_file() {
            let content = read(fs, path)
                .map_err(|err| format!("read {path} to check whether attn installed it: {err}"))?;
            if path == skill_file && content == pointer {
                retired.pointer_in_place = true;
                return Ok(Walk::On);
            }
            let blob = format!("{} {}", git_blob_id(&content), rel(skill_dir, path)?);
            if RETIRED_ATTN_SKILL_BLOBS.contains(&blob[..]) {
                retired.files.push(path.into());
                return Ok(Walk::On);
            }
        }
        attn_installed_all = false;
        Ok(Walk::Stop)
    })
    .map_err(|err: String| {
        format!("check whether attn installed the skill at {skill_dir}: {err}")
    })?;
    Ok(attn_installed_all.then_some(retired))
}

fn replace_skill_with_pointer_if_attn_installed_all_of_it(
    fs: &Fs,
    skill_dir: &str,
    pointer: &[u8],
) -> Result<bool, String> {
    match fs.symlink_metadata(skill_dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(true),
        Ok(info) if info.is_dir() => {}
        _ => return Ok(false),
    }
    let Some(retired) = retired_skill_in(fs, skill_dir, pointer)? else {
        return Ok(false);
    };
    if retired.pointer_in_place && retired.files.is_empty() {
        return Ok(true);
    }
    pausepoint::at_blocking(RETIRED_SKILL_CHECKED);
    let skill_file = join(&[skill_dir, "SKILL.md"]);
    if !retired.pointer_in_place {
        write(fs, &skill_file, pointer, 0o644)
            .map_err(|err| format!("write the attn skill pointer to {skill_file}: {err}"))?;
    }
    for file in retired.files.iter().filter(|file| **file != skill_file) {
        remove(fs, file)
            .map_err(|err| format!("remove the retired attn skill file {file}: {err}"))?;
    }
    for folder in retired.dirs.iter().rev() {
        if let Err(err) = remove(fs, folder) {
            if fs.read_dir(folder).is_ok_and(|entries| !entries.is_empty()) {
                return Ok(false);
            }
            return Err(format!(
                "remove the retired attn skill directory {folder}: {err}"
            ));
        }
    }
    Ok(true)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sync {
    pub installed: Vec<String>,
    pub uncleaned: Vec<Uncleaned>,
    pub attempted: bool,
}

/// A skills folder that still holds skills which should be gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Uncleaned {
    pub dir: String,
    pub err: String,
}

/// The skills folders below a home, and why there may be more. Those it names are synced also when it failed.
pub type SkillsDirs = (Vec<String>, Result<(), String>);

enum Want {
    Unmanaged,
    Installed,
    Removed,
}

/// The first answer holds what was done also when the second is an error.
pub fn ensure_workflow_skills_installed(
    fs: &Fs,
    skills_dirs: impl FnOnce(&str) -> SkillsDirs,
    attn_stack: bool,
) -> (Sync, Result<(), String>) {
    sync_skills(fs, skills_dirs, |skill| {
        if !skill.leaf || attn_stack {
            Want::Installed
        } else {
            Want::Removed
        }
    })
}

pub fn install_workflow_skill(
    fs: &Fs,
    skills_dirs: impl FnOnce(&str) -> SkillsDirs,
) -> (Sync, Result<(), String>) {
    sync_skills(fs, skills_dirs, |skill| {
        if skill.leaf {
            Want::Unmanaged
        } else {
            Want::Installed
        }
    })
}

/// Turned off, it cleans the folders that are known and does not say that others are not.
pub fn sync_attn_stack(
    fs: &Fs,
    skills_dirs: impl FnOnce(&str) -> SkillsDirs,
    on: bool,
) -> (Sync, Result<(), String>) {
    let known = |home: &str| {
        let (dirs, resolved) = skills_dirs(home);
        (dirs, if on { resolved } else { Ok(()) })
    };
    sync_skills(fs, known, |skill| match (skill.leaf, on) {
        (false, _) => Want::Unmanaged,
        (true, true) => Want::Installed,
        (true, false) => Want::Removed,
    })
}

fn sync_skills(
    fs: &Fs,
    skills_dirs: impl FnOnce(&str) -> SkillsDirs,
    want: impl Fn(&BundledSkill) -> Want,
) -> (Sync, Result<(), String>) {
    let mut result = Sync::default();
    if !user_global_skill_sync_enabled() {
        return (result, Ok(()));
    }
    result.attempted = true;
    let home = match toolhome::dir() {
        Ok(home) => home,
        Err(err) => {
            let err = format!("resolve home directory for workflow skills: {err}");
            return (result, Err(err));
        }
    };
    let (dirs, resolved) = skills_dirs(&home);
    let skills = workflow_skills();
    let (mut installs, mut removals) = (BTreeMap::new(), BTreeMap::new());
    for folder in &dirs {
        for skill in &skills {
            let targets = match want(skill) {
                Want::Unmanaged => continue,
                Want::Installed => &mut installs,
                Want::Removed => &mut removals,
            };
            targets.insert(join(&[folder, skill.name]), skill);
        }
    }
    for (target, skill) in removals {
        let folder = dir(&target);
        if let Err(err) = remove_bundled_skill(fs, &skill.files, &target)
            && !result.uncleaned.iter().any(|left| left.dir == folder)
        {
            let err = os_error(&err.err);
            result.uncleaned.push(Uncleaned { dir: folder, err });
        }
    }
    result.installed = installs.keys().cloned().collect();
    for (target, skill) in installs {
        if let Err(err) = install_bundled_skill(fs, &skill.files, &target) {
            let err = format!("install {} at {target}: {err}", skill.name);
            return (result, Err(err));
        }
    }
    (result, resolved)
}

/// Removes the files that are as attn wrote them, and the folders that this leaves empty.
fn remove_bundled_skill(fs: &Fs, files: &Files, skill_dir: &str) -> Result<(), PathError> {
    for (path, bundled) in files.iter() {
        let target = join(&[skill_dir, path]);
        match read(fs, &target) {
            Ok(installed) if installed == bundled => remove(fs, &target)?,
            Ok(_) => {}
            Err(err) if is_missing(&err) || err.err.kind() == ErrorKind::NotADirectory => {}
            Err(err) => return Err(err),
        }
    }
    for folder in folders(files, skill_dir).iter().rev() {
        if fs.read_dir(folder).is_ok_and(|entries| entries.is_empty()) {
            remove(fs, folder)?;
        }
    }
    Ok(())
}
