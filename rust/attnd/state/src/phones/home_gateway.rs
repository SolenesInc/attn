use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use attn_foundation::who::Actor;
use attn_network::cloudlink::{PushKey, Stream};
use attn_rt::CancelCtx;
use attn_rt::keyed::KeyedOrder;
use attn_rt::receive::{Arrival, Client};
use parking_lot::Mutex;
use tokio::sync::{Notify, mpsc};

use crate::agents::chat_watch::ChatWatches;
use crate::desktops_files::home_gateway_files::PhoneFiles;
use crate::phones::home_gateway_cards::{CardResult, PhoneCards};
use crate::phones::home_gateway_chat::PhoneQueue;
use crate::phones::home_gateway_surfaces::SurfaceResult;
use crate::phones::home_gateway_terminal::PhoneTerminals;
use crate::phones::home_gateway_watches::PhoneWatches;
use crate::terminals::pty_size_owner::ClientId;

pub struct HomeGatewayPhone {
    pub id: String,
    pub profile_id: String,
    pub push_key: PushKey,
}

/// The connection of a phone through the Home Gateway.
pub struct PhoneConn {
    /// Ends when the phone leaves.
    pub ctx: CancelCtx,
    pub files: PhoneFiles,
    pub id: ClientId,
    pub phone: HomeGatewayPhone,
    pub caller: Actor,
    pub stream: Stream,
    /// Keeps the parts of one message together.
    pub sending: tokio::sync::Mutex<()>,
    pub api: OnceLock<i64>,
    pub changed: Notify,
    pub garden_changed: Notify,
    pub seeds_changed: Notify,
    pub changed_seeds: Mutex<BTreeSet<String>>,
    pub drafts_changed: Notify,
    pub changed_drafts: Mutex<BTreeSet<String>>,
    pub pinged: Notify,
    pub artifacts: PhoneWatches,
    pub surfaces: PhoneWatches,
    pub surface_results: mpsc::UnboundedSender<SurfaceResult>,
    pub cards: PhoneCards,
    pub card_results: mpsc::UnboundedSender<CardResult>,
    pub terminals: PhoneTerminals,
    pub order: KeyedOrder<String>,
    pub chats: ChatWatches,
    pub chat_queue: PhoneQueue,
}

#[derive(Default)]
pub struct HomeGatewayConns(pub Mutex<Vec<Arc<PhoneConn>>>);

impl Client for PhoneConn {
    fn announced(&self) -> bool {
        true
    }

    fn arrival(&self) -> Arrival {
        Arrival {
            profile: self.phone.profile_id.clone(),
            ctx: self.ctx.clone(),
        }
    }

    fn order(&self) -> &KeyedOrder<String> {
        &self.order
    }
}
