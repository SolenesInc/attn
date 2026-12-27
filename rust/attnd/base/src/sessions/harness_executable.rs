use std::fmt;
use std::io::ErrorKind;

use attn_rt::files::Fs;
use attn_rt::golang::{quote, text};

/// A program that this machine does not have: the name that was looked for, and Go's words for why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoExecutable {
    pub name: String,
    pub reason: String,
}

impl fmt::Display for NoExecutable {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.reason)
    }
}

/// Go's words for why the name leads to no program.
pub fn why_no_executable(fs: &Fs, name: &str) -> String {
    let why = match name.contains('/') {
        false => "executable file not found in $PATH".into(),
        true => match fs.metadata(name) {
            Err(err) => format!("stat {name}: {}", text::os_error(&err)),
            Ok(info) if info.is_dir() => "is a directory".into(),
            Ok(_) => text::os_error(&ErrorKind::PermissionDenied.into()),
        },
    };
    format!("exec: {}: {why}", quote(name))
}
