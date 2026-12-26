//! A chat on the machine that runs it: which adapter has it, its timeline and its rows.

use std::sync::Arc;

use attn_harness::harness::{ChatAdapter, Kind, NoChat, RowsQuery};
use attn_links::bridge::{COURIER_CHANNEL, Conn, CourierRequest, NewChannel};
use attn_machine::courier::{Channel, Screen, deflate};
use attn_protocol::ChatRowsMessage;
use attn_rt::CancelCtx;
use attn_rt::golang::decode_base64;
use attn_rt::receive::{Denied, PartError};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::daemon::{Daemon, End, Features};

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

/// A page of a chat's rows, deflated.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatRows {
    #[serde(serialize_with = "to_base64", deserialize_with = "from_base64")]
    pub page: Vec<u8>,
}

fn to_base64<S: Serializer>(page: &[u8], to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&STANDARD.encode(page))
}

fn from_base64<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u8>, D::Error> {
    decode_base64(&String::deserialize(from)?).map_err(D::Error::custom)
}

impl Daemon {
    pub async fn require_chat_in_profile(
        &self,
        selected: &str,
        session: &str,
    ) -> Result<(), Denied> {
        let own = self.require_session_in_profile(selected, session).await;
        own.map_err(|_| Denied {
            reason: NoChat(session.into()).to_string(),
            refusal: None,
        })
    }

    pub async fn chat_profile_for(&self, profile: &str, session: &str) -> Result<(), NoChat> {
        let found = self.store.for_profile(profile).session(session).await;
        found.map(drop).ok_or_else(|| NoChat(session.into()))
    }

    pub async fn chat_of(&self, id: &str) -> Result<Arc<dyn ChatAdapter>, NoChat> {
        let session = self.store.session(id).await;
        let session = session.filter(|session| Kind::read(&session.kind) == Some(Kind::Chat));
        let chat = session.and_then(|session| self.harnesses().harness_of(&session.agent).chat);
        chat.ok_or_else(|| NoChat(id.into()))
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
        let chat = self.chat_of(&m.session_id).await?;
        if let Some(aside) = m.aside {
            return Err(format!("this chat has no go-back {aside}").into());
        }
        let query = RowsQuery {
            from: m.from,
            to: m.to,
            limit: m.limit,
            work: m.work,
            waiting: m.waiting.unwrap_or_default(),
        };
        let page = chat.rows(&ctx, &m.session_id, query).await?;
        Ok(ChatRows {
            page: deflate(page.text().as_bytes()),
        })
    }
}
