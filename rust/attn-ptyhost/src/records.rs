//! JSON files that another process reads while they are replaced.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files::{self, Fs};
use attn_rt::gojson;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, filepath};
use serde::Serialize;
use serde::de::DeserializeOwned;

#[derive(Debug)]
pub enum ReadError {
    File(PathError),
    Json(String),
}

impl ReadError {
    pub fn is_missing(&self) -> bool {
        matches!(self, ReadError::File(why) if why.err.kind() == ErrorKind::NotFound)
    }

    pub(crate) fn within(self, what: &str) -> ReadError {
        match self {
            ReadError::Json(why) => ReadError::Json(format!("{what}: {why}")),
            file => file,
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::File(why) => why.fmt(to),
            ReadError::Json(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for ReadError {}

pub fn read<T: DeserializeOwned>(fs: &Fs, path: &str) -> Result<T, ReadError> {
    let failed = |what, err| ReadError::File(PathError::new(what, path, err));
    let mut from = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| failed("open", err))?;
    let mut data = Vec::new();
    from.read_to_end(&mut data)
        .map_err(|err| failed("read", err))?;
    gojson::parse(&data).map_err(|err| ReadError::Json(err.to_string()))
}

pub enum Step {
    Folder,
    Encode,
    Write,
    Publish,
}

pub fn write_atomic(fs: &Fs, path: &str, value: &impl Serialize) -> Result<(), (Step, String)> {
    filepath::mkdir_all(fs, &filepath::dir(path), 0o700)
        .map_err(|err| (Step::Folder, err.to_string()))?;
    let payload = golang::json_indent(value).map_err(|err| (Step::Encode, err.to_string()))?;
    let staged = format!("{path}.tmp");
    let failed = |what, err| (Step::Write, PathError::new(what, &staged, err).to_string());
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(0o600);
    let to = fs.open(&how, &staged).map_err(|err| failed("open", err))?;
    files::write_and_close(to, (payload + "\n").as_bytes())
        .map_err(|(call, err)| failed(call, err))?;
    fs.rename(&staged, path).map_err(|err| {
        let _ = fs.remove_file(&staged);
        let why = os_error(&err);
        (Step::Publish, format!("rename {staged} {path}: {why}"))
    })
}

/// The files of a folder whose names are wanted, in the order of their names.
pub fn files_in(fs: &Fs, dir: &str, wanted: fn(&str) -> bool) -> Vec<String> {
    let listed = fs.list(dir).unwrap_or_default();
    let mut names: Vec<String> = listed
        .iter()
        .filter_map(|path| path.file_name()?.to_str())
        .filter(|name| wanted(name))
        .map(str::to_string)
        .collect();
    names.sort();
    let paths = names.iter().map(|name| filepath::join(&[dir, name]));
    paths.collect()
}

/// `files_in` for that folder of every daemon that has one under the root.
pub fn files_of_daemons(
    fs: &Fs,
    root: &str,
    folder: &str,
    wanted: fn(&str) -> bool,
) -> Vec<String> {
    let daemons = files_in(fs, root, |_| true);
    let folders = daemons
        .iter()
        .map(|daemon| filepath::join(&[daemon, folder]));
    folders.flat_map(|dir| files_in(fs, &dir, wanted)).collect()
}

pub fn is_json(name: &str) -> bool {
    name.ends_with(".json")
}
