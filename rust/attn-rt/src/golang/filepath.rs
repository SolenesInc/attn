//! Go's path/filepath for text paths on Unix.

use std::fs::FileType;
use std::io::{Error, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::text::PathError;
use crate::files::Fs;

pub fn clean(path: &str) -> String {
    let rooted = path.starts_with('/');
    let mut kept: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if kept.last().is_some_and(|last| *last != "..") => {
                kept.pop();
            }
            ".." if rooted => {}
            part => kept.push(part),
        }
    }
    match (rooted, kept.join("/")) {
        (true, kept) => format!("/{kept}"),
        (false, kept) if kept.is_empty() => ".".into(),
        (false, kept) => kept,
    }
}

pub fn join(parts: &[&str]) -> String {
    match parts.iter().position(|part| !part.is_empty()) {
        Some(first) => clean(&parts[first..].join("/")),
        None => String::new(),
    }
}

pub fn dir(path: &str) -> String {
    clean(&path[..path.rfind('/').map_or(0, |slash| slash + 1)])
}

pub fn base(path: &str) -> &str {
    if path.is_empty() {
        return ".";
    }
    let path = path.trim_end_matches('/');
    match path.rsplit('/').next() {
        None | Some("") => "/",
        Some(name) => name,
    }
}

/// From the last dot of the last part, with the dot.
pub fn ext(path: &str) -> &str {
    let name = path.rfind('/').map_or(0, |slash| slash + 1);
    path[name..]
        .rfind('.')
        .map_or("", |dot| &path[name + dot..])
}

pub fn is_abs(path: &str) -> bool {
    path.starts_with('/')
}

/// Go's os.Getwd: the name that the shell gave the folder, while it still is that folder.
pub fn working_dir() -> std::io::Result<String> {
    let place = |info: std::fs::Metadata| (info.dev(), info.ino());
    if let Some(named) = std::env::var_os("PWD").filter(|named| Path::new(named).is_absolute()) {
        #[expect(
            clippy::disallowed_methods,
            reason = "working_dir matches Go os.Getwd via std::fs::metadata"
        )]
        let pair = (std::fs::metadata(&named), std::fs::metadata("."));
        if let (Ok(there), Ok(here)) = pair
            && place(there) == place(here)
        {
            return Ok(named.to_string_lossy().into_owned());
        }
    }
    Ok(std::env::current_dir()?.to_string_lossy().into_owned())
}

pub fn abs(path: &str) -> std::io::Result<String> {
    if is_abs(path) {
        return Ok(clean(path));
    }
    Ok(join(&[&working_dir()?, path]))
}

pub fn rel(from: &str, to: &str) -> Result<String, String> {
    let refused = || format!("Rel: can't make {to} relative to {from}");
    let (base, target) = (clean(from), clean(to));
    if base == target {
        return Ok(".".into());
    }
    if is_abs(&base) != is_abs(&target) {
        return Err(refused());
    }
    let parts = |path: &str| -> Vec<String> {
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.map(str::to_string).collect()
    };
    let base = if base == "." { vec![] } else { parts(&base) };
    let target = parts(&target);
    let shared = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    if base.get(shared).is_some_and(|part| part == "..") {
        return Err(refused());
    }
    let mut way = vec![".."; base.len() - shared];
    way.extend(target[shared..].iter().map(String::as_str));
    Ok(clean(&way.join("/")))
}

/// Go's filepath.IsLocal: the path stays inside the folder that it is read from.
pub fn is_local(path: &str) -> bool {
    if path.is_empty() || is_abs(path) {
        return false;
    }
    let clean = clean(path);
    clean != ".." && !clean.starts_with("../")
}

pub fn split_list(list: &str) -> Vec<&str> {
    if list.is_empty() {
        return Vec::new();
    }
    list.split(':').collect()
}

/// The path with its links resolved and its letters as they are written, where realpath on a Mac answers with those on
/// the disk.
pub fn eval_symlinks(fs: &Fs, path: &str) -> Result<String, PathError> {
    let mut rest = path.to_string();
    let mut resolved = String::from(if is_abs(path) { "/" } else { "" });
    let mut links = 0;
    while let Some(start) = rest.find(|c| c != '/') {
        let end = rest[start..].find('/').map_or(rest.len(), |at| start + at);
        let part = rest[start..end].to_string();
        rest.drain(..end);
        match &part[..] {
            "." => continue,
            ".." => {
                let root = usize::from(is_abs(&resolved));
                match resolved[root..].rfind('/').map(|slash| root + slash) {
                    Some(slash) if &resolved[slash + 1..] != ".." => resolved.truncate(slash),
                    _ if resolved.len() > root => resolved.push_str("/.."),
                    _ => resolved.push_str(".."),
                }
                continue;
            }
            _ => {}
        }
        let above = resolved.len();
        if !resolved.is_empty() && !resolved.ends_with('/') {
            resolved.push('/');
        }
        resolved.push_str(&part);
        let info = fs
            .symlink_metadata(&resolved)
            .map_err(|err| PathError::new("lstat", &resolved, err))?;
        if !info.is_symlink() {
            if !info.is_dir() && !rest.is_empty() {
                return Err(Error::from_raw_os_error(libc::ENOTDIR).into());
            }
            continue;
        }
        links += 1;
        if links > 255 {
            return Err(Error::other("EvalSymlinks: too many links").into());
        }
        let link = fs
            .read_link(&resolved)
            .map_err(|err| PathError::new("readlink", &resolved, err))?;
        let link = link.to_string_lossy();
        if is_abs(&link) {
            resolved = "/".into();
        } else {
            resolved.truncate(above);
        }
        rest.insert_str(0, &link);
    }
    Ok(clean(&resolved))
}

/// Go's os.MkdirAll, whose error names the folder that could not be made.
pub fn mkdir_all(fs: &Fs, path: &str, mode: u32) -> Result<(), PathError> {
    let mut missing = Vec::new();
    let mut above = path;
    loop {
        match fs.metadata(above) {
            Ok(info) if info.is_dir() => break,
            Ok(_) => {
                let err = Error::from_raw_os_error(libc::ENOTDIR);
                return Err(PathError::new("mkdir", above, err));
            }
            Err(_) => missing.push(above),
        }
        match above.trim_end_matches('/').rfind('/') {
            Some(end) if end > 0 => above = &above[..end],
            _ => break,
        }
    }
    for path in missing.into_iter().rev() {
        match fs.create_dir(path, mode) {
            Err(err)
                if err.kind() == ErrorKind::AlreadyExists
                    && fs.symlink_metadata(path).is_ok_and(|info| info.is_dir()) => {}
            made => made.map_err(|err| PathError::new("mkdir", path, err))?,
        }
    }
    Ok(())
}

/// What the walk does after a visit.
pub enum Walk {
    On,
    PastDir,
    Stop,
}

/// Go's filepath.WalkDir: each folder before what it holds, by name, and no link followed. A folder that cannot be read
/// is visited a second time, with the error. PastDir is for the visit of a folder.
pub fn walk_dir<E>(
    fs: &Fs,
    root: &str,
    visit: &mut impl FnMut(&str, Result<FileType, PathError>) -> Result<Walk, E>,
) -> Result<(), E> {
    let kind = match fs.symlink_metadata(root) {
        Ok(info) => info.file_type(),
        Err(err) => return visit(root, Err(PathError::new("lstat", root, err))).map(|_| ()),
    };
    let mut ahead = vec![(root.to_string(), kind)];
    while let Some((path, kind)) = ahead.pop() {
        match visit(&path, Ok(kind))? {
            Walk::On if kind.is_dir() => {}
            Walk::Stop => return Ok(()),
            _ => continue,
        }
        let entries = fs.read_dir(&path).and_then(|entries| {
            let named = entries.into_iter().map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                Ok((join(&[&path, &name]), entry.file_type()?))
            });
            named.collect::<Result<Vec<_>, Error>>()
        });
        match entries {
            Ok(entries) => ahead.extend(entries.into_iter().rev()),
            Err(err) => {
                if let Walk::Stop = visit(&path, Err(PathError::new("open", &path, err)))? {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}
