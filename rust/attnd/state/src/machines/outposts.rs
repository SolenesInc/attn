use std::collections::HashMap;
use std::sync::Arc;

use attn_links::bridge::{Conn, Error, Pin};
use attn_protocol::{OutpostNotebook, OutpostState, OutpostUpdate, SessionID};
use attn_rt::{CancelCtx, CancelGuard};
use parking_lot::Mutex;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::machines::bridge_session::BridgeSession;

#[derive(Clone)]
pub struct DialView {
    pub state: OutpostState,
    pub since: String,
    pub build: String,
    pub host_missing: bool,
    pub last_error: Option<Error>,
    pub last_error_at: String,
    pub connectable: bool,
    pub notebook: Option<OutpostNotebook>,
    pub platform: String,
    pub session: Option<Arc<BridgeSession>>,
    pub command: Option<SessionID>,
    /// How often the machine has answered this dial that its daemon still starts.
    pub still_starting: u64,
}

/// The work that keeps the bridge to one outpost.
pub struct Dial {
    pub ctx: CancelCtx,
    pub cancel: CancelGuard,
    pub done: CancellationToken,
    /// Tells how the terminal in which a person connects ended.
    pub command_exit: mpsc::Sender<i32>,
    pub view: Mutex<DialView>,
}

/// One install on an outpost, or its first pairing.
pub struct Push {
    pub ctx: CancelCtx,
    pub cancel: Cancels,
    pub done: CancellationToken,
    pub started: Instant,
    pub view: Mutex<PushView>,
}

pub enum Cancels {
    Install(CancelGuard),
    /// A first pairing is a part of its dial, so the two end together.
    Pairing(Arc<Dial>),
}

#[derive(Clone)]
pub struct PushView {
    pub id: String,
    pub state: OutpostUpdate,
    pub running: bool,
    pub install_failed: bool,
}

/// What a machine that dialed this home came with.
pub struct Arrival {
    pub dialed: Result<Conn, Error>,
    pub seen: Option<Pin>,
    /// Cancelled once the bridge is the one in use, which lets the peer's channels in.
    pub recorded: CancellationToken,
}

/// The newest arrival of one machine that its dial has not taken.
#[derive(Default)]
pub struct Arrivals {
    pub newest: Mutex<Option<Arrival>>,
    pub came: Notify,
}

#[derive(Default)]
pub struct Known {
    pub dials: HashMap<String, Arc<Dial>>,
    pub pushes: HashMap<String, Arc<Push>>,
    pub arrivals: HashMap<String, Arc<Arrivals>>,
}

pub struct Outposts {
    /// One change of the list of outposts at a time, from its first read to its last write.
    pub actions: tokio::sync::Mutex<()>,
    /// Held from the read of an outpost's unfinished connection terminals until its dial waits for them, and while the
    /// end of one looks for that dial. Without it an end between the two is lost, and the dial waits for good.
    pub commands: tokio::sync::Mutex<()>,
    pub known: Mutex<Known>,
    pub changed: watch::Sender<()>,
}

impl Default for Outposts {
    fn default() -> Outposts {
        Outposts {
            actions: Default::default(),
            commands: Default::default(),
            known: Default::default(),
            changed: watch::Sender::new(()),
        }
    }
}
