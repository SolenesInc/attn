use std::sync::{Arc, OnceLock};

use attn_harness::chatlog::Log;
use attn_machine::courier::Couriers;
use attn_ptyhost::harnesshost::Hosts;
use attn_rt::KeyedLocks;
use tokio::sync::OnceCell;

pub struct ChatAgents {
    pub log: OnceCell<Arc<Log>>,
    pub hosts: OnceLock<Arc<Hosts>>,
    pub couriers: Couriers,
    /// Held by session while a chat moves to another harness, or to another model.
    pub switching: KeyedLocks<String>,
}
