//! Where the program of a harness is on this machine.

use std::fmt;
use std::io::ErrorKind;

use attn_foundation::launchenv::{look_path, lookup, merge_environment};
use attn_foundation::setting::{self, Setting};
use attn_harness::harness::{Executable, Kind, environ, own_program};
use attn_rt::files::{self, Fs, Outside};
use attn_rt::golang::{quote, text};
use attn_terminals::pty::resolve_command_path;

use crate::daemon::Daemon;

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

pub fn executable_setting(id: &str, kind: Kind) -> Setting {
    let family = match kind {
        Kind::Terminal => &setting::TERMINAL_EXECUTABLE,
        Kind::Chat => &setting::CHAT_EXECUTABLE,
    };
    family.named(text::to_lower(id).trim())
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

fn machine_executable(fs: &Outside, name: &str, env: &[String]) -> Result<String, NoExecutable> {
    let name = name.trim();
    let found = match name.contains('/') {
        true => look_path(fs, name),
        false => resolve_command_path(fs, name, env),
    };
    found.ok_or_else(|| NoExecutable {
        name: name.into(),
        reason: why_no_executable(fs, name),
    })
}

impl Daemon {
    /// The program of that name for the terminals of this machine, or why there is none.
    pub async fn machine_executable(&self, name: &str) -> Result<String, NoExecutable> {
        let env = merge_environment(&environ(), &self.latest_login_env().await);
        let name = name.to_string();
        files::outside(move |fs| machine_executable(fs, &name, &env)).await
    }

    pub async fn machine_agent_executable(
        &self,
        id: &str,
        configured: &str,
    ) -> Result<String, NoExecutable> {
        let facts = self.facts_or_none(id, Kind::Terminal);
        self.machine_executable_of(id, Kind::Terminal, &facts.executable, configured)
            .await
    }

    pub async fn machine_executable_of(
        &self,
        id: &str,
        kind: Kind,
        executable: &Executable,
        configured: &str,
    ) -> Result<String, NoExecutable> {
        let mut name = configured.trim().to_string();
        if name.is_empty() {
            name = self.setting(&executable_setting(id, kind)).trim().into();
        }
        let env = merge_environment(&environ(), &self.latest_login_env().await);
        if name.is_empty() && !executable.env.is_empty() {
            name = lookup(&env, &executable.env).trim().into();
        }
        if name.is_empty() {
            name.clone_from(&executable.default);
        }
        let own = match executable.own.is_empty() {
            true => None,
            false => Some(own_program(
                &self.data_root.to_string_lossy(),
                id,
                kind,
                executable,
            )),
        };
        files::outside(move |fs| {
            machine_executable(fs, &name, &env).or_else(|missing| {
                let downloaded =
                    own.filter(|own| fs.metadata(own).is_ok_and(|info| info.is_file()));
                downloaded.ok_or(missing)
            })
        })
        .await
    }
}
