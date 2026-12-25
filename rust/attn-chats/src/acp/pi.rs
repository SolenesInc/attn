use attn_foundation::{embedfiles, launchenv};
use attn_harness::Error;
use attn_harness::harness::AgentTools;
use attn_rt::golang::filepath;
use attn_rt::{files, golang};
use serde::Serialize;

use super::install::Agents;
use crate::chat::doing;

macro_rules! pi_files {
    ($($name:literal),*) => {
        &[$(($name, include_bytes!(concat!("../../../../internal/harness/internal/acp/", $name)))),*]
    };
}
const PI_FILES: &[(&str, &[u8])] = pi_files!("pi/attn.mjs", "pi/launch.sh");
const PI_FILE_MODE: u32 = 0o755;

const PI_ACP_COMMAND_ENV: &str = "PI_ACP_PI_COMMAND";
const PI_COMMAND_ENV: &str = "ATTN_PI_COMMAND";
const PI_LAUNCH_ENV: &str = "ATTN_PI_LAUNCH";
const PI_LAUNCHER: &str = "pi/launch.sh";

/// What attn's Pi extension reads of its chat.
#[derive(Serialize)]
struct PiLaunch<'a> {
    name: &'a str,
    url: &'a str,
    description: &'a str,
    instructions: &'a str,
}

impl Agents<'_> {
    /// Has pi-acp start Pi with attn's extension, which gives Pi attn's server and instructions.
    pub(super) async fn with_pi_extension(
        &self,
        env: &[String],
        attn: &AgentTools,
        instructions: &str,
    ) -> Result<Vec<String>, Error> {
        let data_dir = self.chats.host().data_dir().to_string();
        let launcher = filepath::join(&[&data_dir, PI_LAUNCHER]);
        let install =
            move |fs: &files::Fs| embedfiles::install(fs, &data_dir, PI_FILES, PI_FILE_MODE);
        let installed = files::run(install).await;
        installed.map_err(|err| doing("install attn's Pi extension", err))?;
        let launch = golang::json(&PiLaunch {
            name: &attn.name,
            url: &attn.url,
            description: &attn.description,
            instructions,
        })?;
        let pi = match launchenv::lookup(env, PI_ACP_COMMAND_ENV) {
            "" => self.chats.def().pi_command,
            chosen => chosen,
        };
        let extension = [
            format!("{PI_ACP_COMMAND_ENV}={launcher}"),
            format!("{PI_COMMAND_ENV}={pi}"),
            format!("{PI_LAUNCH_ENV}={launch}"),
        ];
        Ok(launchenv::merge_environment(env, &extension))
    }
}
