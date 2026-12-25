use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use super::folder::{Contents, Files, is_folder, read_folder, remove_all, write_folder};
use super::manifest::{Error, Manifest, codes, parse_manifest};
use super::problem::{Problem, problems_of, refused_for};
use super::store::{FoundFolder, Maker, Module, State, Store, Version, has_scripts, not_found};
use super::versions::History;

/// What a take or an undo did: `ran` says that another version runs than before, and `problems_changed` that the
/// folder's problems are others than the last take found. `kept` is the version an undo or a push kept the folder's
/// files as, when no version held them. `made` says that a push made a version.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taken {
    pub module: Module,
    pub ran: bool,
    pub made: bool,
    pub problems_changed: bool,
    pub kept: i64,
}

/// Runs the script checker over a module's folder and gives the problems of its scripts.
pub type Check<'a> = &'a dyn Fn(&str, &Manifest) -> Result<Vec<Problem>, Error>;

impl Store {
    /// Checks the module's folder and makes it the version that runs. A folder with a problem changes nothing: the store
    /// keeps its problems, and take refuses with them. A folder the same as the shipped module or an earlier version
    /// makes no version: that one runs, after a check when it has not run before. The takes, undos and removals of one
    /// module must not overlap; those of others may, also while `check` runs.
    pub fn take(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        by: Maker,
        check: Check<'_>,
        now: SystemTime,
    ) -> (Taken, Result<(), Error>) {
        if let Err(err) = self.takeable(fs, profile, name) {
            let taken = Taken {
                problems_changed: self.keep_found(profile, name, None),
                ..Taken::default()
            };
            return (taken, Err(err));
        }
        let mut found = FoundFolder::default();
        let ran = self
            .finish_writing(fs, profile, name, now)
            .and_then(|()| read_folder(fs, &self.folder(profile, name)))
            .and_then(|folder| {
                found.hash = folder.hash();
                let version = Version {
                    number: 0,
                    applied_at: now,
                    made_by: by,
                    not_run: false,
                    hash: found.hash.clone(),
                    files: None,
                };
                self.run(fs, profile, name, &folder, version, check)
            });
        if matches!(ran, Err(Error::Canceled)) {
            return (Taken::default(), Err(Error::Canceled));
        }
        found.problems = ran.as_ref().err().map(problems_of).unwrap_or_default();
        let mut taken = Taken {
            ran: *ran.as_ref().unwrap_or(&false),
            problems_changed: self.keep_found(profile, name, Some(found)),
            ..Taken::default()
        };
        let result = ran.and_then(|_| {
            taken.module = self.get(fs, profile, name)?;
            Ok(())
        });
        (taken, result)
    }

    fn takeable(&self, fs: &Fs, profile: &str, name: &str) -> Result<(), Error> {
        let state = self.state();
        state.access(name)?;
        match is_folder(fs, &self.folder(profile, name)) {
            true => Ok(()),
            false => Err(not_found(name).into()),
        }
    }

    /// Keeps what a take found in the module's folder, none for no folder, and says whether its problems changed.
    fn keep_found(&self, profile: &str, name: &str, found: Option<FoundFolder>) -> bool {
        let state = self.state();
        let mut kept = self.found.lock();
        let key = (profile.to_owned(), name.to_owned());
        let before = kept.get(&key).map(|found| found.problems.clone());
        let before = before.unwrap_or_default();
        match found {
            Some(found) if !state.removed_profiles.contains(profile) => {
                let changed = before != found.problems;
                kept.insert(key, found);
                changed
            }
            _ => {
                kept.remove(&key);
                !before.is_empty()
            }
        }
    }

    /// What the last take of the module's folder found wrong with it.
    pub fn problems(&self, profile: &str, name: &str) -> Vec<Problem> {
        let kept = self.found.lock();
        let found = kept.get(&(profile.to_owned(), name.to_owned()));
        found
            .map(|found| found.problems.clone())
            .unwrap_or_default()
    }

    fn run(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        folder: &Contents,
        version: Version,
        check: Check<'_>,
    ) -> Result<bool, Error> {
        let manifest = parse_runnable(name, &folder.files)?;
        if !self.is_known(fs, profile, name, &version.hash)? {
            self.check_scripts(fs, profile, name, folder, &manifest, check)?;
        }
        self.may_run(fs, profile, &manifest)?;
        let (known, ran) = self.run_known(fs, profile, name, &version.hash)?;
        if known {
            return Ok(ran);
        }
        self.run_checked(fs, profile, name, folder, version)?;
        Ok(true)
    }

    /// Checks the scripts of files that are no version's yet, in a folder of their own.
    pub(super) fn check_scripts(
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
        let problems = write_folder(fs, &staging, &Contents::default(), folder)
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

    /// Runs the shipped module or the version that ran before whose files hash to `hash`, when there is one, and says
    /// whether one is known and whether another runs than before. The untouched copy of a module that nothing ships now,
    /// such as a disabled plugin's, runs nothing.
    fn run_known(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        hash: &str,
    ) -> Result<(bool, bool), Error> {
        let state = self.state();
        let mut history = self.history(fs, profile, name)?;
        let known = known_version(&state, name, &history, hash);
        let recorded = match state.shipped(name) {
            Some(shipped) if shipped.hash == hash => hash.to_owned(),
            _ => history.shipped.clone(),
        };
        let ran = known.filter(|number| *number != history.running());
        if ran.is_none() && recorded == history.shipped {
            return Ok((known.is_some(), false));
        }
        if let Some(number) = ran {
            history.run(number);
        }
        history.shipped = recorded;
        self.write_history(fs, profile, name, &history)?;
        Ok((known.is_some(), ran.is_some()))
    }

    fn is_known(&self, fs: &Fs, profile: &str, name: &str, hash: &str) -> Result<bool, Error> {
        let state = self.state();
        let history = self.history(fs, profile, name)?;
        Ok(known_version(&state, name, &history, hash).is_some())
    }

    /// Runs files that passed their check: as the version that holds them already, or as the next.
    pub(super) fn run_checked(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        folder: &Contents,
        version: Version,
    ) -> Result<(), Error> {
        let state = self.state();
        if state.removed_profiles.contains(profile) {
            return Err(not_found(name).into());
        }
        let mut history = self.history(fs, profile, name)?;
        let at = match history.holding(&version.hash) {
            Some(at) => at,
            None => {
                self.keep(fs, profile, name, &mut history, folder, version)?;
                history.versions.len() - 1
            }
        };
        history.versions[at].not_run = false;
        let number = history.versions[at].number;
        history.run(number);
        self.write_history(fs, profile, name, &history)
    }
}

/// The version, or 0 for the shipped module, that runs files hashing to `hash` without a check.
fn known_version(state: &State, name: &str, history: &History, hash: &str) -> Option<i64> {
    match state.shipped(name) {
        Some(shipped) if shipped.hash == hash => return Some(0),
        None if history.shipped == hash => return Some(0),
        _ => {}
    }
    let held = &history.versions[history.holding(hash)?];
    (!held.not_run).then_some(held.number)
}

/// Reads module.toml as a folder that is to run must have it.
pub(super) fn parse_runnable(name: &str, files: &Files) -> Result<Manifest, Error> {
    let manifest = parse_manifest(name, files)?;
    manifest.refuse_commands_that_no_program_runs()?;
    Ok(manifest)
}
