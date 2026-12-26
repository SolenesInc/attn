//! What the chats of this daemon share: the log, the hosts of their agents, the couriers, and what a switch holds.

use std::sync::{Arc, OnceLock, Weak};

use attn_chats::chat::Deps;
use attn_foundation::config;
use attn_garden::garden;
use attn_harness::Error;
use attn_harness::chatlog::{self, Log};
use attn_harness::harness::{Kind, PLUGIN_CONFIG_CHANGED_KEY};
use attn_machine::courier::Couriers;
use attn_ptyhost::harnesshost::{Config, Hosts};
use attn_rt::golang::filepath;
use attn_rt::{Clock, KeyedLocks, Lifetime, docstore, files};
use tokio::sync::OnceCell;

use crate::daemon::facts::{BOT_CHANGED, CREW_BOUND, CREW_UPDATED};
use crate::daemon::{Daemon, Features};
use crate::sessions::is_instruction_setting;

const CREW_RELEASED: &str = "crew.released";
const SETTING_CHANGED: &str = "setting.changed";
const PLUGIN_CONFIG_FACTS: [&str; 6] = [
    "plugin.installed",
    "plugin.uninstalled",
    "plugin.priority.changed",
    "plugin.connected",
    "plugin.disconnected",
    "plugin.health.changed",
];

pub struct ChatAgents {
    log: OnceCell<Arc<Log>>,
    hosts: OnceLock<Arc<Hosts>>,
    pub couriers: Couriers,
    /// Held by session while a chat moves to another harness, or to another model.
    pub switching: KeyedLocks<String>,
}

impl ChatAgents {
    pub fn new(life: Lifetime, clock: Clock) -> ChatAgents {
        ChatAgents {
            log: OnceCell::new(),
            hosts: OnceLock::new(),
            couriers: Couriers::new(life, clock),
            switching: KeyedLocks::default(),
        }
    }
}

/// What the chats of a harness open once one of them needs it.
pub fn chats(d: &Weak<Daemon>) -> Deps {
    let (hosts, log) = (d.clone(), d.clone());
    let running = |d: &Weak<Daemon>| d.upgrade().expect("a chat runs while its daemon does");
    Deps {
        hosts: Arc::new(move || {
            let d = running(&hosts);
            Box::pin(async move { Ok(d.chat_hosts()) })
        }),
        log: Arc::new(move || {
            let d = running(&log);
            Box::pin(async move { d.open_chat_log().await })
        }),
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

fn chat_log_path() -> String {
    filepath::join(&[&filepath::dir(&config::db_path()), chatlog::FILE_NAME])
}

impl Daemon {
    pub async fn open_chat_log(&self) -> Result<Arc<Log>, Error> {
        let open = || async {
            let log = files::run(|fs| Log::open(fs, &chat_log_path())).await?;
            Ok::<_, Error>(Arc::new(log))
        };
        self.chats.log.get_or_try_init(open).await.cloned()
    }

    /// The log of the chats, when one was opened.
    pub fn chat_log(&self) -> Option<Arc<Log>> {
        self.chats.log.get().cloned()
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

    /// The open chats whose log holds the conversation.
    pub async fn chats_holding(&self, conversation: &str) -> Vec<String> {
        if conversation.is_empty() || !files::run(|fs| fs.metadata(chat_log_path()).is_ok()).await {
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
            if self.store.session(&chat).await.is_some() {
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
            self.sync_chat_desired(&held.session_id).await;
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
            self.sync_chat_desired(&chat.session).await;
        }
    }

    async fn sync_all_chats_desired(&self) {
        for session in self.store.sessions("").await {
            if Kind::read(&session.kind) == Some(Kind::Chat) {
                self.sync_chat_desired(&session.id).await;
            }
        }
    }

    pub async fn sync_chat_desired(&self, session: &str) {
        if session.is_empty() || !self.session_host(session).await.is_empty() {
            return;
        }
        let Ok(chat) = self.chat_of(session).await else {
            return;
        };
        if let Err(err) = chat.sync(self.life.ctx(), session).await {
            self.logf(&format!("chat {session}: sync desired config: {err}"));
        }
    }
}
