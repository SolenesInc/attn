use std::collections::HashMap;
use std::sync::Arc;

use attn_network::cloudlink::Link;
use attn_rt::CancelGuard;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::phones::home_gateway::HomeGatewayConns;
use crate::phones::phone_push::PhonePushes;
use crate::phones::senders::SenderPairings;

/// What the daemon keeps of its phones in memory.
#[derive(Default)]
pub struct Phones {
    /// Held while the link to Attn Cloud starts or stops.
    pub configuring: tokio::sync::Mutex<()>,
    /// Held while the link starts, so that who asks for it then waits for it.
    pub starting: tokio::sync::Mutex<()>,
    pub linked: Mutex<Linked>,
    pub conns: HomeGatewayConns,
    pub senders: SenderPairings,
    pub harness_logo_pngs: Mutex<HashMap<String, Result<String, String>>>,
}

#[derive(Default)]
pub struct Linked {
    pub running: Option<Running>,
    pub why_unlinked: String,
}

pub struct Running {
    pub link: Arc<Link>,
    pub pushes: Arc<PhonePushes>,
    pub stop: CancelGuard,
    /// Closed once the link has ended.
    pub ended: oneshot::Receiver<()>,
}
