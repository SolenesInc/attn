use std::collections::BTreeMap;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, json};
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::folder::{Contents, hex, read_file, read_folder};
use super::manifest::{Error, Manifest, Refusal, codes, is_missing, parse_manifest, refused};
use super::programs::write_durably;
use super::store::{Origin, State, Store, StoredFile, Taken, Version, not_found};

/// A module's versions.json. `ran` is the order in which versions ran, newest last, 0 being the shipped module, which
/// also runs before the first of them.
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

    pub(super) fn holding(&self, hash: &str, origin: &Origin) -> Option<usize> {
        self.versions
            .iter()
            .position(|version| version.hash == hash && version.origin.as_ref() == Some(origin))
    }

    pub(super) fn newest_git(&self) -> Option<i64> {
        self.versions
            .iter()
            .filter(|version| matches!(version.origin, Some(Origin::Git { .. })))
            .map(|version| version.number)
            .max()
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
        }
        let old: Old = parse_history(name, content)?;
        let mut history = History::default();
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

    /// Makes the version that ran before the running one run again, or version `to`, 0 being the shipped module.
    pub fn undo(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        to: Option<i64>,
    ) -> Result<Taken, Error> {
        if let Some(manifest) = self.undo_runs(fs, profile, name, to)? {
            self.may_run(fs, profile, &manifest)?;
        }
        let state = self.state();
        state.access(name)?;
        let before = self.module(fs, &state, profile, name)?;
        let mut history = self.history(fs, profile, name)?;
        let target = undone(&state, name, &mut history, to)?;
        let ran = target != before.running;
        if ran {
            self.write_history(fs, profile, name, &history)?;
        }
        let module = self.module(fs, &state, profile, name)?;
        Ok(Taken {
            module,
            ran,
            made: false,
        })
    }

    /// Restores a built-in or plugin module to version 0, or a locally forked Git module to its newest Git-sourced
    /// version in history.
    pub fn restore(&self, fs: &Fs, profile: &str, name: &str) -> Result<Taken, Error> {
        let target = {
            let state = self.state();
            state.access(name)?;
            let _ = self.module(fs, &state, profile, name)?;
            let history = self.history(fs, profile, name)?;
            restore_target(&state, name, &history)?
        };
        if let Some(manifest) = self.undo_runs(fs, profile, name, Some(target))? {
            self.may_run(fs, profile, &manifest)?;
        }
        let state = self.state();
        state.access(name)?;
        let before = self.module(fs, &state, profile, name)?;
        let mut history = self.history(fs, profile, name)?;
        let target = restore_target(&state, name, &history)?;
        let target = go_to(&state, name, &mut history, target)?;
        let ran = target != before.running;
        if ran {
            self.write_history(fs, profile, name, &history)?;
        }
        let module = self.module(fs, &state, profile, name)?;
        Ok(Taken {
            module,
            ran,
            made: false,
        })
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
        let Ok(target) = undone(&state, name, &mut history, to) else {
            return Ok(None);
        };
        let Ok(held) = self.version_contents(fs, &state, profile, name, &history, target) else {
            return Ok(None);
        };
        let Ok(manifest) = parse_manifest(name, &held.files) else {
            return Ok(None);
        };
        manifest.check_api(self.supported_api())?;
        Ok(Some(manifest))
    }
}

fn parse_history<'de, T: Deserialize<'de>>(name: &str, content: &'de [u8]) -> Result<T, Error> {
    serde_json::from_slice(content)
        .map_err(|err| Error::Other(format!("module {name}: versions.json: {err}")))
}

fn undone(state: &State, name: &str, history: &mut History, to: Option<i64>) -> Result<i64, Error> {
    match to {
        None => undo_one(state, name, history),
        Some(number) => go_to(state, name, history, number),
    }
}

fn undo_one(state: &State, name: &str, history: &mut History) -> Result<i64, Error> {
    let (before, shipped) = (history.ran_before(), state.shipped(name).is_some());
    let message = if history.ran().is_empty() && shipped {
        format!("the shipped {name} runs: no version ran before it")
    } else if history.ran().is_empty() {
        format!("no version of {name} runs")
    } else if before == 0 && !shipped {
        format!(
            "version {} is the first version of {name}",
            history.running()
        )
    } else {
        history.ran.get_or_insert_default().pop();
        return Ok(before);
    };
    Err(refused(codes::NOTHING_TO_UNDO, message).into())
}

fn restore_target(state: &State, name: &str, history: &History) -> Result<i64, Error> {
    if state.shipped(name).is_some() {
        return Ok(0);
    }
    if let Some(number) = history.newest_git() {
        return Ok(number);
    }
    Err(refused(
        codes::NOT_BUILT_IN,
        format!("{name} has no built-in, plugin, or Git version in its history to restore"),
    )
    .into())
}

fn go_to(state: &State, name: &str, history: &mut History, number: i64) -> Result<i64, Error> {
    if number == 0 && state.shipped(name).is_none() {
        let message = format!("{name} is not a shipped module: it has no shipped version to run");
        return Err(refused(codes::NOT_BUILT_IN, message).into());
    }
    if number != 0 && history.version(number).is_none() {
        return Err(no_version(name, number).into());
    }
    if number != history.running() {
        history.run(number);
    }
    Ok(number)
}
