//! Where the program of a harness is on this machine.

use attn_foundation::launchenv::{look_path, lookup, merge_environment};
use attn_foundation::setting;
use attn_foundation::setting::Setting;
use attn_harness::harness::{Executable, Kind, environ, own_program};
use attn_rt::files;
use attn_rt::files::Outside;
use attn_rt::golang::text;
use attn_terminals::pty::resolve_command_path;

use crate::prelude::*;
use attnd_base::sessions::harness_executable::{NoExecutable, why_no_executable};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub fn executable_setting(id: &str, kind: Kind) -> Setting {
    let family = match kind {
        Kind::Terminal => &setting::TERMINAL_EXECUTABLE,
        Kind::Chat => &setting::CHAT_EXECUTABLE,
    };
    family.named(text::to_lower(id).trim())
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

#[methods]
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
