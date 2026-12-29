use std::collections::BTreeMap;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, json_indent, zero_if_null};
use serde::{Deserialize, Serialize};

use super::folder::read_file;
use super::manifest::is_missing;
use super::manifest::{Error, Program};
use super::store::{Source, Store, known_name};

/// A program as it was started.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    #[serde(default, deserialize_with = "zero_if_null")]
    pub hash: String,
}

impl Source {
    pub fn start_of(&self, program: &Program) -> Start {
        Start {
            hash: self.program_hash(program),
        }
    }

    pub fn keeps(&self, program: &Program, start: &Start) -> bool {
        start.hash == self.program_hash(program)
    }
}

impl Store {
    fn starts_file(&self, profile: &str, name: &str) -> String {
        filepath::join(&[self.root(), profile, ".programs", &format!("{name}.json")])
    }

    pub(super) fn starts_file_path(&self, profile: &str, name: &str) -> String {
        self.starts_file(profile, name)
    }

    /// Each started program, as it was started. It runs while the running version keeps that start.
    pub fn starts(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
    ) -> Result<BTreeMap<String, Start>, Error> {
        let _state = self.state();
        self.starts_in_file(fs, profile, name)
    }

    fn starts_in_file(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
    ) -> Result<BTreeMap<String, Start>, Error> {
        let content = match read_file(fs, &self.starts_file(profile, name)) {
            Ok(content) => content,
            Err(err) if is_missing(&err) => return Ok(BTreeMap::new()),
            Err(err) => return Err(err.into()),
        };
        let read: Option<BTreeMap<String, Start>> =
            serde_json::from_slice(&content).map_err(|err| Error::Other(err.to_string()))?;
        Ok(read.unwrap_or_default())
    }

    fn write_starts(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        starts: &BTreeMap<String, Start>,
    ) -> Result<(), Error> {
        let content = json_indent(starts).map_err(|err| Error::Other(err.to_string()))?;
        write_whole(fs, &self.starts_file(profile, name), content.as_bytes())
    }

    /// Records the start of a program, or with no start, its stop.
    pub fn set_start(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        program: &str,
        start: Option<Start>,
    ) -> Result<(), Error> {
        known_name(name)?;
        let _state = self.state();
        let mut starts = self.starts_in_file(fs, profile, name)?;
        match start {
            None => {
                starts.remove(program);
            }
            Some(start) => {
                starts.insert(program.to_owned(), start);
            }
        }
        self.write_starts(fs, profile, name, &starts)
    }
}

pub(super) fn write_whole(fs: &Fs, path: &str, content: &[u8]) -> Result<(), Error> {
    replace_file(fs, path, content, false)
}

/// `write_whole` for a file that a power cut must not leave empty.
pub(super) fn write_durably(fs: &Fs, path: &str, content: &[u8]) -> Result<(), Error> {
    replace_file(fs, path, content, true)
}

fn replace_file(fs: &Fs, path: &str, content: &[u8], durably: bool) -> Result<(), Error> {
    let staged = stage_file(fs, path, content, durably)?;
    let renamed = put_in_place(fs, &staged, path);
    if renamed.is_err() {
        let _ = fs.remove_file(&staged);
    }
    Ok(renamed?)
}

pub(super) fn put_in_place(fs: &Fs, staged: &str, path: &str) -> Result<(), PathError> {
    fs.rename(staged, path)
        .map_err(|err| PathError::new("rename", &format!("{staged} {path}"), err))
}

/// Writes the content beside the path, for a rename to put in its place.
pub(super) fn stage_file(
    fs: &Fs,
    path: &str,
    content: &[u8],
    durably: bool,
) -> Result<String, PathError> {
    use std::io::Write as _;

    let folder = filepath::dir(path);
    filepath::mkdir_all(fs, &folder, 0o700)?;
    let prefix = format!(".{}.", filepath::base(path));
    let (mut file, staged) = fs
        .create_temp(&folder, &prefix)
        .map_err(|err| PathError::new("open", &filepath::join(&[&folder, &prefix]), err))?;
    let staged = staged.to_string_lossy().into_owned();
    let written = file
        .write_all(content)
        .map_err(|err| PathError::new("write", &staged, err))
        .and_then(|()| match durably {
            true => file
                .sync_all()
                .map_err(|err| PathError::new("sync", &staged, err)),
            false => Ok(()),
        });
    let closed = files::close(file).map_err(|err| PathError::new("close", &staged, err));
    match written.and(closed) {
        Ok(()) => Ok(staged),
        Err(err) => {
            let _ = fs.remove_file(&staged);
            Err(err)
        }
    }
}
