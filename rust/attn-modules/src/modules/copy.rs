use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, json};
use serde::{Deserialize, Serialize};

use super::folder::{
    Contents, Executables, Files, is_folder, read_file, read_folder, read_folder_within,
    write_file, write_folder,
};
use super::manifest::{
    Error, MANIFEST_NAME, Refusal, bad_toml, codes, is_missing, parsed, refused,
};
use super::problem::{Problem, bad_manifest, in_manifest, refused_for};
use super::store::{
    FoundFolder, Maker, State, Store, Version, not_found, read_dir_or_none, refuse_bad_name,
};
use super::take::{Check, Taken, parse_runnable};
use super::versions::{History, replaceable};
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

/// Writes a pulled module into `dir`, which is new or empty, so it never writes over a copy someone changed.
pub fn write_copy(fs: &Fs, dir: &str, copy: &Copy, pulled: &Pulled) -> Result<(), Error> {
    if !read_dir_or_none(fs, dir)?.is_empty() {
        let message = format!("{dir} is not empty, so attn wrote nothing");
        return Err(refused(codes::EXISTS, message).into());
    }
    write_folder(fs, dir, &Contents::default(), &copy.contents())?;
    record_pull(fs, dir, pulled)
}

/// Records in `dir` the files the module has now.
pub fn record_pull(fs: &Fs, dir: &str, pulled: &Pulled) -> Result<(), Error> {
    let mut record = json(pulled).map_err(|err| Error::Other(err.to_string()))?;
    record.push('\n');
    let path = filepath::join(&[dir, PULL_RECORD]);
    Ok(write_file(fs, &path, record.as_bytes(), 0o644)?)
}

impl Store {
    /// A copy of the module's folder, or of the version that runs when it has no folder.
    pub fn pull(&self, fs: &Fs, profile: &str, name: &str) -> Result<Copy, Error> {
        let state = self.state();
        state.access(name)?;
        let history = self.history(fs, profile, name)?;
        let now = self.present_files(fs, &state, profile, name, &history)?;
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

    fn present_files(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
        history: &History,
    ) -> Result<Contents, Error> {
        let folder = self.folder(profile, name);
        if is_folder(fs, &folder) {
            return read_folder(fs, &folder);
        }
        if history.running() == 0 && state.shipped(name).is_none() {
            return Err(not_found(name).into());
        }
        self.version_contents(fs, state, profile, name, history, history.running())
    }

    /// Makes the module's folder hold exactly the copy's files, and runs them. It checks them first: a problem, or a
    /// module that changed since the copy was pulled, changes nothing. Files the same as an earlier version make that
    /// version run again. The turns of one module must not overlap, as for take.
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
    ) -> (Taken, Result<(), Error>) {
        let mut taken = Taken::default();
        let result = self.pushed(fs, profile, name, copy, by, check, now, &mut taken);
        (taken, result)
    }

    #[allow(clippy::too_many_arguments)]
    fn pushed(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        copy: &Copy,
        by: Maker,
        check: Check<'_>,
        now: SystemTime,
        taken: &mut Taken,
    ) -> Result<(), Error> {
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
            not_run: false,
            hash: folder.hash(),
            files: None,
        };
        let ran_before = self.pushable(fs, profile, name, &version.hash, copy.pulled.as_ref())?;
        let manifest = parse_runnable(name, &copy.files)?;
        if !ran_before {
            self.check_scripts(fs, profile, name, &folder, &manifest, check)?;
        }
        let mut pushed = Ok(());
        self.switch_to(fs, profile, &manifest, &mut || {
            pushed = self.run_pushed(fs, profile, name, copy, version.clone(), now, taken);
            taken.ran
        })?;
        pushed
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
        let holding = version_holding(&state, name, &history, hash);
        let ran_before = holding.is_some_and(|number| {
            let version = history.version(number);
            !version.is_some_and(|version| version.not_run)
        });
        self.refuse_stale(fs, &state, profile, name, &history, hash, pulled)?;
        Ok(ran_before)
    }

    /// Refuses a copy pulled from files the module no longer has, unless the module already holds the copy's own, as
    /// when the answer to a push was lost.
    #[allow(clippy::too_many_arguments)]
    fn refuse_stale(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
        history: &History,
        hash: &str,
        pulled: Option<&Pulled>,
    ) -> Result<(), Error> {
        let Some(pulled) = pulled else {
            return Ok(());
        };
        let present = self.present_files(fs, state, profile, name, history)?;
        let now = present.hash();
        if now != pulled.hash && now != hash {
            let message =
                format!("{name} changed since this folder was pulled, so nothing was pushed");
            return Err(refused(codes::STALE_PULL, message).into());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn run_pushed(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        copy: &Copy,
        version: Version,
        now: SystemTime,
        taken: &mut Taken,
    ) -> Result<(), Error> {
        let state = self.state();
        if state.removed_profiles.contains(profile) {
            return Err(not_found(name).into());
        }
        let mut history = self.history(fs, profile, name)?;
        let pulled = copy.pulled.as_ref();
        self.refuse_stale(fs, &state, profile, name, &history, &version.hash, pulled)?;
        let folder = copy.contents();
        let present = replaceable(fs, &self.folder(profile, name), &folder)?;
        let (mut kept, mut made) = (0, false);
        if present.hash() != version.hash {
            let newest = history.newest();
            self.keep_held(fs, &state, profile, name, &mut history, &present, now)?;
            if history.newest() > newest {
                kept = history.newest();
            }
        }
        let hash = version.hash.clone();
        let number = match version_holding(&state, name, &history, &hash) {
            Some(number) => number,
            None => {
                self.keep(fs, profile, name, &mut history, &folder, version)?;
                made = true;
                history.newest()
            }
        };
        if number > 0
            && let Some(at) = history.holding(&hash)
        {
            history.versions[at].not_run = false;
        }
        let before = history.running();
        if number != before {
            history.run(number);
        }
        (taken.kept, taken.made) = (kept, made);
        let written = self.write_version(fs, &state, profile, name, &mut history, number, now);
        let after = self.history(fs, profile, name);
        taken.ran = after.is_ok_and(|after| after.running() != before);
        written?;
        let key = (profile.to_owned(), name.to_owned());
        let found = FoundFolder {
            hash,
            problems: Vec::new(),
        };
        let replaced = self.found.lock().insert(key, found);
        taken.problems_changed = replaced.is_some_and(|found| !found.problems.is_empty());
        taken.module = self.module(fs, &state, profile, name)?;
        Ok(())
    }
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
