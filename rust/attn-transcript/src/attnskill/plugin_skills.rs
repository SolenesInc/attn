use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{FileType, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;

use attn_foundation::toolhome;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{
    Walk, base, clean, dir, eval_symlinks, join, mkdir_all, rel, walk_dir,
};
use attn_rt::golang::json_indent;
use attn_rt::golang::text::{PathError, os_error};
use parking_lot::Mutex;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{SkillsDirs, hex, is_missing, read, remove, user_global_skill_sync_enabled, write};
use crate::gojson::{self, from_json, to_json};
use crate::prompts::workflow_skills;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginSkill {
    pub plugin: String,
    pub name: String,
    pub dir: String,
}

from_json! {
    #[derive(Serialize)]
    struct Ledger {
        version: i64,
        targets: BTreeMap<String, LedgerRow>,
    }

    #[derive(Clone, Serialize)]
    struct LedgerRow {
        plugin: String,
        skill: String,
        files: Hashes,
    }
}

to_json!(Ledger, LedgerRow);

/// The files of a skill by their path in it, with the hash of what attn wrote.
type Hashes = BTreeMap<String, String>;

/// Held through a whole sync, which reads the ledger, changes the folders and writes the ledger. Only threads that may
/// block take it.
static SYNCING: Mutex<()> = Mutex::new(());

/// False when this instance syncs no skills.
pub fn sync_plugin_skills(
    fs: &Fs,
    data_dir: &str,
    skills_dirs: impl FnOnce(&str) -> SkillsDirs,
    desired: &[PluginSkill],
) -> Result<bool, String> {
    if !user_global_skill_sync_enabled() {
        return Ok(false);
    }
    if data_dir.trim().is_empty() {
        return Err("sync plugin skills: missing data directory".into());
    }
    let home = toolhome::dir()
        .map_err(|err| format!("resolve home directory for plugin skills: {err}"))?;

    let _syncing = SYNCING.lock();
    let ledger_path = join(&[data_dir, "plugin-skills.json"]);
    let known = load_ledger(fs, &ledger_path)?;
    let existed = known.is_some();
    let mut ledger = known.unwrap_or_default();

    let (dirs, resolved) = skills_dirs(&home);
    let mut errors: Vec<String> = resolved.err().into_iter().collect();
    let wanted = wanted_targets(&dirs, desired);

    let unwanted = ledger
        .targets
        .keys()
        .filter(|target| !wanted.contains_key(*target));
    for target in unwanted.cloned().collect::<Vec<_>>() {
        match remove_owned_plugin_skill(fs, &target, &ledger.targets[&target].files) {
            Ok(()) => {
                ledger.targets.remove(&target);
            }
            Err(err) => errors.push(format!("remove plugin skill {target}: {err}")),
        }
    }
    for (target, skill) in wanted {
        let owned = ledger.targets.get(&target).map(|row| &row.files);
        match sync_one_plugin_skill(fs, &target, &skill.dir, owned) {
            Err(err) => errors.push(format!(
                "sync plugin skill {target} from {}: {err}",
                skill.plugin
            )),
            Ok(files) if files.is_empty() => {
                ledger.targets.remove(&target);
            }
            Ok(files) => {
                let row = LedgerRow {
                    plugin: skill.plugin.clone(),
                    skill: skill.name.clone(),
                    files,
                };
                ledger.targets.insert(target, row);
            }
        }
    }
    errors.extend(save_ledger(fs, &ledger_path, ledger, existed).err());
    if errors.is_empty() {
        Ok(true)
    } else {
        Err(errors.join("\n"))
    }
}

/// Where each skill goes. The first of two with one name wins, and none takes the name of a skill of attn's own.
fn wanted_targets<'a>(
    dirs: &[String],
    desired: &'a [PluginSkill],
) -> BTreeMap<String, &'a PluginSkill> {
    let mut reserved = HashSet::from(["attn"]);
    reserved.extend(workflow_skills().iter().map(|skill| skill.name));
    let mut wanted = BTreeMap::new();
    for folder in dirs {
        for skill in desired {
            let name = skill.name.trim();
            let is_name = !matches!(name, "" | "." | "..") && !name.contains(['/', '\\']);
            if is_name && !reserved.contains(name) {
                wanted.entry(join(&[&clean(folder), name])).or_insert(skill);
            }
        }
    }
    wanted
}

/// None when there is no ledger yet.
fn load_ledger(fs: &Fs, path: &str) -> Result<Option<Ledger>, String> {
    let data = match read(fs, path) {
        Ok(data) => data,
        Err(err) if is_missing(&err) => return Ok(None),
        Err(err) => return Err(format!("read plugin skill ledger {path}: {err}")),
    };
    let ledger: Option<Ledger> =
        gojson::parse(&data).map_err(|err| format!("parse plugin skill ledger {path}: {err}"))?;
    Ok(Some(ledger.unwrap_or_default()))
}

fn save_ledger(fs: &Fs, path: &str, mut ledger: Ledger, existed: bool) -> Result<(), String> {
    if ledger.targets.is_empty() {
        if existed {
            remove(fs, path)
                .map_err(|err| format!("remove empty plugin skill ledger {path}: {err}"))?;
        }
        return Ok(());
    }
    ledger.version = 1;
    let encoded =
        json_indent(&ledger).map_err(|err| format!("encode plugin skill ledger: {err}"))?;
    let folder = dir(path);
    mkdir_all(fs, &folder, 0o755)
        .map_err(|err| format!("create plugin skill ledger dir {folder}: {err}"))?;
    let (file, written) = fs
        .create_temp(&folder, ".plugin-skills-")
        .map_err(|err| format!("create plugin skill ledger temp file: {}", os_error(&err)))?;
    let replaced = files::write_and_close(file, format!("{encoded}\n").as_bytes())
        .map_err(|(call, err)| format!("{call} plugin skill ledger temp file: {}", os_error(&err)))
        .and_then(|()| {
            fs.rename(&written, path)
                .map_err(|err| format!("replace plugin skill ledger {path}: {}", os_error(&err)))
        });
    if replaced.is_err() {
        let _ = fs.remove_file(&written);
    }
    replaced
}

/// The files that attn now owns in the target: none when it leaves the folder to someone else.
fn sync_one_plugin_skill(
    fs: &Fs,
    target: &str,
    source_dir: &str,
    owned: Option<&Hashes>,
) -> Result<Hashes, String> {
    let source = read_plugin_skill_source(fs, source_dir)?;
    match lstat(fs, target)? {
        Some(info) if !info.is_dir() => return Ok(Hashes::new()),
        Some(_) if owned.is_none() && lstat(fs, &join(&[target, "SKILL.md"]))?.is_some() => {
            return Ok(Hashes::new());
        }
        _ => {}
    }
    mkdir_all(fs, target, 0o755)
        .map_err(|err| format!("create plugin skill directory {target}: {err}"))?;

    let nothing = Hashes::new();
    let owned = owned.unwrap_or(&nothing);
    let gone = owned.iter().filter(|(path, _)| !source.contains_key(*path));
    let emptied = remove_owned_files(fs, target, gone).map_err(|err| err.to_string())?;

    let mut next = Hashes::new();
    for (path, file) in source {
        let installed = join(&[target, &path]);
        match lstat(fs, &installed)? {
            None => {
                let folder = dir(&installed);
                mkdir_all(fs, &folder, 0o755)
                    .map_err(|err| format!("create skill dir {folder}: {err}"))?;
                write(fs, &installed, &file.content, file.mode())
                    .map_err(|err| format!("write skill file {installed}: {err}"))?;
            }
            Some(info) => {
                let Some(hash) = owned.get(&path).filter(|_| info.is_file()) else {
                    continue;
                };
                let current = read(fs, &installed)
                    .map_err(|err| format!("read installed skill file {installed}: {err}"))?;
                if sha256_hex(&current) != *hash {
                    continue;
                }
                if current != file.content {
                    write(fs, &installed, &file.content, 0o644)
                        .map_err(|err| format!("update skill file {installed}: {err}"))?;
                }
                mirror_execute_bits(fs, &installed, info.permissions().mode(), file.executable)
                    .map_err(|err| format!("set the mode of skill file {installed}: {err}"))?;
            }
        }
        next.insert(path, sha256_hex(&file.content));
    }
    prune_empty_dirs(fs, emptied);
    Ok(next)
}

fn lstat(fs: &Fs, path: &str) -> Result<Option<std::fs::Metadata>, String> {
    match fs.symlink_metadata(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(PathError::new("lstat", path, err).to_string()),
        Ok(info) => Ok(Some(info)),
    }
}

fn remove_owned_plugin_skill(fs: &Fs, target: &str, owned: &Hashes) -> Result<(), PathError> {
    let mut emptied = remove_owned_files(fs, target, owned.iter())?;
    emptied.insert(clean(target));
    prune_empty_dirs(fs, emptied);
    Ok(())
}

/// Removes the files that are as attn wrote them. The folders that held them may now be empty.
fn remove_owned_files<'a>(
    fs: &Fs,
    target: &str,
    files: impl Iterator<Item = (&'a String, &'a String)>,
) -> Result<BTreeSet<String>, PathError> {
    let mut folders = BTreeSet::new();
    for (path, hash) in files {
        let installed = join(&[target, path]);
        if remove_if_matching_hash(fs, &installed, hash)? {
            folders.extend(ancestor_dirs(target, &dir(&installed)));
        }
    }
    Ok(folders)
}

fn remove_if_matching_hash(fs: &Fs, path: &str, expected: &str) -> Result<bool, PathError> {
    match fs.symlink_metadata(path) {
        Ok(info) if info.is_file() => {}
        Ok(_) => return Ok(false),
        Err(err) if matches!(err.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(false);
        }
        Err(err) => return Err(PathError::new("lstat", path, err)),
    }
    let content = match read(fs, path) {
        Ok(content) => content,
        Err(err) if is_missing(&err) => return Ok(false),
        Err(err) => return Err(err),
    };
    if sha256_hex(&content) != expected {
        return Ok(false);
    }
    remove(fs, path)?;
    Ok(true)
}

/// The folder and those above it, up to the root. Nothing outside the root.
fn ancestor_dirs(root: &str, folder: &str) -> Vec<String> {
    let root = clean(root);
    let mut current = clean(folder);
    let mut dirs = Vec::new();
    while rel(&root, &current).is_ok_and(|rel| rel != ".." && !rel.starts_with("../")) {
        let above = dir(&current);
        dirs.push(current.clone());
        if current == root {
            break;
        }
        current = above;
    }
    dirs
}

fn prune_empty_dirs(fs: &Fs, dirs: BTreeSet<String>) {
    for folder in dirs.iter().rev() {
        if fs.read_dir(folder).is_ok_and(|left| left.is_empty()) {
            let _ = remove(fs, folder);
        }
    }
}

struct SkillFile {
    content: Vec<u8>,
    executable: bool,
}

impl SkillFile {
    fn mode(&self) -> u32 {
        if self.executable { 0o755 } else { 0o644 }
    }
}

/// Whoever may read the file may run it when the source can be run, and nobody may when it cannot.
fn mirror_execute_bits(
    fs: &Fs,
    path: &str,
    installed: u32,
    executable: bool,
) -> Result<(), PathError> {
    let installed = installed & 0o777;
    let mut mode = installed & !0o111;
    if executable {
        mode |= (mode & 0o444) >> 2;
    }
    if mode == installed {
        return Ok(());
    }
    fs.set_permissions(path, Permissions::from_mode(mode))
        .map_err(|err| PathError::new("chmod", path, err))
}

fn read_plugin_skill_source(fs: &Fs, folder: &str) -> Result<BTreeMap<String, SkillFile>, String> {
    let root = eval_symlinks(fs, folder)
        .map_err(|err| format!("resolve skill directory {folder}: {err}"))?;
    let mut files = BTreeMap::new();
    walk_dir(fs, &root, &mut |path, kind: Result<FileType, _>| {
        let kind = kind.map_err(|err| err.to_string())?;
        if path == root {
            return Ok(Walk::On);
        }
        if base(path).starts_with('.') {
            return Ok(if kind.is_dir() {
                Walk::PastDir
            } else {
                Walk::On
            });
        }
        if kind.is_symlink() {
            return Err(format!("skill directory {folder} contains symlink {path}"));
        }
        if kind.is_file() {
            let content = read(fs, path).map_err(|err| format!("read skill file {path}: {err}"))?;
            let info = fs.symlink_metadata(path).map_err(|err| {
                format!(
                    "stat skill file {path}: {}",
                    PathError::new("lstat", path, err)
                )
            })?;
            let executable = info.permissions().mode() & 0o111 != 0;
            files.insert(
                rel(&root, path)?,
                SkillFile {
                    content,
                    executable,
                },
            );
        }
        Ok(Walk::On)
    })?;
    if !files.contains_key("SKILL.md") {
        return Err(format!("skill directory {folder} is missing SKILL.md"));
    }
    Ok(files)
}

fn sha256_hex(content: &[u8]) -> String {
    hex(&Sha256::digest(content))
}
