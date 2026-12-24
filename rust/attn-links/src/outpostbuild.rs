//! Gets the programs of a build for the machines that run Linux: from the release, or built from the source that this
//! build came from. Each build is kept once.

mod acquire;
mod download;
mod source;

pub use acquire::{Binaries, HOST_BINARY, Request, acquire, cache_dir, cached};
pub(crate) use download::releases;
pub use download::{download, download_release, release_page_url, release_url};
pub use source::{Source, forget_source, source_of, write_source};

use attn_rt::CtxError;
use attn_rt::golang::filepath;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    text: String,
    cause: String,
    ended: Option<CtxError>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.text)
    }
}

impl std::error::Error for Error {}

impl Error {
    /// The line of a build's output that says why it failed, or nothing when the failure was another.
    pub fn cause(&self) -> &str {
        &self.cause
    }

    /// Why the caller's context ended, when that is what stopped the work.
    pub fn ended(&self) -> Option<&CtxError> {
        self.ended.as_ref()
    }

    fn within(self, before: &str) -> Error {
        Error {
            text: format!("{before}: {}", self.text),
            ..self
        }
    }
}

impl From<String> for Error {
    fn from(text: String) -> Error {
        Error {
            text,
            cause: String::new(),
            ended: None,
        }
    }
}

impl From<CtxError> for Error {
    fn from(err: CtxError) -> Error {
        Error {
            text: err.to_string(),
            cause: String::new(),
            ended: Some(err),
        }
    }
}

/// An outpost of a named instance must not take the place of the machine's own attn.
pub fn check_install_target(instance: &str, executable: &str, home: &str) -> Result<(), String> {
    let default = filepath::join(&[home, ".local", "bin", "attn"]);
    if instance == "default" || filepath::clean(executable) != default {
        return Ok(());
    }
    Err(format!(
        "outpost instance {instance} refuses default install path {default}; install this instance in its own binary path"
    ))
}
