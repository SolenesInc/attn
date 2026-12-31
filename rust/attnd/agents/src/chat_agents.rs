//! What the chats of this daemon share: the log, the hosts of their agents, the couriers, and what a switch holds.

use std::sync::{Arc, OnceLock};

use attn_foundation::config;
use attn_garden::garden;
use attn_harness::chatlog::Log;
use attn_harness::harness::{PLUGIN_CONFIG_CHANGED_KEY, Refused};
use attn_harness::{Error, chatlog};
use attn_machine::courier::Couriers;
use attn_ptyhost::harnesshost::{Config, Hosts};
use attn_rt::golang::filepath;
use attn_rt::{Clock, KeyedLocks, Lifetime, docstore, files};
use parking_lot::Mutex;
use tokio::sync::OnceCell;

use crate::prelude::*;
use attnd_base::agents::chat_agents::CREW_RELEASED;
use attnd_base::daemon::facts::{BOT_CHANGED, CREW_BOUND, CREW_UPDATED};
use attnd_base::sessions::launch_context::is_instruction_setting;
use attnd_macros::methods;
use attnd_state::agents::chat_agents::ChatAgents;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SETTING_CHANGED: &str = "setting.changed";

const PLUGIN_CONFIG_FACTS: [&str; 6] = [
    "plugin.installed",
    "plugin.uninstalled",
    "plugin.priority.changed",
    "plugin.connected",
    "plugin.disconnected",
    "plugin.health.changed",
];

#[methods]
impl ChatAgents {
    pub fn new(life: Lifetime, clock: Clock) -> ChatAgents {
        ChatAgents {
            log: OnceCell::new(),
            hosts: OnceLock::new(),
            running_agents: Mutex::default(),
            couriers: Couriers::new(life, clock),
            picking: KeyedLocks::default(),
            switching: KeyedLocks::default(),
        }
    }
}

pub fn register(f: &mut Features) {
    f.reactions.on([BOT_CHANGED], |d, event| async move {
        d.sync_bot_chat_desired(&event.subject).await
    });
    f.reactions.on(PLUGIN_CONFIG_FACTS, |d, _| async move {
        d.sync_all_chats_desired().await;
        for (_, _, adapter) in d.harnesses().adapters() {
            adapter.setting_changed(PLUGIN_CONFIG_CHANGED_KEY).await;
        }
    });
    f.reactions.on(
        [
            SETTING_CHANGED,
            CREW_BOUND,
            CREW_RELEASED,
            CREW_UPDATED,
            docstore::CHANGED,
        ],
        |d, event| async move {
            let instructs = match &event.name[..] {
                SETTING_CHANGED => is_instruction_setting(&event.subject),
                docstore::CHANGED => {
                    let beds = format!("{}/{}/", garden::NAMESPACE, garden::COLLECTION_BEDS);
                    event.subject.starts_with(&beds)
                }
                _ => true,
            };
            if instructs {
                d.sync_all_chats_desired().await;
            }
        },
    );
}

fn chats_folder() -> String {
    filepath::dir(&config::db_path())
}

#[methods]
impl Daemon {
    pub async fn open_chat_log(&self) -> Result<Arc<Log>, Error> {
        let open = || async {
            let log = self.log.clone();
            let logf = Arc::new(move |line: String| log.info(&line));
            let log = files::run(move |fs| Log::open(fs, &chats_folder(), logf)).await?;
            Ok::<_, Error>(Arc::new(log))
        };
        self.chats.log.get_or_try_init(open).await.cloned()
    }

    /// Copies the chats into a new folder at that path, and says of each that it could not copy why. None when there are no
    /// chats.
    pub async fn copy_chats(&self, to: &str) -> Result<Option<Vec<String>>, String> {
        if !files::run(|fs| chatlog::is_there(fs, &chats_folder())).await {
            return Ok(None);
        }
        let copied = async { self.open_chat_log().await?.backup_to(to).await };
        copied.await.map(Some).map_err(|err: Error| err.to_string())
    }

    fn chat_hosts(&self) -> Arc<Hosts> {
        let open = || {
            let config = Config {
                data_root: self.data_root.to_string_lossy().into_owned(),
                daemon_instance_id: self.daemon_instance_id.clone(),
            };
            let (backend, life) = (self.backend.clone(), self.life.clone());
            let builds = move || {
                let (backend, life) = (backend.clone(), life.clone());
                Box::pin(async move {
                    let build = backend.launch_artifact(life.ctx()).await;
                    build.map_err(|err| err.to_string())
                }) as _
            };
            Arc::new(Hosts::new(config, Arc::new(builds), self.life.clone()))
        };
        self.chats.hosts.get_or_init(open).clone()
    }

    pub fn chat_host_pids(&self) -> Vec<i32> {
        self.chats
            .running_agents
            .lock()
            .values()
            .map(|agent| agent.host_pid)
            .filter(|pid| *pid > 0)
            .collect()
    }

    pub fn chat_agent_pids(&self) -> Vec<(String, i32)> {
        self.chats
            .running_agents
            .lock()
            .values()
            .map(|agent| (agent.session.as_str().into(), agent.pid))
            .collect()
    }

    /// The open chats whose log holds the conversation.
    pub async fn chats_holding(&self, conversation: &str) -> Vec<String> {
        if conversation.is_empty() || !files::run(|fs| chatlog::is_there(fs, &chats_folder())).await
        {
            return Vec::new();
        }
        let holding = async { self.open_chat_log().await?.holding(conversation).await };
        let chats = holding.await.unwrap_or_else(|err: Error| {
            self.logf(&format!(
                "find the chats holding conversation {conversation}: {err}"
            ));
            Vec::new()
        });
        let mut open = Vec::new();
        for chat in chats {
            if self
                .store
                .across_profiles("checks which chats holding a conversation are still open")
                .session(&chat)
                .await
                .is_some()
            {
                open.push(chat);
            }
        }
        open
    }

    async fn sync_bot_chat_desired(&self, bot: &str) {
        if bot.is_empty() {
            return;
        }
        let bots = match self.store.all_bots().await {
            Ok(bots) => bots,
            Err(err) => return self.logf(&format!("bots: read bots to sync {bot}: {err}")),
        };
        for held in bots.iter().filter(|held| held.id == bot) {
            self.sync_chat_desired(&held.session_id, Refused::StartsOnceChanged)
                .await;
        }
        let chats = match self.store.routine_chats().await {
            Ok(chats) => chats,
            Err(err) => {
                return self.logf(&format!(
                    "routines: read the routine chats of {bot} to sync: {err}"
                ));
            }
        };
        for chat in chats.iter().filter(|chat| chat.bot == bot) {
            self.sync_chat_desired(chat.session.as_str(), Refused::StartsOnceChanged)
                .await;
        }
    }

    async fn sync_all_chats_desired(&self) {
        for session in self
            .store
            .across_profiles("syncs desired chat config across all open sessions")
            .sessions("")
            .await
        {
            if session.kind == attn_protocol::SessionKind::Chat {
                self.sync_chat_desired(session.id.as_str(), Refused::StartsAgain)
                    .await;
            }
        }
    }

    pub async fn sync_chat_desired(&self, session: &str, refused: Refused) {
        if session.is_empty() || !self.session_host(session).await.is_empty() {
            return;
        }
        let Ok(chat) = self.chat_of(session).await else {
            return;
        };
        if let Err(err) = chat.sync(self.life.ctx(), session, refused).await {
            self.logf(&format!("chat {session}: sync desired config: {err}"));
        }
    }
}
