use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use super::folder::{
    Contents, Executables, Files, is_folder, read_folder_within, remove_all, write_contents,
};
use super::manifest::{Error, MANIFEST_NAME, Manifest, Refusal, bad_toml, codes, parsed, refused};
use super::problem::{bad_manifest, in_manifest, refused_for};
use super::store::{
    Check, CommitResult, Maker, Origin, Store, Version, has_scripts, not_found, read_dir_or_none,
    refuse_bad_name,
};
use crate::plugins::MANIFEST_NAME as PLUGIN_MANIFEST_NAME;
use crate::toml_read::Decoder;

/// Bounds the files of one module transfer, which cross to the caller's machine in one message
/// (protocol.MaxSocketFrameBytes, 8 MiB, carries 6 MiB as base64).
// Measured 2026-12-22: the largest module in use, messages, is 459,996 bytes in 39 files; Glance is
// 187,685 bytes and the largest built-in, sessions, 105,624.
pub const MAX_COPY_BYTES: u64 = 4 << 20;

/// A module's files in a folder outside the store, on any machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copy {
    pub files: Files,
    pub executables: Executables,
}

impl Copy {
    fn contents(&self) -> Contents {
        Contents {
            files: self.files.clone(),
            executables: self.executables.clone(),
        }
    }

    /// Refuses a repository or folder that declares a plugin (`attn-plugin.toml`) instead of a module.
    pub fn check_not_plugin(&self, source: &str) -> Result<(), Error> {
        if !self.files.contains_key(MANIFEST_NAME) && self.files.contains_key(PLUGIN_MANIFEST_NAME)
        {
            let message = format!(
                "{source} contains {PLUGIN_MANIFEST_NAME}, not {MANIFEST_NAME}: this is a plugin, not a module. Install it with attn plugin install {source}"
            );
            return Err(refused(codes::WRONG_KIND, message).into());
        }
        Ok(())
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
            "the module's files total {size} bytes, exceeding the {limit}-byte transfer limit; keep large files that a program needs in the folder {{attn module files}} prints"
        ),
    )
}

/// Reads the module files in `dir`.
pub fn read_copy(fs: &Fs, dir: &str) -> Result<Copy, Error> {
    if !is_folder(fs, dir) {
        return Err(refused(codes::NOT_FOUND, format!("no folder is at {dir}")).into());
    }
    let read = read_folder_within(fs, dir, MAX_COPY_BYTES)?;
    Ok(Copy {
        files: read.files,
        executables: read.executables,
    })
}

/// Writes module files into `dir`, which is new or empty, so it never writes over a folder someone changed.
pub fn write_copy(fs: &Fs, dir: &str, copy: &Copy) -> Result<(), Error> {
    if !read_dir_or_none(fs, dir)?.is_empty() {
        let message =
            format!("{dir} is not empty, so attn wrote nothing; pass a new or empty folder");
        return Err(refused(codes::EXISTS, message).into());
    }
    write_contents(fs, dir, &copy.contents())?;
    Ok(())
}

impl Store {
    /// A copy of the version of the module that runs, for `fork`.
    pub fn export_running(&self, fs: &Fs, profile: &str, name: &str) -> Result<Copy, Error> {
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
        Ok(Copy {
            files: now.files,
            executables: now.executables,
        })
    }

    /// Checks a copy's files atomically and commits them as the running version with `origin`.
    /// Reuses an existing version only when both content hash and `origin` match.
    /// The turns of one module must not overlap.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub fn commit(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        copy: &Copy,
        origin: Origin,
        by: Maker,
        check: Check<'_>,
        now: SystemTime,
    ) -> Result<CommitResult, Error> {
        let folder = copy.contents();
        let hash = folder.hash();
        let exact_match = {
            let state = self.state();
            state.access(name)?;
            let history = self.history(fs, profile, name)?;
            history.holding(&hash, &origin).is_some()
        };
        let manifest = self.parse_runnable(name, &copy.files)?;
        if !exact_match {
            self.check_scripts(fs, profile, name, &folder, &manifest, check)?;
        }
        self.may_run(fs, profile, &manifest)?;
        let version = Version {
            number: 0,
            applied_at: now,
            made_by: by,
            hash,
            origin: Some(origin),
            files: None,
        };
        self.run_committed(fs, profile, name, &folder, version)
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

    fn run_committed(
        &self,
        fs: &Fs,
        profile: &str,
        name: &str,
        folder: &Contents,
        version: Version,
    ) -> Result<CommitResult, Error> {
        let state = self.state();
        if state.removed_profiles.contains(profile) {
            return Err(not_found(name).into());
        }
        let mut history = self.history(fs, profile, name)?;
        let before = history.running();
        let previous_running = (before > 0 || state.shipped(name).is_some()).then_some(before);
        let previous_origin = previous_running
            .filter(|number| *number > 0)
            .and_then(|number| history.version(number))
            .and_then(|existing| existing.origin.clone());
        let origin = version
            .origin
            .clone()
            .expect("commit always carries an origin");
        let mut made = false;
        let (number, recorded_origin) = match history.holding(&version.hash, &origin) {
            Some(at) => (
                history.versions[at].number,
                history.versions[at]
                    .origin
                    .clone()
                    .expect("matched version records origin"),
            ),
            None => {
                self.keep(fs, profile, name, &mut history, folder, version)?;
                made = true;
                (history.newest(), origin)
            }
        };
        let ran = number != before;
        if ran {
            history.run(number);
        }
        if made || ran {
            self.write_history(fs, profile, name, &history)?;
        }
        let module = self.module(fs, &state, profile, name)?;
        Ok(CommitResult {
            module,
            version: number,
            origin: recorded_origin,
            made,
            ran,
            previous_origin,
            previous_running,
        })
    }
}
