pub mod app_requests;
pub mod awaited;
pub mod commands;
pub mod daemon_run;
pub mod enrollment;
pub mod features;
pub mod home_role;
pub mod job_queue;
pub mod login_env;
pub mod recovery;
pub mod shared_call;
pub mod steps;
pub mod websocket;

use std::fs::File;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_foundation::command::Layer;
use attn_foundation::logging::Logger;
use attn_machine::daemonctl::HarnessListeners;
use attn_network::enrollment::Status;
use attn_rt::bus::{Bus, Subscription};
use attn_rt::docstore::DocStore;
use attn_rt::snapshots::Snapshots;
use attn_rt::{Clock, Lifetime};
use attn_store::{Secrets, Store};
use attn_terminals::ptybackend::WorkerBackend;
use parking_lot::Mutex;
use tokio::net::UnixListener;

use crate::agents::Agents;
use crate::agents::chat_agents::ChatAgents;
use crate::asks::Asks;
use crate::conversations::Conversations;
use crate::crew::Crew;
use crate::daemon::features::Features;
use crate::delegation::Delegation;
use crate::desktops_files::DesktopsFiles;
use crate::machines::Machines;
use crate::modules::Modules;
use crate::monitor::Monitors;
use crate::phones::pairing::Phones;
use crate::plugins::Plugins;
use crate::repositories::Repositories;
use crate::sessions::Sessions;
use crate::terminals::registry::Terminals;

pub const STOPPING: &str = "the daemon is stopping; retry once it is back";

// SAFETY: is_shared checks each field. Without the impls rustc proves the same again for each future that holds a Daemon:
// 196 s for this crate, against 136 s (landing-runner, quiet, debug, 2026-12-27).
macro_rules! shared_between_threads {
    (pub struct $name:ident { $($(#[$about:meta])* $access:vis $field:ident: $held:ty,)* }) => {
        pub struct $name { $($(#[$about])* $access $field: $held,)* }
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
        const _: () = {
            const fn is_shared<T: Send + Sync>() {}
            $(is_shared::<$held>();)*
        };
    };
}

shared_between_threads! {
pub struct Daemon {
    /// The folder of the socket, and of what belongs to the daemon that serves it.
    pub data_root: PathBuf,
    /// attn's data folder. ATTN_SOCKET_PATH can put the socket, and so data_root, in another.
    pub data_dir: PathBuf,
    pub clock: Clock,
    pub life: Lifetime,
    pub store: Store,
    pub secrets: Secrets,
    pub home_name: String,
    pub bus: Arc<Bus>,
    pub documents: Arc<DocStore>,
    pub open_documents: crate::documents::OpenDocuments,
    pub features: Features,
    pub home: crate::home::Home,
    pub catalog: Layer,
    pub role: home_role::HomeRole,
    pub enrollment: Mutex<Status>,
    pub jobs: job_queue::JobQueue,
    pub pin_episodes: Mutex<attn_rt::bus::PinEpisodes>,
    pub warnings: Mutex<Vec<attn_protocol::DaemonWarning>>,
    pub listeners: Mutex<Vec<Subscription>>,
    pub backend: Arc<WorkerBackend>,
    pub client_token: String,
    pub daemon_instance_id: String,
    pub started_at: SystemTime,
    pub ws_port: String,
    /// Where it serves HTTP, once it does. The port of the settings can be 0, for any that is free.
    pub http_address: OnceLock<SocketAddr>,
    pub harness_listeners: HarnessListeners,
    pub debug_logging: bool,
    pub hub: websocket::WsHub,
    pub terminals: Terminals,
    pub sessions: Sessions,
    pub asks: Asks,
    pub conversations: Conversations,
    pub phones: Phones,
    pub crew: Crew,
    pub modules: Modules,
    pub chats: ChatAgents,
    pub monitors: Monitors,
    pub plugins: Plugins,
    pub repositories: Repositories,
    pub delegation: Delegation,
    pub desktops_files: DesktopsFiles,
    pub machines: Machines,
    pub agents: Agents,
    pub garden: crate::garden::Garden,
    pub snapshots: Snapshots,
    pub recovery: Mutex<recovery::Recovery>,
    pub login_env: Arc<login_env::LoginEnv>,
    pub run: OnceLock<daemon_run::Run>,
    pub last_backup_at: Mutex<Option<SystemTime>>,
    /// What serves connections and processes. It never ends.
    pub transports: Lifetime,
    /// Listens from before the app can connect, so that a command sent meanwhile waits instead of failing.
    pub unserved_socket: Mutex<Option<UnixListener>>,
    pub started: AtomicBool,
    pub log: Arc<Logger>,
    pub pid_file: File,
}
}
