//! A chat on the machine that runs it: which adapter has it, its timeline and its rows.

use std::sync::Arc;

use attn_harness::harness::{ChatAdapter, NoChat, RowsQuery};
use attn_links::bridge::{COURIER_CHANNEL, Conn, CourierRequest, NewChannel};
use attn_machine::courier::{Channel, Screen, deflate};
use attn_protocol::{ChatRowsMessage, SessionID};
use attn_rt::CancelCtx;
use attn_rt::receive::{Denied, PartError};

use crate::prelude::*;
use attnd_base::agents::courier::ChatRows;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{End, Features};

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::read_chat_rows);
    f.bridge_channel(
        End::Outpost,
        COURIER_CHANNEL,
        |d, conn, incoming| async move {
            d.serve_courier_of_home(&conn, incoming);
        },
    );
}

const STOPPING: &str = "the daemon is stopping; retry once it is back";

#[methods]
impl Daemon {
    pub async fn require_chat_in_profile(
        &self,
        selected: &str,
        session: &str,
    ) -> Result<(), Denied> {
        let own = self.require_session_in_profile(selected, session).await;
        own.map_err(|_| Denied {
            reason: NoChat(SessionID::new(session)).to_string(),
            refusal: None,
        })
    }

    pub async fn chat_profile_for(&self, profile: &str, session: &str) -> Result<(), NoChat> {
        let found = self.store.for_profile(profile).session(session).await;
        found
            .map(drop)
            .ok_or_else(|| NoChat(SessionID::new(session)))
    }

    pub async fn chat_of(&self, id: &str) -> Result<Arc<dyn ChatAdapter>, NoChat> {
        let session = self
            .store
            .across_profiles("resolves the chat adapter for a session by id")
            .session(id)
            .await;
        let session = session.filter(|session| session.kind == attn_protocol::SessionKind::Chat);
        let chat = session.and_then(|session| self.harnesses().harness_of(&session.agent).chat);
        chat.ok_or_else(|| NoChat(SessionID::new(id)))
    }

    pub async fn carry_courier(
        &self,
        session: &str,
        id: &str,
        resume: Option<i64>,
        screen: Screen,
    ) -> Result<Channel, String> {
        let open = |ctx: CancelCtx| async move {
            let chat = self.chat_of(session).await.map_err(|err| err.to_string())?;
            let timeline = chat.timeline(&ctx, session).await;
            timeline.map_err(|err| err.to_string())
        };
        let couriers = &self.chats.couriers;
        couriers
            .carry(&format!("{session}/{id}"), resume, screen, open)
            .await
    }

    fn serve_courier_of_home(self: Arc<Self>, conn: &Conn, incoming: NewChannel) {
        let (d, bridge) = (self.clone(), conn.clone());
        self.serve_home_channel(
            "bridgeCourier",
            conn,
            incoming,
            |ctx, incoming| async move {
                let daemon = &d;
                let carry = |asked: CourierRequest, screen| async move {
                    tokio::select! {
                        () = daemon.recovery_settled() => {}
                        _ = daemon.life.ctx().done() => return Err(STOPPING.into()),
                    }
                    daemon
                        .carry_courier(&asked.session, &asked.courier, asked.resume, screen)
                        .await
                };
                if let Err(err) = bridge.serve_courier(&ctx, incoming, carry).await {
                    d.logf(&format!("outpost courier: {err}"));
                }
            },
        );
    }

    async fn read_chat_rows(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatRowsMessage,
    ) -> Result<ChatRows, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let query = RowsQuery {
            from: m.from,
            to: m.to,
            limit: m.limit,
            work: m.work,
            waiting: m.waiting.unwrap_or_default(),
            place: m.place,
        };
        let page = chat.rows(&ctx, m.session_id.as_str(), query).await?;
        Ok(ChatRows {
            page: deflate(page.text().as_bytes()),
        })
    }
}
