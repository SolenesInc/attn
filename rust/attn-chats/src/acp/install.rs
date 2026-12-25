use std::collections::BTreeMap;
use std::sync::Arc;

use attn_adapters::chatdef::{Definition, Download};
use attn_foundation::launchenv::{self, Agent};
use attn_harness::Error;
use attn_harness::harness::{AGENT_CREDENTIAL_ENV, AgentTools, Kind, chat_anchor};
use attn_network::download::Archive;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_rt::{files, gojson};
use serde::Deserialize;

use crate::chat::{self, Newest, Program};

/// Names a JSON file of downloads by harness that replaces the ones attn ships, as a test's fake server serves them.
const DOWNLOADS_ENV: &str = "ATTN_ACP_DOWNLOADS";

#[derive(Default, Deserialize)]
#[serde(default)]
struct Served {
    version: String,
    archives: Option<BTreeMap<String, Archive>>,
    npm: Option<Vec<String>>,
}

impl From<Served> for Download {
    fn from(served: Served) -> Download {
        Download {
            version: served.version,
            archives: served.archives.unwrap_or_default(),
            npm: served.npm.unwrap_or_default(),
        }
    }
}

pub(super) fn pinned(def: &Definition) -> Newest {
    let (id, name) = (def.id().clone(), def.harness.display_name.clone());
    let shipped = def.download.clone();
    Arc::new(move |_, _| {
        let (id, name, shipped) = (id.clone(), name.clone(), shipped.clone());
        Box::pin(async move {
            let path = std::env::var(DOWNLOADS_ENV).unwrap_or_default();
            let download = match path.is_empty() {
                true => shipped,
                false => read_downloads(path)
                    .await?
                    .remove(&id)
                    .flatten()
                    .map(Download::from),
            };
            download.ok_or_else(|| format!("attn has no download of {name}").into())
        })
    })
}

async fn read_downloads(path: String) -> Result<BTreeMap<String, Option<Served>>, Error> {
    let read = files::run(move |fs| {
        fs.read(&path)
            .map_err(|err| PathError::new("open", &path, err))
    });
    Ok(gojson::parse(&read.await?)?)
}

/// How attn starts the agent program of one harness's chats.
#[derive(Clone, Copy)]
pub(super) struct Agents<'a> {
    pub(super) chats: &'a chat::Harness,
    pub(super) program: &'a Program,
}

impl Agents<'_> {
    pub(super) async fn executable(&self) -> Result<String, Error> {
        let def = self.chats.def();
        let host = self.chats.host();
        host.executable(def.id(), Kind::Chat, &def.executable, "")
            .await
    }

    pub(super) async fn env(
        &self,
        executable: &str,
        mut in_attn: Agent,
        attn: Option<&AgentTools>,
    ) -> Vec<String> {
        if let Some(attn) = attn
            && self.chats.def().attn_server_in_env
        {
            let credential = &attn.credential;
            in_attn.own = vec![format!("{AGENT_CREDENTIAL_ENV}={credential}")];
        }
        let login = self.chats.host().login_env().await;
        let extra = self.chats.extra_env(attn).await;
        let env = in_attn.env(&launchenv::merge_environment(&login, &extra));
        match self.own_path(executable, &env) {
            Some(path) => launchenv::merge_environment(&env, &[format!("PATH={path}")]),
            None => env,
        }
    }

    /// The PATH with the folder of the program that attn downloaded first, when that is the program.
    pub(super) fn own_path(&self, executable: &str, env: &[String]) -> Option<String> {
        let own = &self.chats.def().executable.own;
        if own.is_empty() || executable != self.program.path() {
            return None;
        }
        let (folder, path) = (filepath::dir(executable), launchenv::lookup(env, "PATH"));
        Some(format!("{folder}:{path}"))
    }

    pub(super) async fn in_attn(&self, session: &str) -> Agent {
        Agent {
            name: self.chats.id().clone(),
            caller: chat_anchor(session).to_string(),
            attn: files::outside(launchenv::active_attn_executable).await,
            own: Vec::new(),
            routing: self.chats.host().spawn_routing_env(),
        }
    }
}
