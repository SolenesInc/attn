use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, json};
use serde::{Deserialize, Serialize};

use super::folder::{
    Contents, Executables, Files, is_folder, read_file, read_folder_within, remove_all,
    write_contents, write_file,
};
use super::manifest::{
    Error, MANIFEST_NAME, Manifest, Refusal, bad_toml, codes, is_missing, parsed, refused,
};
use super::problem::{Problem, bad_manifest, in_manifest, refused_for};
use super::store::{
    Check, Maker, State, Store, Taken, Version, has_scripts, not_found, read_dir_or_none,
    refuse_bad_name, running_hash,
};
use super::versions::History;
use crate::toml_read::Decoder;

/// Bounds the files of one pull or push, which cross to the caller's machine in one message
/// (protocol.MaxSocketFrameBytes, 8 MiB, carries 6 MiB as base64).
// Measured 2026-12-22: the largest module in use, messages, is 459,996 bytes in 39 files; Glance is
// 187,685 bytes and the largest built-in, sessions, 105,624.
pub const MAX_COPY_BYTES: u64 = 4 << 20;

/// The file a pull leaves beside the module's files. Its name starts with a dot, so it is no part of the module.
const PULL_RECORD: &str = ".attn-pull";

/// What a pull records: the module, and the hash of the files the module had then.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pulled {
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub module: String,
}

/// A module's files in a folder outside the store, on any machine. `pulled` is none for a folder no pull wrote, such as
/// a module kept in a repository.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copy {
    pub files: Files,
    pub executables: Executables,
    pub pulled: Option<Pulled>,
}

impl Copy {
    fn contents(&self) -> Contents {
        Contents {
            files: self.files.clone(),
            executables: self.executables.clone(),
        }
    }

    /// What the copy's folder records once the module holds the copy's files.
    pub fn record(&self, module: &str) -> Pulled {
        Pulled {
            module: module.to_owned(),
            hash: self.contents().hash(),
        }
    }

    /// The name module.toml gives the copy, checked before anything uses it as a path.
    pub fn module_name(&self) -> Result<String, Error> {
        let Some(content) = self.files.get(MANIFEST_NAME) else {
            let problems = in_manifest(vec!["the folder has none".into()]);
            return Err(bad_manifest(problems).into());
        };
        let refused = |failed| bad_manifest(vec![bad_toml(failed)]);
        let document = parsed(content).map_err(refused)?;
        let mut name = String::new();
        let mut decoder = Decoder::default();
        decoder
            .table_fields(&document.root, &["name"], &mut |decoder, _, data| {
                name = decoder.string(data)?;
                Ok(())
            })
            .map_err(refused)?;
        let name = name.trim().to_owned();
        refuse_bad_name(&name)?;
        Ok(name)
    }
}

pub(super) fn too_large(size: u64, limit: u64) -> Refusal {
    refused(
        codes::TOO_LARGE,
        format!(
            "the module's files hold {size} bytes, more than the {limit} a pull or a push carries; keep a large file that a program needs in the folder {{attn module files}} prints"
        ),
    )
}

/// Reads the module files in `dir`, and what a pull recorded there.
pub fn read_copy(fs: &Fs, dir: &str) -> Result<Copy, Error> {
    if !is_folder(fs, dir) {
        return Err(refused(codes::NOT_FOUND, format!("no folder is at {dir}")).into());
    }
    let read = read_folder_within(fs, dir, MAX_COPY_BYTES)?;
    let mut copy = Copy {
        files: read.files,
        executables: read.executables,
        pulled: None,
    };
    let record = match read_file(fs, &filepath::join(&[dir, PULL_RECORD])) {
        Err(err) if is_missing(&err) => return Ok(copy),
        Err(err) => Err(err.to_string()),
        Ok(record) => serde_json::from_slice(&record).map_err(|err| err.to_string()),
    };
    match record {
        Ok(pulled) => {
            copy.pulled = pulled;
            Ok(copy)
        }
        Err(err) => {
            let problem = Problem {
                file: PULL_RECORD.into(),
                line: 0,
                text: format!("attn cannot read what the pull recorded: {err}"),
            };
            Err(refused_for(codes::BAD_FOLDER, "", "; ", vec![problem]).into())
        }
    }
}

/// Writes module files into `dir`, which is new or empty, so it never writes over a folder someone changed.
pub fn write_copy(fs: &Fs, dir: &str, copy: &Copy, pulled: Option<&Pulled>) -> Result<(), Error> {
    if !read_dir_or_none(fs, dir)?.is_empty() {
        let message = format!("{dir} is not empty, so attn wrote nothing");
        return Err(refused(codes::EXISTS, message).into());
    }
    write_contents(fs, dir, &copy.contents())?;
    if let Some(pulled) = pulled {
        record_pull(fs, dir, pulled)?;
    }
    Ok(())
}

/// Records in `dir` the files the module has now.
pub fn record_pull(fs: &Fs, dir: &str, pulled: &Pulled) -> Result<(), Error> {
    let mut record = json(pulled).map_err(|err| Error::Other(err.to_string()))?;
    record.push('\n');
    let path = filepath::join(&[dir, PULL_RECORD]);
    Ok(write_file(fs, &path, record.as_bytes(), 0o644)?)
}

impl Store {
    /// A copy of the version of the module that runs.
    pub fn pull(&self, fs: &Fs, profile: &str, name: &str) -> Result<Copy, Error> {
        let state = self.state();
        state.access(name)?;
        let history = self.history(fs, profile, name)?;
        let running = history.running();
        if running == 0 && state.shipped(name).is_none() {
            return Err(not_found(name).into());
        }
        let now = self.version_contents(fs, &state, profile, name, &history, running)?;
        let size = now.files.values().map(|content| content.len() as u64).sum();
        if size > MAX_COPY_BYTES {
            return Err(too_large(size, MAX_COPY_BYTES).into());
        }
        let mut pulled = Copy {
            files: now.files,
            executables: now.executables,
            pulled: None,
        };
        pulled.pulled = Some(pulled.record(name));
        Ok(pulled)
    }

    /// Checks a copy's files and runs them as the module's version. A problem, or a module that changed since the copy
    /// was pulled, changes nothing. Files the same as an earlier version make that version run again. The turns of one
    /// module must not overlap.
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        copy: &Copy,
        by: Maker,
        check: Check<'_>,
        now: SystemTime,
    ) -> Result<Taken, Error> {
        if let Some(pulled) = &copy.pulled
            && pulled.module != name
        {
            let problem = format!(
                "name is \"{name}\", but this folder was pulled from {}: put the name back, or delete {PULL_RECORD} to push the folder as {name}",
                pulled.module
            );
            return Err(bad_manifest(in_manifest(vec![problem])).into());
        }
        let folder = copy.contents();
        let version = Version {
            number: 0,
            applied_at: now,
            made_by: by,
            hash: folder.hash(),
            files: None,
        };
        let ran_before = self.pushable(fs, profile, name, &version.hash, copy.pulled.as_ref())?;
        let manifest = self.parse_runnable(name, &copy.files)?;
        if !ran_before {
            self.check_scripts(fs, profile, name, &folder, &manifest, check)?;
        }
        self.may_run(fs, profile, &manifest)?;
        self.run_pushed(fs, profile, name, copy, version)
    }

    /// Checks the scripts of files that are no version's yet, in a staging folder of their own.
    fn check_scripts(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        folder: &Contents,
        manifest: &Manifest,
        check: Check<'_>,
    ) -> Result<(), Error> {
        if !has_scripts(&folder.files) {
            return Ok(());
        }
        let staging = filepath::join(&[
            self.root(),
            profile,
            ".versions",
            &format!(".staging-{name}"),
        ]);
        remove_all(fs, &staging)?;
        let problems = write_contents(fs, &staging, folder)
            .map_err(Error::from)
            .and_then(|()| check(&staging, manifest));
        let _ = remove_all(fs, &staging);
        let problems = problems?;
        if !problems.is_empty() {
            let intro = "a script failed its check, so the running version stays:\n";
            return Err(refused_for(codes::BAD_SCRIPT, intro, "\n", problems).into());
        }
        Ok(())
    }

    /// Refuses a stale copy, and says whether a version that ran holds the files that hash to `hash`.
    fn pushable(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        hash: &str,
        pulled: Option<&Pulled>,
    ) -> Result<bool, Error> {
        let state = self.state();
        state.access(name)?;
        let history = self.history(fs, profile, name)?;
        let ran_before = version_holding(&state, name, &history, hash).is_some();
        refuse_stale(&state, name, &history, hash, pulled)?;
        Ok(ran_before)
    }

    fn run_pushed(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        copy: &Copy,
        version: Version,
    ) -> Result<Taken, Error> {
        let state = self.state();
        if state.removed_profiles.contains(profile) {
            return Err(not_found(name).into());
        }
        let mut history = self.history(fs, profile, name)?;
        let pulled = copy.pulled.as_ref();
        refuse_stale(&state, name, &history, &version.hash, pulled)?;
        let folder = copy.contents();
        let hash = version.hash.clone();
        let mut made = false;
        let number = match version_holding(&state, name, &history, &hash) {
            Some(number) => number,
            None => {
                self.keep(fs, profile, name, &mut history, &folder, version)?;
                made = true;
                history.newest()
            }
        };
        let before = history.running();
        let ran = number != before;
        if ran {
            history.run(number);
        }
        if made || ran {
            self.write_history(fs, profile, name, &history)?;
        }
        let module = self.module(fs, &state, profile, name)?;
        Ok(Taken { module, ran, made })
    }
}

/// Refuses a copy pulled from files the module no longer has, unless the module already holds the copy's own, as
/// when the answer to a push was lost.
fn refuse_stale(
    state: &State,
    name: &str,
    history: &History,
    hash: &str,
    pulled: Option<&Pulled>,
) -> Result<(), Error> {
    let Some(pulled) = pulled else {
        return Ok(());
    };
    let now = running_hash(state, name, history);
    if now.is_empty() {
        return Err(not_found(name).into());
    }
    if now != pulled.hash && now != hash {
        let message = format!("{name} changed since this folder was pulled, so nothing was pushed");
        return Err(refused(codes::STALE_PULL, message).into());
    }
    Ok(())
}

fn version_holding(state: &State, name: &str, history: &History, hash: &str) -> Option<i64> {
    if state
        .shipped(name)
        .is_some_and(|shipped| shipped.hash == hash)
    {
        return Some(0);
    }
    history.holding(hash).map(|at| history.versions[at].number)
}
