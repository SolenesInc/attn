use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_harness::harness::Kind;
use attn_protocol::SessionID;
use attn_rt::bus::HoldToken;
use attn_rt::clock::FuncTimer;
use attn_session_monitor::{Monitor, Registry, View};
use parking_lot::{Mutex, RwLock};
use tokio::sync::watch;

/// A session's monitor, or the views of one on another machine, and what the home applied and saved of them.
pub struct Binding {
    pub copied: bool,
    pub monitor: Option<Arc<Monitor>>,
    /// The gate that commits pass one at a time, with what it orders.
    pub committed: tokio::sync::Mutex<Committed>,
}

pub struct Committed {
    pub applied: View,
    pub saved: View,
}

/// What Go keeps of a binding under the index's lock.
pub struct Bound {
    pub binding: Arc<Binding>,
    pub catch_up: Option<(u64, FuncTimer)>,
    pub retry_delay: Duration,
    pub replaced: Vec<String>,
}

pub struct CommittedFacts {
    pub epoch: String,
    pub revision: u64,
    pub names: Vec<String>,
    pub hold: Option<HoldToken>,
}

/// None of its parking_lot locks is held while a monitor's is asked for.
pub struct Index {
    /// Held while a monitor starts, so that it gets the policy of the settings as they are.
    pub policy: tokio::sync::Mutex<()>,
    /// Held to read while a view from another machine is applied, and to write when its connection is given up.
    pub outpost_apply: tokio::sync::RwLock<()>,
    pub registry: OnceLock<Arc<Registry>>,
    pub views_changed: watch::Sender<()>,
    pub sessions: Mutex<HashMap<SessionID, Bound>>,
    pub committed_facts: Mutex<HashMap<SessionID, Vec<CommittedFacts>>>,
    pub snapshots: RwLock<HashMap<SessionID, View>>,
    /// What a monitor's host answers from under the monitor's lock, where Go reads the store.
    pub kinds: Mutex<HashMap<SessionID, Kind>>,
    pub timers: AtomicU64,
}

impl Default for Index {
    fn default() -> Index {
        Index {
            policy: tokio::sync::Mutex::default(),
            outpost_apply: tokio::sync::RwLock::default(),
            registry: OnceLock::new(),
            views_changed: watch::Sender::new(()),
            sessions: Mutex::default(),
            committed_facts: Mutex::default(),
            snapshots: RwLock::default(),
            kinds: Mutex::default(),
            timers: AtomicU64::new(0),
        }
    }
}
