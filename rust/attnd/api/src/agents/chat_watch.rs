use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_foundation::protocol::{CourierFrame, MAX_FRAME_ID};
use attn_machine::courier::{Message, Screen};
use attn_protocol::{ChatWatchMessage, CourierEndedEvent};
use attn_rt::receive::{Arrival, Client, in_order, in_order_beside};
use attn_rt::{BoxFuture, CancelCtx, pausepoint};

use crate::prelude::*;
use attnd_base::agents::chat_watch::{Holding, LEFT_PROFILE, order};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::agents::chat_watch::{ChatWatches, Held};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::{Outbound, WsClient};

/// A window of the app, or a phone.
pub trait ChatViewer: Client {
    fn chats(&self) -> &ChatWatches;

    fn send_courier_frame(self: &Arc<Self>, d: &Daemon, frame: Vec<u8>);

    fn send_courier_event(self: &Arc<Self>, d: &Daemon, ended: CourierEndedEvent);

    /// The viewer watches one chat more.
    fn chat_opened(self: &Arc<Self>, d: &Arc<Daemon>) -> BoxFuture<()>;
}

impl ChatViewer for WsClient {
    fn chats(&self) -> &ChatWatches {
        &self.chats
    }

    fn send_courier_frame(self: &Arc<Self>, d: &Daemon, frame: Vec<u8>) {
        d.send_outbound(self, Outbound::Binary(frame));
    }

    fn send_courier_event(self: &Arc<Self>, d: &Daemon, ended: CourierEndedEvent) {
        d.send_to_client(self, &ended);
    }

    fn chat_opened(self: &Arc<Self>, d: &Arc<Daemon>) -> BoxFuture<()> {
        let d = d.clone();
        Box::pin(async move { d.settle_seen_bot_chats().await })
    }
}

pub async fn ack_courier_of<V: ChatViewer>(viewer: &Arc<V>, courier: String, applied: i64) {
    let client = viewer.clone();
    in_order(viewer, &order(&courier), async move {
        if let Some(route) = client.chats().route(&courier) {
            route.ack(applied);
        }
    })
    .await;
}

pub async fn close_courier_of<V: ChatViewer>(viewer: &Arc<V>, courier: String) {
    let client = viewer.clone();
    in_order(viewer, &order(&courier), async move {
        if let Some(held) = client.chats().take(&courier) {
            held.route.close();
        }
    })
    .await;
}

#[methods]
impl Daemon {
    fn send_courier_ended<V: ChatViewer>(
        &self,
        viewer: &Arc<V>,
        id: &str,
        reason: &str,
        outpost: &str,
    ) {
        let ended = CourierEndedEvent {
            courier: id.into(),
            reason: reason.into(),
            outpost: Some(outpost.to_string()).filter(|outpost| !outpost.is_empty()),
            ..CourierEndedEvent::new()
        };
        viewer.send_courier_event(self, ended);
    }

    pub async fn watch_chat_from<V: ChatViewer>(
        self: &Arc<Self>,
        client: &Arc<V>,
        at: Arrival,
        m: ChatWatchMessage,
    ) {
        if m.courier.len() > MAX_FRAME_ID {
            let reason = format!("a courier id is at most {MAX_FRAME_ID} bytes");
            return self.send_courier_ended(client, &m.courier, &reason, "");
        }
        if let Err(err) = self
            .chat_profile_for(&at.profile, m.session_id.as_str())
            .await
        {
            return self.send_courier_ended(client, &m.courier, &err.to_string(), "");
        }
        let (d, viewer, order) = (self.clone(), client.clone(), order(&m.courier));
        let open = async move { d.open_courier(&viewer, at, m).await };
        in_order_beside(&self.life, client, &order, open).await;
    }

    /// Where the courier of a chat sends: to the viewer while it stays in the profile.
    fn courier_screen<V: ChatViewer>(
        self: &Arc<Self>,
        client: &Arc<V>,
        within: &CancelCtx,
        id: &str,
        outpost: &str,
        ended: &Arc<AtomicBool>,
    ) -> Screen {
        let (daemon, viewer) = (Arc::downgrade(self), Arc::downgrade(client));
        let (d, client) = (daemon.clone(), viewer.clone());
        let (ctx, courier) = (within.clone(), id.to_string());
        let send = move |message: Message| {
            let (Some(d), Some(client)) = (d.upgrade(), client.upgrade()) else {
                return;
            };
            if ctx.err().is_some() {
                return;
            }
            let frame = CourierFrame {
                courier: courier.clone(),
                n: message.n as u32,
                fresh: message.fresh,
                load: &message.deflated,
            };
            match frame.encode() {
                Ok(frame) => client.send_courier_frame(&d, frame),
                Err(err) => d.logf(&format!("courier {courier}: {err}")),
            }
        };
        let over = |outpost: &str| -> Box<dyn Fn(&str) + Send + Sync> {
            let (d, client) = (daemon.clone(), viewer.clone());
            let (ctx, ended) = (within.clone(), ended.clone());
            let (courier, outpost) = (id.to_string(), outpost.to_string());
            Box::new(move |reason| {
                ended.store(true, Ordering::Release);
                if let (Some(d), Some(client)) = (d.upgrade(), client.upgrade())
                    && ctx.err().is_none()
                {
                    d.send_courier_ended(&client, &courier, reason, &outpost);
                }
            })
        };
        Screen {
            send: Box::new(send),
            end: over(""),
            lost: over(outpost),
        }
    }

    async fn open_courier<V: ChatViewer>(
        self: Arc<Self>,
        client: &Arc<V>,
        at: Arrival,
        m: ChatWatchMessage,
    ) {
        let id = &m.courier;
        let place = self.session_place(m.session_id.as_str()).await;
        let outpost = place.outpost();
        let ended = Arc::<AtomicBool>::default();
        let screen = self.courier_screen(client, &at.ctx, id, outpost, &ended);
        let route = match self.route_courier(&m, screen).await {
            Ok(route) => route,
            Err(_) if at.ctx.err().is_some() => {
                return self.send_courier_ended(client, id, LEFT_PROFILE, "");
            }
            Err(err) => {
                let outpost = if err.away { outpost } else { "" };
                return self.send_courier_ended(client, id, &err.reason, outpost);
            }
        };
        pausepoint::at(pausepoints::CHAT_WATCH_CARRIED).await;
        let held = Held {
            route,
            ended,
            profile: at.profile,
            session: m.session_id.to_string(),
        };
        match client.chats().hold(id, held, &at.ctx) {
            Holding::ViewerGone(held) => held.route.leave(),
            Holding::OutsideProfile(held) => {
                held.route.close();
                self.send_courier_ended(client, id, LEFT_PROFILE, "");
            }
            Holding::Replacing(replaced) => {
                client.chat_opened(&self).await;
                for held in replaced {
                    held.route.leave();
                }
            }
        }
    }
}
