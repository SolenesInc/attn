use std::collections::{HashMap, HashSet};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use attn_rt::{CancelCtx, CancelGuard, ClientQueue, KeyedOrder};
use attn_store::ArrangementCursor;
use parking_lot::Mutex;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::CancellationToken;

use crate::agents::chat_watch::ChatWatches;
use crate::desktops_files::desktop_tile_content::DocumentTile;
use crate::garden::push::ClientGarden;
use crate::machines::app_relay::AppRelay;
use crate::monitor::presence::ClientPresence;
use crate::terminals::terminal_stream::TerminalStream;

pub enum Outbound {
    Text(String),
    Binary(Vec<u8>),
}

pub struct Identity {
    pub said_hello: bool,
    pub kind: String,
    pub capabilities: HashSet<String>,
    pub trusted: bool,
    /// The process of the app, or 0.
    pub pid: i32,
    pub profile_id: String,
    pub profile_ctx: CancelCtx,
    pub profile_cancel: Option<CancelGuard>,
    pub left: bool,
}

#[derive(Default)]
pub struct Arrangements {
    pub held: usize,
    pub missed: bool,
    pub print: [u8; 32],
    pub cursor: ArrangementCursor,
    /// The tiles whose documents the client gets.
    pub shown: Vec<DocumentTile>,
}

pub struct WsClient {
    pub id: u64,
    pub queue: ClientQueue<Outbound>,
    pub close_status: Mutex<Option<(CloseCode, String)>>,
    pub hang_up: CancellationToken,
    pub aborted: CancellationToken,
    pub written: CancellationToken,
    pub writing: AtomicBool,
    pub stopped_sending: AtomicBool,
    pub raw: Mutex<Option<OwnedFd>>,
    /// None for an app of this machine.
    pub relay: Option<Arc<AppRelay>>,
    /// Whether the app came for this machine itself, not for a profile of its home.
    pub machine_link: bool,
    /// The page that opened the connection, or empty for an app of its own.
    pub web_origin: String,
    pub identity: Mutex<Identity>,
    pub attached: Mutex<HashMap<String, Arc<TerminalStream>>>,
    pub terminal_order: KeyedOrder<String>,
    pub chats: ChatWatches,
    pub arrangements: Mutex<Arrangements>,
    /// The print of each snapshot `only_news` that the client was sent since its first screen.
    pub told: Mutex<HashMap<&'static str, [u8; 32]>>,
    pub presence: Mutex<ClientPresence>,
    /// Cancelled once nothing more is read from the client.
    pub gone: CancellationToken,
    pub garden: ClientGarden,
    pub stages: Stages,
}

/// The parts of the command that runs, with the end of each, for the log of one that took long.
#[derive(Default)]
pub struct Stages(pub Mutex<Vec<(&'static str, Instant)>>);

impl WsClient {
    pub fn close_send_channel_with_status(&self, code: CloseCode, reason: &str) -> bool {
        self.close_status
            .lock()
            .get_or_insert_with(|| (code, reason.to_string()));
        self.queue.close()
    }

    /// The profile and the context its commands run in, read together so that neither is another profile's.
    pub fn profile_scope(&self) -> (String, CancelCtx) {
        let identity = self.identity.lock();
        (identity.profile_id.clone(), identity.profile_ctx.clone())
    }
}

#[derive(Default)]
pub struct Hub {
    pub clients: HashMap<u64, Arc<WsClient>>,
    pub connections: HashMap<u64, Arc<WsClient>>,
}

#[derive(Default)]
pub struct WsHub(pub Mutex<Hub>);
