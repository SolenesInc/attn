use std::sync::atomic::AtomicBool;

use attn_links::bridge::Conn;
use attn_rt::{CancelCtx, CancelGuard, Lifetime};
use parking_lot::Mutex;
use tokio::sync::watch;

pub struct BridgeSession {
    pub life: Lifetime,
    pub conn: Conn,
    pub host: String,
    pub parent: CancelCtx,
    pub ctx: CancelCtx,
    pub cancel: CancelGuard,
    pub closed: Mutex<bool>,
    pub started: watch::Sender<usize>,
    pub recovered: AtomicBool,
}
