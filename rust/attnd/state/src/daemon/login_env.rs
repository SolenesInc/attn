use std::sync::{Arc, OnceLock};

use attn_rt::Lifetime;
use attn_rt::bus::Logf;
use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// One run of the login shell, once it ended. When it failed, `env` is the daemon's own, which the shell started with.
#[derive(Clone, Default)]
pub struct Answer {
    pub shell: String,
    pub env: Vec<String>,
    pub err: Option<String>,
}

#[derive(Default)]
pub struct Capture {
    pub done: CancellationToken,
    pub answer: OnceLock<Answer>,
}

#[derive(Default)]
pub struct Captures {
    pub running: Option<Arc<Capture>>,
    pub latest: Option<Arc<Capture>>,
}

pub struct LoginEnv {
    pub life: Lifetime,
    pub log: Logf,
    pub settled: Notify,
    pub plugins_had_their_time: CancellationToken,
    pub captures: Mutex<Captures>,
}
