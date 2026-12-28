use std::sync::Arc;

use attn_links::homegateway::*;
use attn_protocol::CourierEndedEvent;
use attn_rt::BoxFuture;
use serde::Serialize;

use crate::agents::chat_watch::ChatViewer;
use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::frame_of;
use attnd_macros::methods;
use attnd_state::agents::chat_watch::ChatWatches;
use attnd_state::daemon::Daemon;
use attnd_state::phones::home_gateway::PhoneConn;

impl ChatViewer for PhoneConn {
    fn chats(&self) -> &ChatWatches {
        &self.chats
    }

    fn send_courier_frame(self: &Arc<Self>, _: &Daemon, frame: Vec<u8>) {
        self.chat_queue.add(frame);
    }

    fn send_courier_event(self: &Arc<Self>, d: &Daemon, ended: CourierEndedEvent) {
        let ended = HomeGatewayCourierEnded {
            courier: ended.courier,
            reason: ended.reason,
            outpost: ended.outpost,
            ..HomeGatewayCourierEnded::new()
        };
        d.queue_for_phone(self, &ended);
    }

    fn chat_opened(self: &Arc<Self>, d: &Arc<Daemon>) -> BoxFuture<()> {
        let d = d.clone();
        Box::pin(async move { d.settle_seen_bot_chats().await })
    }
}

#[methods]
impl Daemon {
    fn queue_for_phone(&self, conn: &PhoneConn, message: &impl Serialize) {
        match frame_of(message) {
            Ok(frame) => conn.chat_queue.add(frame),
            Err(err) => self.logf(&format!("Home Gateway: phone {}: {err}", conn.phone.id)),
        }
    }
}
