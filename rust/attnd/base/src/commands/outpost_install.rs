use std::io::ErrorKind;

use attn_foundation::{buildinfo, config};
use attn_links::bridge::Build;
use attn_links::outpostbuild::{HOST_BINARY, Source, forget_source, write_source};
use attn_links::selfupdate::write_restart_marker;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};

/// A program that was sent, and what its sender says of it.
pub struct Sent {
    pub path: String,
    pub size: i64,
    pub digest: String,
}

impl Sent {
    pub fn is_named(&self) -> bool {
        !self.path.is_empty() && self.size > 0 && !self.digest.is_empty()
    }
}

pub struct Install {
    pub daemon: Sent,
    pub cli: Sent,
    pub host: Sent,
    /// Where the CLI goes. The other two go beside it.
    pub target: String,
    pub mark_restart: bool,
    pub build: Build,
    /// Of a machine that sends its own build to its home. Its build is filled in when it is recorded.
    pub from: Source,
}

impl Install {
    pub fn beside_target(&self, name: &str) -> String {
        filepath::join(&[&filepath::dir(&self.target), name])
    }

    pub fn switch(&self, fs: &Fs) -> Result<(), String> {
        let data_dir = config::data_dir();
        let from_machine = !self.from.machine_id.is_empty();
        if self.mark_restart {
            let reason = match from_machine {
                true => format!("attn is switching to the build of {}", self.from.name),
                false => "attn is switching to the home's new build".into(),
            };
            write_restart_marker(fs, &data_dir, &reason)?;
        }
        replace_keeping_previous(fs, &self.host.path, &self.beside_target(HOST_BINARY))?;
        replace_keeping_previous(fs, &self.daemon.path, &self.beside_target("attnd"))?;
        replace_keeping_previous(fs, &self.cli.path, &self.target)?;
        if !from_machine {
            return Ok(());
        }
        if buildinfo::get().channel != "source" {
            return forget_source(fs, &data_dir);
        }
        let source = Source {
            build: self.build.clone(),
            ..self.from.clone()
        };
        write_source(fs, &data_dir, &source)
    }
}

/// Puts a program in the place of another, which stays beside it under the name with .previous.
pub fn replace_keeping_previous(fs: &Fs, staged: &str, target: &str) -> Result<(), String> {
    match fs.metadata(target) {
        Ok(_) => {
            let previous = format!("{target}.previous");
            remove_if_there(fs, &previous).map_err(|err| err.to_string())?;
            fs.hard_link(target, &previous).map_err(|err| {
                let err = os_error(&err);
                format!("keep previous binary: link {target} {previous}: {err}")
            })?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(PathError::new("stat", target, err).to_string()),
    }
    rename(fs, staged, target).map_err(|err| format!("replace binary: {err}"))
}

pub fn rename(fs: &Fs, from: &str, to: &str) -> Result<(), String> {
    fs.rename(from, to)
        .map_err(|err| format!("rename {from} {to}: {}", os_error(&err)))
}

/// Go's os.Remove, which takes a file or an empty folder.
pub fn remove(fs: &Fs, path: &str) -> Result<(), PathError> {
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

pub fn remove_if_there(fs: &Fs, path: &str) -> Result<(), PathError> {
    match remove(fs, path) {
        Err(err) if err.err.kind() != ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}
