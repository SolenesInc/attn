use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::PermissionsExt;
use std::sync::LazyLock;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{self, Walk};
use attn_rt::golang::text::{PathError, os_error};
use sha2::{Digest, Sha256};

use super::copy::too_large;
use super::manifest::{Error, codes};
use super::problem::{Problem, refused_for};
use super::store::{built_ins, shipped};

/// A module's files by their path in its folder.
pub type Files = BTreeMap<String, Vec<u8>>;

/// The files that may be executed.
pub type Executables = BTreeSet<String>;

/// Whether a path in a module's folder belongs to the module. A name that starts with a dot does not, .luaurc aside,
/// nor does a copy an editor leaves: notes~ or #notes#.
pub fn part_of_module(name: &str) -> bool {
    name.split('/').all(|part| {
        part == ".luaurc"
            || !(part.starts_with('.')
                || part.ends_with('~')
                || part.starts_with('#') && part.ends_with('#'))
    })
}

/// A path in a module's folder whose change is a change of the module, "." being the folder itself. None for one that is
/// no part of the module.
pub fn watched_path(name: &str) -> Option<&str> {
    (name == "." || part_of_module(name)).then_some(name)
}

/// A module's files with the ones that may be executed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Contents {
    pub(super) files: Files,
    pub(super) executables: Executables,
}

impl Contents {
    pub(super) fn hash(&self) -> String {
        let mut sum = Sha256::new();
        for (name, content) in &self.files {
            sum.update(format!(
                "{}:{name} {} {}:",
                name.len(),
                self.executables.contains(name),
                content.len()
            ));
            sum.update(content);
        }
        hex(&sum.finalize())
    }

    fn any_under(&self, folder: &str) -> bool {
        let under = format!("{folder}/");
        self.files.keys().any(|name| name.starts_with(&under))
    }
}

pub(super) fn hex(sum: &[u8]) -> String {
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) struct ShippedModule {
    pub(super) plugin: String,
    pub(super) contents: Contents,
    pub(super) hash: String,
}

pub(super) static SHIPPED_BUILT_INS: LazyLock<BTreeMap<&'static str, ShippedModule>> =
    LazyLock::new(|| {
        let module = |name: &'static str| {
            let contents = Contents {
                files: shipped(name).unwrap_or_default(),
                executables: Executables::new(),
            };
            let hash = contents.hash();
            let plugin = String::new();
            (
                name,
                ShippedModule {
                    plugin,
                    contents,
                    hash,
                },
            )
        };
        built_ins().into_iter().map(module).collect()
    });

pub(super) fn is_folder(fs: &Fs, path: &str) -> bool {
    fs.metadata(path).is_ok_and(|info| info.is_dir())
}

/// Reads every file of a module's folder, or refuses it with each file it cannot take.
pub(super) fn read_folder(fs: &Fs, dir: &str) -> Result<Contents, Error> {
    read_folder_within(fs, dir, u64::MAX)
}

/// The path of `at` from the folder it was found under.
pub(super) fn relative(dir: &str, at: &str) -> Result<String, Error> {
    filepath::rel(dir, at).map_err(Error::Other)
}

/// Refuses a folder whose files hold more than `limit` bytes, and reads none past it.
pub(super) fn read_folder_within(fs: &Fs, dir: &str, limit: u64) -> Result<Contents, Error> {
    let mut read = Contents::default();
    let mut size = 0_u64;
    let mut problems = Vec::new();
    filepath::walk_dir(fs, dir, &mut |at, entry| {
        let name = relative(dir, at)?;
        let part = at == dir || part_of_module(&name);
        let mut unreadable = |err: PathError| {
            let missing = err.err.kind() == ErrorKind::NotFound;
            let why = match missing {
                true => "its name is not UTF-8".into(),
                false => os_error(&err.err),
            };
            if !missing || name.contains(char::REPLACEMENT_CHARACTER) {
                problems.push(Problem {
                    file: name.clone(),
                    line: 0,
                    text: format!("attn cannot read it: {why}"),
                });
            }
            Ok::<Walk, Error>(Walk::On)
        };
        let kind = match entry {
            Ok(kind) => kind,
            Err(err) if at == dir => return Err(err.into()),
            Err(err) => return unreadable(err),
        };
        if !part {
            return Ok(match kind.is_dir() {
                true => Walk::PastDir,
                false => Walk::On,
            });
        }
        if kind.is_dir() {
            return Ok(Walk::On);
        }
        if !kind.is_file() {
            problems.push(Problem {
                file: name,
                line: 0,
                text: "it is not a regular file: a module's folder holds files and folders only"
                    .into(),
            });
            return Ok(Walk::On);
        }
        let info = match fs.symlink_metadata(at) {
            Ok(info) => info,
            Err(err) => return unreadable(PathError::new("lstat", at, err)),
        };
        size = size.saturating_add(info.len());
        if size > limit {
            return Ok(Walk::On);
        }
        let content = match fs.read(at) {
            Ok(content) => content,
            Err(err) => return unreadable(PathError::new("open", at, err)),
        };
        if info.permissions().mode() & 0o111 != 0 {
            read.executables.insert(name.clone());
        }
        read.files.insert(name, content);
        Ok(Walk::On)
    })?;
    if !problems.is_empty() {
        return Err(refused_for(codes::BAD_FOLDER, "", "; ", problems).into());
    }
    if size > limit {
        return Err(too_large(size, limit).into());
    }
    Ok(read)
}

/// Go's os.Remove, which takes a file or an empty folder.
pub(super) fn remove(fs: &Fs, path: &str) -> Result<(), PathError> {
    let Err(err) = fs.remove_file(path) else {
        return Ok(());
    };
    match fs.remove_dir(path) {
        Ok(()) => Ok(()),
        Err(no_dir) if no_dir.kind() == ErrorKind::NotADirectory => {
            Err(PathError::new("remove", path, err))
        }
        Err(kept) => Err(PathError::new("remove", path, kept)),
    }
}

/// Go's os.RemoveAll, which is content when there is nothing to remove.
pub(super) fn remove_all(fs: &Fs, path: &str) -> Result<(), PathError> {
    let is_dir = match fs.symlink_metadata(path) {
        Ok(info) => info.is_dir(),
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(PathError::new("lstat", path, err)),
    };
    let removed = match is_dir {
        true => fs.remove_dir_all(path),
        false => fs.remove_file(path),
    };
    match removed {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(PathError::new("unlinkat", path, err)),
        _ => Ok(()),
    }
}

/// Go's os.WriteFile, whose mode applies to a file that it creates.
pub(super) fn write_file(fs: &Fs, path: &str, content: &[u8], mode: u32) -> Result<(), PathError> {
    fs.write(path, content, mode)
        .map_err(|err| PathError::new("open", path, err))
}

pub(super) fn read_file(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    let mut how = std::fs::OpenOptions::new();
    let mut opened = fs
        .open(how.read(true), path)
        .map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    match opened.read_to_end(&mut content) {
        Ok(_) => Ok(content),
        Err(err) => Err(PathError::new("read", path, err)),
    }
}

pub(super) fn set_mode(fs: &Fs, path: &str, mode: u32) -> Result<(), PathError> {
    fs.set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|err| PathError::new("chmod", path, err))
}

/// Makes a folder that holds the module files `held` hold the files `with` instead. It leaves what is no part of the
/// module, and removes a subfolder it empties.
pub(super) fn write_folder(
    fs: &Fs,
    dir: &str,
    held: &Contents,
    with: &Contents,
) -> Result<(), PathError> {
    filepath::mkdir_all(fs, dir, 0o755)?;
    let dir = filepath::clean(dir);
    for name in held.files.keys() {
        if with.files.contains_key(name) {
            continue;
        }
        let gone = filepath::join(&[&dir, name]);
        match remove(fs, &gone) {
            Err(err) if err.err.kind() != ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        let mut parent = filepath::dir(&gone);
        while parent != dir && remove(fs, &parent).is_ok() {
            parent = filepath::dir(&parent);
        }
    }
    for (name, content) in &with.files {
        let target = filepath::join(&[&dir, name]);
        let executable = with.executables.contains(name);
        let mode = if executable { 0o755 } else { 0o644 };
        if held.files.get(name) != Some(content) {
            filepath::mkdir_all(fs, &filepath::dir(&target), 0o755)?;
            match remove(fs, &target) {
                Err(err) if err.err.kind() != ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            write_file(fs, &target, content, mode)?;
        } else if held.executables.contains(name) != executable {
            set_mode(fs, &target, mode)?;
        }
    }
    Ok(())
}

/// What stays in the folders a write replaces with files: what is no part of the module, and empty folders.
pub(super) fn left_in_folders(
    fs: &Fs,
    dir: &str,
    held: &Contents,
    with: &Contents,
) -> Result<Vec<String>, Error> {
    let mut left = Vec::new();
    for name in with.files.keys() {
        let target = filepath::join(&[dir, name]);
        if !is_folder(fs, &target) {
            continue;
        }
        filepath::walk_dir(fs, &target, &mut |at, entry| {
            let kind = entry?;
            if at == target {
                return Ok::<Walk, Error>(Walk::On);
            }
            let found = relative(dir, at)?;
            if held.files.contains_key(&found)
                || kind.is_dir() && part_of_module(&found) && held.any_under(&found)
            {
                return Ok(Walk::On);
            }
            left.push(found);
            Ok(match kind.is_dir() {
                true => Walk::PastDir,
                false => Walk::On,
            })
        })?;
    }
    Ok(left)
}

/// Whether a folder holds something that is no part of a module, at any depth.
pub(super) fn holds_others(fs: &Fs, dir: &str) -> bool {
    let dir = filepath::clean(dir);
    let mut found = false;
    let _ = filepath::walk_dir(fs, &dir, &mut |at, entry| {
        if entry.is_ok() && at != dir && !part_of_module(filepath::base(at)) {
            found = true;
            return Ok::<Walk, ()>(Walk::Stop);
        }
        Ok(Walk::On)
    });
    found
}
