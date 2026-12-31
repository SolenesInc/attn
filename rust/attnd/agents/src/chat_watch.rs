//! The timelines that an app or a phone watches. Each comes by a courier, and the viewer names it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_foundation::protocol::{FRAME_CHAT_ROWS, MAX_FRAME_ID, RequestFrame};
use attn_links::bridge::{CourierHold, CourierRequest};
use attn_machine::courier::{Screen, deflate};
use attn_protocol::{
    ChatFileDiff, ChatPointFiles, ChatRowsMessage, ChatRowsResultMessage, ChatTree,
    ChatWatchMessage, Command, CourierAckMessage, CourierCloseMessage, SessionID,
};
use attn_rt::receive::{
    Arrival, Beside, From, Holds, PartError, Recovery, Rules, everyone, within_profile,
};
use attn_rt::{CancelCtx, pausepoint};
use serde::Serialize;

use crate::prelude::*;
use attnd_api::agents::chat_watch::{ack_courier_of, close_courier_of};
use attnd_base::agents::chat_page::PageAsked;
use attnd_base::agents::chat_watch::{LEFT_PROFILE, NotCarried};
use attnd_base::agents::courier::ChatRows;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::agents::chat_watch::{ChatWatches, Held};
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::{Outbound, WsClient};

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::watch_chat,
        Holds,
        within_profile(|d: &Daemon, profile, m: &ChatWatchMessage| {
            Box::pin(d.require_chat_in_profile(profile, m.session_id.as_str()))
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
            Box::pin(d.require_chat_in_profile(profile, m.session_id.as_str()))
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

#[methods]
impl ChatWatches {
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

    /// The chats that the viewer watches now.
    fn sessions(&self) -> Vec<SessionID> {
        let couriers = self.0.lock();
        let held = couriers.iter().flat_map(HashMap::values);
        held.filter(|held| !held.ended.load(Ordering::Acquire))
            .map(|held| SessionID::new(&held.session))
            .collect()
    }
}

#[methods]
impl Daemon {
    /// The chats that the visible apps and the connected phones show. A phone app out of view is not connected.
    pub fn seen_chats(&self) -> HashSet<SessionID> {
        #[expect(
            clippy::disallowed_methods,
            reason = "it reads which chats are visible and sends nothing"
        )]
        let clients = self.hub.clients();
        let visible = clients
            .into_iter()
            .filter(|client| client.presence().sees_chats());
        let apps = visible.flat_map(|client| client.chats.sessions());
        let phones = self.phones.conns.0.lock();
        let phones = phones.iter().flat_map(|phone| phone.chats.sessions());
        apps.chain(phones).collect()
    }

    async fn watch_chat(self: Arc<Self>, from: From<Self>, m: ChatWatchMessage) {
        let (profile, ctx) = (from.profile, from.ctx);
        self.watch_chat_from(&from.client, Arrival { profile, ctx }, m)
            .await;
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
            let carried = self.carry_courier(m.session_id.as_str(), &m.courier, m.resume, screen);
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

    pub(crate) fn refuse_rows(
        &self,
        client: &Arc<WsClient>,
        request: &Option<String>,
        error: String,
    ) {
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
        match self
            .framed_chat_page(&from.ctx, &from.profile, PageAsked::Rows(m))
            .await
        {
            Ok(Some(frame)) => {
                self.send_outbound(&from.client, Outbound::Binary(frame));
            }
            Ok(None) => {}
            Err(err) => self.refuse_rows(&from.client, &request, err.to_string()),
        }
    }

    /// Answers a read whose request always has an id.
    pub(crate) async fn show_chat_page(self: &Arc<Self>, from: &From<Self>, asked: PageAsked) {
        let request = Some(asked.request().to_string());
        match self.framed_chat_page(&from.ctx, &from.profile, asked).await {
            Ok(Some(frame)) => {
                self.send_outbound(&from.client, Outbound::Binary(frame));
            }
            Ok(None) => {}
            Err(err) => self.refuse_rows(&from.client, &request, err.to_string()),
        }
    }

    /// None when the viewer has left the profile meanwhile.
    pub async fn framed_chat_page(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        asked: PageAsked,
    ) -> Result<Option<Vec<u8>>, PartError> {
        let request_id = asked.request().to_string();
        if request_id.len() > MAX_FRAME_ID {
            let command = asked.command();
            return Err(format!("a {command} request id is at most {MAX_FRAME_ID} bytes").into());
        }
        self.chat_profile_for(profile, asked.session()).await?;
        let page = self.read_chat_page(ctx, asked).await;
        pausepoint::at(pausepoints::CHAT_ROWS_READ).await;
        if ctx.err().is_some() {
            return Ok(None);
        }
        let body = &page?[..];
        let frame = RequestFrame { request_id, body };
        Ok(Some(frame.encode(FRAME_CHAT_ROWS)?))
    }

    async fn read_chat_page(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: PageAsked,
    ) -> Result<Vec<u8>, PartError> {
        match asked {
            PageAsked::Rows(m) => {
                let rows: ChatRows = self.call(ctx, m).await?;
                Ok(rows.page)
            }
            PageAsked::Tree(m) => deflated::<ChatTree>(&self.call(ctx, m).await?),
            PageAsked::Files(m) => deflated::<ChatPointFiles>(&self.call(ctx, m).await?),
            PageAsked::FileDiff(m) => deflated::<ChatFileDiff>(&self.call(ctx, m).await?),
        }
    }
}

fn deflated<T: Serialize>(page: &T) -> Result<Vec<u8>, PartError> {
    let page = serde_json::to_vec(page).map_err(|err| err.to_string())?;
    Ok(deflate(&page))
}
