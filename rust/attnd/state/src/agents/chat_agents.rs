use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use attn_harness::chatlog::Log;
use attn_harness::harness::SessionID;
use attn_machine::courier::Couriers;
use attn_ptyhost::harnesshost::Hosts;
use attn_rt::KeyedLocks;
use parking_lot::Mutex;
use tokio::sync::OnceCell;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningChatAgent {
    pub session: SessionID,
    pub pid: i32,
    pub host_pid: i32,
}

pub struct ChatAgents {
    pub log: OnceCell<Arc<Log>>,
    pub hosts: OnceLock<Arc<Hosts>>,
    pub running_agents: Mutex<HashMap<String, RunningChatAgent>>,
    pub couriers: Couriers,
    /// Taken by session for each pick of what a chat runs on, before it reads where the chat is, and kept by the switch that
    /// comes of it until that is over.
    pub picking: KeyedLocks<String>,
    /// Held by session while a chat moves to another harness, or to another model.
    pub switching: KeyedLocks<String>,
}
