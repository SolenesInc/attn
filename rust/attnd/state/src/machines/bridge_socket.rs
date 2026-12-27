use std::sync::Arc;

use attn_links::bridge::{Conn, Error};
use attn_rt::{CancelCtx, CancelGuard};
use parking_lot::Mutex;
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use crate::machines::bridge_session::BridgeSession;

/// One run of the socket on which homes come in.
pub struct Listener {
    pub ctx: CancelCtx,
    pub cancel: CancelGuard,
}

/// The work that keeps this machine in touch with a home that cannot dial it.
pub struct HomeDial {
    pub destination: String,
    /// The name under which this machine joins. None once the home knows it.
    pub joining: Mutex<Option<String>>,
    pub ctx: CancelCtx,
    pub cancel: CancelGuard,
    pub done: CancellationToken,
    pub retry: Notify,
    pub outcome: watch::Sender<Option<Result<(), Error>>>,
}

/// What a client is told of the bridge to the home.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeState {
    pub state: String,
    pub last_error: String,
    /// The reason word of a home that refused this machine.
    pub refusal: String,
    pub error_kind: String,
}

#[derive(Default)]
pub struct Bridges {
    pub listener: Option<Arc<Listener>>,
    pub current: Option<Arc<BridgeSession>>,
    /// One for each bridge that has not ended.
    pub sessions: Vec<Arc<BridgeSession>>,
    /// What each new bridge took the place of, until that has ended.
    pub superseded: Vec<(Conn, Arc<BridgeSession>)>,
    pub dial: Option<Arc<HomeDial>>,
    pub shown: HomeState,
}

pub struct Outpost {
    pub bridges: Mutex<Bridges>,
    pub changed: watch::Sender<()>,
    /// Held from reading or writing the record of the enrollment until the daemon has taken it.
    pub recording: tokio::sync::Mutex<()>,
}

impl Default for Outpost {
    fn default() -> Outpost {
        Outpost {
            bridges: Default::default(),
            changed: watch::Sender::new(()),
            recording: Default::default(),
        }
    }
}
