use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_store::SessionExitScreen;
use parking_lot::Mutex;
use tokio::sync::watch;

/// How a start that somebody waits for went.
#[derive(Clone, Debug)]
pub enum LaunchOutcome {
    Started(SystemTime),
    Exited(SessionExitScreen),
    /// The agent's terminal could not be started again.
    RelaunchFailed {
        exit: SessionExitScreen,
        why: String,
    },
    /// The agent is up, but said nothing.
    Unconfirmed(String),
}

pub type Settled = watch::Sender<Option<LaunchOutcome>>;

pub struct LaunchWatch(pub Arc<Settled>);

#[derive(Default)]
pub struct LaunchWatches {
    pub waiting: Mutex<HashMap<String, Arc<Settled>>>,
    pub recovered: Mutex<HashMap<String, LaunchWatch>>,
}
