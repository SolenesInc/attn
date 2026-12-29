use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, json};
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::folder::{
    Contents, hex, holds_others, is_folder, left_in_folders, read_file, read_folder, remove_all,
    write_folder,
};
use super::manifest::{Error, Manifest, Refusal, codes, is_missing, parse_manifest, refused};
use super::problem::refused_for;
use super::programs::write_durably;
use super::store::{
    Maker, MakerKind, State, Store, StoredFile, Version, not_found, read_dir_or_none,
};
use super::take::{Check, Taken};

/// A module's versions.json. `ran` is the order in which versions ran, newest last, 0 being the shipped module, which
/// also runs before the first of them. `shipped` is the hash of the shipped files last written into the module's folder:
/// while the folder still has it, the folder follows what ships. `writing` is the version whose files attn is writing
/// into the folder.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct History {
    /// Written as null until a version has run, and as [] once each was undone, as Go's nil and empty slice.
    #[serde(default)]
    ran: Option<Vec<i64>>,
    #[serde(
        default,
        deserialize_with = "attn_rt::golang::zero_if_null",
        serialize_with = "null_if_empty"
    )]
    pub(super) versions: Vec<Version>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) shipped: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) writing: Option<i64>,
}

fn null_if_empty<T: Serialize, S: Serializer>(items: &Vec<T>, to: S) -> Result<S::Ok, S::Error> {
    (!items.is_empty()).then_some(items).serialize(to)
}

impl History {
    fn ran(&self) -> &[i64] {
        self.ran.as_deref().unwrap_or_default()
    }

    pub(super) fn running(&self) -> i64 {
        self.ran().last().copied().unwrap_or_default()
    }

    fn ran_before(&self) -> i64 {
        let before = self.ran().len().checked_sub(2);
        before.map_or(0, |at| self.ran()[at])
    }

    pub(super) fn run(&mut self, number: i64) {
        self.ran.get_or_insert_default().push(number);
    }

    pub(super) fn version(&self, number: i64) -> Option<&Version> {
        self.versions
            .iter()
            .find(|version| version.number == number)
    }

    pub(super) fn holding(&self, hash: &str) -> Option<usize> {
        self.versions
            .iter()
            .position(|version| version.hash == hash)
    }

    pub(super) fn newest(&self) -> i64 {
        let numbers = self.versions.iter().map(|version| version.number);
        numbers.fold(0, i64::max)
    }

    pub(super) fn stored_bytes(&self) -> i64 {
        let files = self
            .versions
            .iter()
            .flat_map(|version| version.files.iter().flatten());
        let counted: BTreeMap<&str, i64> = files
            .map(|(_, file)| (file.hash.as_str(), file.size))
            .collect();
        counted.values().sum()
    }
}

fn no_version(name: &str, number: i64) -> Refusal {
    refused(codes::NOT_FOUND, format!("{name} has no version {number}"))
}

/// What an undo asks to have written into the folder.
struct Written {
    number: i64,
    not_run: bool,
    made_by: Maker,
}

impl Written {
    fn of(version: Option<&Version>) -> Written {
        match version {
            Some(version) => Written {
                number: version.number,
                not_run: version.not_run,
                made_by: version.made_by.clone(),
            },
            None => Written {
                number: 0,
                not_run: false,
                made_by: Maker::default(),
            },
        }
    }
}

impl Store {
    pub(super) fn history(&self, fs: &Fs, profile: &str, name: &str) -> Result<History, Error> {
        let file = filepath::join(&[&self.versions_folder(profile, name), "versions.json"]);
        let content = match read_file(fs, &file) {
            Ok(content) => content,
            Err(err) if is_missing(&err) => return Ok(History::default()),
            Err(err) => return Err(err.into()),
        };
        let history: History = parse_history(name, &content)?;
        if history
            .versions
            .iter()
            .any(|version| version.files.is_none())
        {
            return self.read_folders_layout(fs, profile, name, &content);
        }
        Ok(history)
    }

    pub(super) fn write_history(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        history: &History,
    ) -> Result<(), Error> {
        let content = json(history).map_err(|err| Error::Other(err.to_string()))?;
        let file = filepath::join(&[&self.versions_folder(profile, name), "versions.json"]);
        write_durably(fs, &file, content.as_bytes())
    }

    /// Reads the history of a home that kept each version whole in a numbered folder. The one that runs becomes version
    /// 1, and the others go. When it cannot be read, all of them stay.
    fn read_folders_layout(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        content: &[u8],
    ) -> Result<History, Error> {
        #[derive(Deserialize)]
        struct Old {
            #[serde(default)]
            running: i64,
            #[serde(default, deserialize_with = "attn_rt::golang::zero_if_null")]
            versions: Vec<Version>,
            #[serde(default)]
            shipped: String,
        }
        let old: Old = parse_history(name, content)?;
        let mut history = History {
            shipped: old.shipped,
            ..History::default()
        };
        for version in old.versions {
            if version.number != old.running {
                continue;
            }
            let number = version.number;
            let folder =
                filepath::join(&[&self.versions_folder(profile, name), &number.to_string()]);
            if fs
                .symlink_metadata(&folder)
                .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
            {
                break;
            }
            let held = read_folder(fs, &folder).map_err(|err| {
                Error::Other(format!(
                    "version {number} of {name}, the one that runs, cannot be read from {folder}, so attn leaves its versions as they are: {err}"
                ))
            })?;
            self.keep(fs, profile, name, &mut history, &held, version)?;
            history.ran = Some(vec![history.newest()]);
        }
        self.write_history(fs, profile, name, &history)?;
        Ok(history)
    }

    /// Removes what a home that kept each version whole left beside the history: the numbered folders, and the folders
    /// it swapped, unless one still holds something of the person's.
    fn remove_old_layout(&self, fs: &Fs, profile: &str, name: &str) -> Result<(), Error> {
        let versions = self.versions_folder(profile, name);
        let mut old = Vec::new();
        for entry in read_dir_or_none(fs, &versions)? {
            let held = entry.file_name().to_string_lossy().into_owned();
            if held.parse::<i64>().is_ok() && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                old.push(filepath::join(&[&versions, &held]));
            }
        }
        for prefix in [".next-", ".last-"] {
            let swapped = filepath::join(&[
                self.root(),
                profile,
                ".versions",
                &format!("{prefix}{name}"),
            ]);
            if !holds_others(fs, &swapped) {
                old.push(swapped);
            }
        }
        for folder in old {
            remove_all(fs, &folder)?;
        }
        Ok(())
    }

    fn stored_file(&self, profile: &str, name: &str, hash: &str) -> String {
        filepath::join(&[&self.versions_folder(profile, name), "files", hash])
    }

    /// Stores the files of a new version, each once, and adds the version to the history.
    pub(super) fn keep(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        history: &mut History,
        files: &Contents,
        mut version: Version,
    ) -> Result<(), Error> {
        version.number = history.newest() + 1;
        version.hash = files.hash();
        let mut kept = BTreeMap::new();
        for (file, content) in &files.files {
            let hash = hex(&Sha256::digest(content));
            let size = i64::try_from(content.len()).unwrap_or(i64::MAX);
            let executable = files.executables.contains(file);
            let stored = self.stored_file(profile, name, &hash);
            kept.insert(
                file.clone(),
                StoredFile {
                    hash,
                    size,
                    executable,
                },
            );
            let held = fs.metadata(&stored);
            if held.is_ok_and(|info| info.len() == content.len() as u64) {
                continue;
            }
            write_durably(fs, &stored, content)?;
        }
        version.files = Some(kept);
        history.versions.push(version);
        Ok(())
    }

    /// A copy the caller owns, so a source it goes into never changes under a reader.
    pub(super) fn version_contents(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
        history: &History,
        number: i64,
    ) -> Result<Contents, Error> {
        if number == 0 {
            let shipped = state.shipped(name).ok_or_else(|| not_found(name))?;
            return Ok(shipped.contents.clone());
        }
        let version = history
            .version(number)
            .ok_or_else(|| no_version(name, number))?;
        let mut held = Contents::default();
        for (file, stored) in version.files.iter().flatten() {
            let content =
                read_file(fs, &self.stored_file(profile, name, &stored.hash)).map_err(|err| {
                    Error::Other(format!("version {number} of {name}: {file}: {err}"))
                })?;
            held.files.insert(file.clone(), content);
            if stored.executable {
                held.executables.insert(file.clone());
            }
        }
        Ok(held)
    }

    /// Makes the module's folder hold exactly a version's files, and saves the history. It first keeps the files the
    /// folder holds, when no version has them. The history says what is being written until it is done, so a home that
    /// stops halfway finishes it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_version(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
        history: &mut History,
        number: i64,
        now: SystemTime,
    ) -> Result<(), Error> {
        let version = self.version_contents(fs, state, profile, name, history, number)?;
        let folder = self.folder(profile, name);
        let held = replaceable(fs, &folder, &version)?;
        self.keep_held(fs, state, profile, name, history, &held, now)?;
        history.writing = Some(number);
        self.write_history(fs, profile, name, history)?;
        write_folder(fs, &folder, &held, &version)?;
        history.writing = None;
        if number == 0 {
            history.shipped = version.hash();
        }
        self.write_history(fs, profile, name, history)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_held(
        &self,
        fs: &Fs,
        state: &State,
        profile: &str,
        name: &str,
        history: &mut History,
        held: &Contents,
        now: SystemTime,
    ) -> Result<(), Error> {
        let hash = held.hash();
        let shipped = state.shipped(name);
        if held.files.is_empty()
            || shipped.is_some_and(|shipped| hash == shipped.hash)
            || hash == history.shipped
            || history.holding(&hash).is_some()
        {
            return Ok(());
        }
        let version = Version {
            number: 0,
            applied_at: now,
            made_by: Maker {
                kind: MakerKind::Folder,
                session: String::new(),
            },
            not_run: true,
            hash,
            files: None,
        };
        self.keep(fs, profile, name, history, held, version)
    }

    /// Writes the version again that a home was writing into the folder when it stopped.
    pub(super) fn finish_writing(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        now: SystemTime,
    ) -> Result<(), Error> {
        let state = self.state();
        let mut history = self.history(fs, profile, name)?;
        match history.writing {
            Some(number) => {
                self.write_version(fs, &state, profile, name, &mut history, number, now)
            }
            None => Ok(()),
        }
    }

    /// Gives a built-in module its folder in the profile, and brings a folder that still holds the shipped files it was
    /// written with to the ones shipped now. A folder changed since is the person's, and stays. It finishes what a home
    /// that stopped left half done in any module.
    pub fn set_up(&self, fs: &Fs, profile: &str, name: &str, now: SystemTime) -> Result<(), Error> {
        self.finish_writing(fs, profile, name, now)?;
        let state = self.state();
        if state.removed_profiles.contains(profile) {
            return Ok(());
        }
        let mut history = self.history(fs, profile, name)?;
        self.remove_old_layout(fs, profile, name)?;
        let Some(shipped) = state.shipped(name) else {
            return Ok(());
        };
        let folder = self.folder(profile, name);
        if !is_folder(fs, &folder) {
            if !state.is_built_in(name) {
                return Ok(());
            }
            let number = history.running();
            return self.write_version(fs, &state, profile, name, &mut history, number, now);
        }
        if history.shipped.is_empty() || history.shipped == shipped.hash {
            return Ok(());
        }
        match read_folder(fs, &folder) {
            Ok(held) if held.hash() == history.shipped => {
                self.write_version(fs, &state, profile, name, &mut history, 0, now)
            }
            _ => Ok(()),
        }
    }

    /// Makes the version that ran before the running one run again, or version `to`, 0 being the shipped module, and
    /// writes its files into the module's folder. A version that has not run is taken from the folder as a save is: a
    /// problem in it leaves the running version, and undo does not refuse.
    #[allow(clippy::too_many_arguments)]
    pub fn undo(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        to: Option<i64>,
        check: Check<'_>,
        now: SystemTime,
    ) -> (Taken, Result<(), Error>) {
        match self.undo_runs(fs, profile, name, to) {
            Ok(Some(manifest)) => {
                if let Err(err) = self.may_run(fs, profile, &manifest) {
                    return (Taken::default(), Err(err));
                }
            }
            Ok(None) => {}
            Err(err) => return (Taken::default(), Err(err)),
        }
        let (taken, written, result) = match self.write_back(fs, profile, name, to, now) {
            Ok(written) => written,
            Err(err) => return (Taken::default(), Err(err)),
        };
        if result.is_err() || !written.not_run {
            return (taken, result);
        }
        let kept = taken.kept;
        let (mut taken, result) = self.take(fs, profile, name, written.made_by, check, now);
        taken.kept = kept;
        match result {
            Ok(()) => (taken, Ok(())),
            Err(Error::Canceled) => (taken, Err(Error::Canceled)),
            Err(_) => match self.get(fs, profile, name) {
                Ok(module) => {
                    taken.module = module;
                    (taken, Ok(()))
                }
                Err(err) => (taken, Err(err)),
            },
        }
    }

    /// The manifest of the version an undo runs at once, when it runs one that reads.
    fn undo_runs(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        to: Option<i64>,
    ) -> Result<Option<Manifest>, Error> {
        let state = self.state();
        let Ok(mut history) = self.history(fs, profile, name) else {
            return Ok(None);
        };
        let Ok(written) = undone(&state, name, &mut history, to) else {
            return Ok(None);
        };
        if written.not_run {
            return Ok(None);
        }
        let Ok(held) = self.version_contents(fs, &state, profile, name, &history, written.number)
        else {
            return Ok(None);
        };
        let Ok(manifest) = parse_manifest(name, &held.files) else {
            return Ok(None);
        };
        manifest.check_api(self.supported_api())?;
        Ok(Some(manifest))
    }

    fn write_back(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        to: Option<i64>,
        now: SystemTime,
    ) -> Result<(Taken, Written, Result<(), Error>), Error> {
        let state = self.state();
        state.access(name)?;
        let module = self.module(fs, &state, profile, name)?;
        let mut history = self.history(fs, profile, name)?;
        let written = undone(&state, name, &mut history, to)?;
        let newest = history.newest();
        let plugins_own =
            !module.plugin.is_empty() && module.folder.is_empty() && module.running == 0;
        let mut result = Ok(());
        if !plugins_own || written.number != 0 {
            result =
                self.write_version(fs, &state, profile, name, &mut history, written.number, now);
        }
        let after = self.history(fs, profile, name);
        let mut taken = Taken {
            ran: after.is_ok_and(|after| after.running() != module.running),
            ..Taken::default()
        };
        if result.is_err() {
            return Ok((taken, written, result));
        }
        if history.newest() > newest {
            taken.kept = history.newest();
        }
        let key = (profile.to_owned(), name.to_owned());
        if !written.not_run {
            let found = self.found.lock().remove(&key);
            taken.problems_changed = found.is_some_and(|found| !found.problems.is_empty());
        }
        match self.module(fs, &state, profile, name) {
            Ok(module) => taken.module = module,
            Err(err) => result = Err(err),
        }
        Ok((taken, written, result))
    }
}

fn parse_history<'de, T: Deserialize<'de>>(name: &str, content: &'de [u8]) -> Result<T, Error> {
    serde_json::from_slice(content)
        .map_err(|err| Error::Other(format!("module {name}: versions.json: {err}")))
}

/// The module files a folder holds, none when there is no folder. It refuses a folder that attn cannot keep, or in which
/// it cannot write the files of `with`.
pub(super) fn replaceable(fs: &Fs, folder: &str, with: &Contents) -> Result<Contents, Error> {
    if !is_folder(fs, folder) {
        return Ok(Contents::default());
    }
    let held = read_folder(fs, folder).map_err(cannot_keep)?;
    let left = left_in_folders(fs, folder, &held, with)?;
    if !left.is_empty() {
        let message = format!(
            "a file here has the name of a folder in {folder} that still holds {}, so nothing changed",
            left.join(", ")
        );
        return Err(refused(codes::BAD_FOLDER, message).into());
    }
    Ok(held)
}

fn cannot_keep(err: Error) -> Error {
    match err {
        Error::Refused(refusal) => refused_for(
            refusal.code,
            "attn keeps the folder's files before it writes there, and cannot keep these, so nothing changed: ",
            "; ",
            refusal.problems,
        )
        .into(),
        err => err,
    }
}

fn undone(
    state: &State,
    name: &str,
    history: &mut History,
    to: Option<i64>,
) -> Result<Written, Error> {
    match to {
        None => undo_one(state, name, history),
        Some(number) => go_to(state, name, history, number),
    }
}

fn undo_one(state: &State, name: &str, history: &mut History) -> Result<Written, Error> {
    let (before, shipped) = (history.ran_before(), state.shipped(name).is_some());
    let message = if history.ran().is_empty() && shipped {
        format!("the shipped {name} runs: no version ran before it")
    } else if history.ran().is_empty() {
        format!("no version of {name} runs: fix the problems module show lists for its folder")
    } else if before == 0 && !shipped {
        format!(
            "version {} is the first version of {name}",
            history.running()
        )
    } else {
        history.ran.get_or_insert_default().pop();
        return Ok(Written::of(history.version(before)));
    };
    Err(refused(codes::NOTHING_TO_UNDO, message).into())
}

fn go_to(state: &State, name: &str, history: &mut History, number: i64) -> Result<Written, Error> {
    let version = history.version(number);
    if number == 0 && state.shipped(name).is_none() {
        let message = format!("{name} is not a shipped module: it has no shipped version to run");
        return Err(refused(codes::NOT_BUILT_IN, message).into());
    }
    if number != 0 && version.is_none() {
        return Err(no_version(name, number).into());
    }
    let written = Written::of(version);
    if number != history.running() && !written.not_run {
        history.run(number);
    }
    Ok(written)
}
