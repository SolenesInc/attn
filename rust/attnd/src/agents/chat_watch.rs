//! The timelines that an app or a phone watches. Each comes by a courier, and the viewer names it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_foundation::protocol::{CourierFrame, FRAME_CHAT_ROWS, MAX_FRAME_ID, RequestFrame};
use attn_links::bridge::{CourierHold, CourierRequest};
use attn_machine::courier::{Message, Screen};
use attn_protocol::{
    ChatRowsMessage, ChatRowsResultMessage, ChatWatchMessage, Command, CourierAckMessage,
    CourierCloseMessage, CourierEndedEvent, SessionID,
};
use attn_rt::receive::{
    Arrival, Beside, Client, From, Holds, PartError, Recovery, Rules, everyone, in_order,
    in_order_beside, within_profile,
};
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use parking_lot::Mutex;

use super::courier::ChatRows;
use crate::daemon::websocket::{Outbound, WsClient};
use crate::daemon::{Daemon, Features};
use crate::pausepoints;

const LEFT_PROFILE: &str = "the chat is not in the selected profile";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::watch_chat,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ChatWatchMessage| {
            Box::pin(d.require_chat_in_profile(profile, &m.session_id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| {
                d.send_courier_ended(client, &m.courier, refusal.reason(), "");
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::show_chat_rows,
        Beside,
        within_profile(|d: &Daemon, profile, m: &ChatRowsMessage| {
            Box::pin(d.require_chat_in_profile(profile, &m.session_id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, m, refusal| {
                d.refuse_rows(client, &m.request_id, refusal.reason().into());
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::ack_courier,
        Holds,
        everyone("courier ack is bound to the client's own couriers"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::close_courier,
        Holds,
        everyone("courier close is bound to the client's own couriers"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.client_gone(|_, client| async move { client.chats.leave() });
    f.left_profile(|d, client| async move {
        for (id, held) in client.chats.take_outside(&client.selected_profile()) {
            held.route.close();
            d.send_courier_ended(&client, &id, LEFT_PROFILE, "");
        }
    });
}

struct Held {
    route: Arc<dyn CourierHold>,
    /// Set by the courier when it ends. The courier holds its locks then, so nothing of it may be dropped at that moment.
    ended: Arc<AtomicBool>,
    profile: String,
    session: String,
}

enum Holding {
    ViewerGone(Held),
    OutsideProfile(Held),
    Replacing(Vec<Held>),
}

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

/// The couriers of one viewer, by the names it gave them. None once the viewer has gone.
pub struct ChatWatches(Mutex<Option<HashMap<String, Held>>>);

impl Default for ChatWatches {
    fn default() -> Self {
        ChatWatches(Mutex::new(Some(HashMap::new())))
    }
}

impl ChatWatches {
    /// Tells under one lock whether the viewer has gone or left the profile, so that neither can happen in between.
    fn hold(&self, id: &str, held: Held, profile_ctx: &CancelCtx) -> Holding {
        let mut couriers = self.0.lock();
        let Some(couriers) = couriers.as_mut() else {
            return Holding::ViewerGone(held);
        };
        if profile_ctx.err().is_some() {
            return Holding::OutsideProfile(held);
        }
        let over = couriers.extract_if(|_, held| held.ended.load(Ordering::Acquire));
        let mut replaced: Vec<Held> = over.map(|(_, held)| held).collect();
        replaced.extend(couriers.insert(id.into(), held));
        Holding::Replacing(replaced)
    }

    fn route(&self, id: &str) -> Option<Arc<dyn CourierHold>> {
        let couriers = self.0.lock();
        Some(couriers.as_ref()?.get(id)?.route.clone())
    }

    fn take(&self, id: &str) -> Option<Held> {
        self.0.lock().as_mut()?.remove(id)
    }

    fn take_outside(&self, profile: &str) -> Vec<(String, Held)> {
        let mut couriers = self.0.lock();
        let Some(couriers) = couriers.as_mut() else {
            return Vec::new();
        };
        let outside: Vec<_> = couriers
            .extract_if(|_, held| held.profile != profile)
            .collect();
        let running = outside.into_iter();
        running
            .filter(|(_, held)| !held.ended.load(Ordering::Acquire))
            .collect()
    }

    pub fn leave(&self) {
        let couriers = self.0.lock().take();
        for held in couriers.into_iter().flatten() {
            held.1.route.leave();
        }
    }

    /// The chats that the viewer watches now.
    fn sessions(&self) -> Vec<String> {
        let couriers = self.0.lock();
        let held = couriers.iter().flat_map(HashMap::values);
        held.filter(|held| !held.ended.load(Ordering::Acquire))
            .map(|held| held.session.clone())
            .collect()
    }
}

/// Why no courier was opened, and whether that is because its machine is away.
struct NotCarried {
    reason: String,
    away: bool,
}

fn order(courier: &str) -> String {
    format!("courier/{courier}")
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

impl Daemon {
    /// The chats that the visible apps show.
    pub fn seen_chats(&self) -> HashSet<SessionID> {
        #[expect(
            clippy::disallowed_methods,
            reason = "it reads which chats are visible and sends nothing"
        )]
        let clients = self.hub.clients();
        let visible = clients
            .into_iter()
            .filter(|client| client.presence().sees_chats());
        visible.flat_map(|client| client.chats.sessions()).collect()
    }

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

    async fn watch_chat(self: Arc<Self>, from: From<Self>, m: ChatWatchMessage) {
        let (profile, ctx) = (from.profile, from.ctx);
        self.watch_chat_from(&from.client, Arrival { profile, ctx }, m)
            .await;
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
        if let Err(err) = self.chat_profile_for(&at.profile, &m.session_id).await {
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
        let place = self.session_place(&m.session_id).await;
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

    /// Opens the courier on the machine that runs the chat.
    async fn route_courier(
        self: &Arc<Self>,
        m: &ChatWatchMessage,
        screen: Screen,
    ) -> Result<Arc<dyn CourierHold>, NotCarried> {
        let refused = |reason: String| NotCarried {
            reason,
            away: false,
        };
        let fields = serde_json::to_value(m).map_err(|err| refused(err.to_string()))?;
        let conn = self.bridge(ChatWatchMessage::CMD, &fields).await;
        let conn = conn.map_err(|err| NotCarried {
            away: self.outpost_unreachable(&err),
            reason: err.to_string(),
        })?;
        let Some(conn) = conn else {
            let carried = self.carry_courier(&m.session_id, &m.courier, m.resume, screen);
            return Ok(Arc::new(carried.await.map_err(refused)?));
        };
        let request = CourierRequest {
            session: m.session_id.to_string(),
            courier: m.courier.clone(),
            resume: m.resume,
        };
        match conn.courier(self.life.ctx(), &request, screen).await {
            Ok(stream) => Ok(Arc::new(stream)),
            Err(err) => Err(NotCarried {
                away: err.call_rejected().is_none(),
                reason: err.to_string(),
            }),
        }
    }

    async fn ack_courier(self: Arc<Self>, from: From<Self>, m: CourierAckMessage) {
        ack_courier_of(&from.client, m.courier, m.applied).await;
    }

    async fn close_courier(self: Arc<Self>, from: From<Self>, m: CourierCloseMessage) {
        close_courier_of(&from.client, m.courier).await;
    }

    fn refuse_rows(&self, client: &Arc<WsClient>, request: &Option<String>, error: String) {
        self.send_to_client(
            client,
            &ChatRowsResultMessage {
                request_id: request.clone(),
                error,
                ..ChatRowsResultMessage::new()
            },
        );
    }

    async fn show_chat_rows(self: Arc<Self>, from: From<Self>, m: ChatRowsMessage) {
        let request = m.request_id.clone();
        match self.framed_chat_rows(&from.ctx, &from.profile, m).await {
            Ok(Some(frame)) => {
                self.send_outbound(&from.client, Outbound::Binary(frame));
            }
            Ok(None) => {}
            Err(err) => self.refuse_rows(&from.client, &request, err.to_string()),
        }
    }

    /// None when the viewer has left the profile meanwhile.
    pub async fn framed_chat_rows(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: ChatRowsMessage,
    ) -> Result<Option<Vec<u8>>, PartError> {
        let request_id = m.request_id.clone().unwrap_or_default();
        if request_id.len() > MAX_FRAME_ID {
            return Err(format!("a chat_rows request id is at most {MAX_FRAME_ID} bytes").into());
        }
        self.chat_profile_for(profile, &m.session_id).await?;
        let rows: Result<ChatRows, PartError> = self.call(ctx, m).await;
        pausepoint::at(pausepoints::CHAT_ROWS_READ).await;
        if ctx.err().is_some() {
            return Ok(None);
        }
        let body = &rows?.page[..];
        let frame = RequestFrame { request_id, body };
        Ok(Some(frame.encode(FRAME_CHAT_ROWS)?))
    }
}
