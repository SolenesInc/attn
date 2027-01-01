//! The queue as a phone shows it, and how a phone settles an agent in it.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::setting::{QUEUE_CREW_ENABLED, QUEUE_MODE_ENABLED, QUEUE_V2_ENABLED};
use attn_links::homegateway::*;
use attn_protocol::Session;
use attn_rt::golang::parse_rfc3339;

use crate::home_gateway_asks::gateway_time;
use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::session_settle_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "session_settle",
        session_settle_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewaySettle", async move {
                let _ = d.home_gateway_settle(&conn, asked).await;
            });
            Ok(())
        },
    );
}

/// What the user can do with a session in the queue.
#[derive(Clone, Copy, Default)]
pub struct QueueActions {
    pub settle: bool,
    pub snooze: bool,
}

#[methods]
impl Daemon {
    pub fn is_snoozed(&self, session: &Session) -> bool {
        let until = session.turn_snoozed_until.as_deref().unwrap_or_default();
        parse_rfc3339(until).is_some_and(|until| until > self.clock.now())
    }

    pub fn queue_actions(&self, session: &Session) -> QueueActions {
        if self.is_snoozed(session) {
            return QueueActions::default();
        }
        let automations = session.automations_queue == Some(true);
        let member = session.crew_member.as_deref().unwrap_or_default();
        let queued = self.on(&QUEUE_MODE_ENABLED)
            && session.command_terminal != Some(true)
            && !automations
            && !(session.bot.is_some() && self.bots_on())
            && (member.is_empty() || self.on(&QUEUE_CREW_ENABLED));
        let finished = session.attention.as_ref();
        let finished = finished.is_some_and(|attention| attention.verdict == "finished");
        let owes = session.turn_owed == Some(true) || finished;
        QueueActions {
            settle: owes && (queued || automations),
            snooze: queued,
        }
    }

    pub fn queue_holds_asks(&self) -> bool {
        self.on(&QUEUE_V2_ENABLED) && self.on(&QUEUE_MODE_ENABLED)
    }

    /// Why the queue of `profile` holds each session in it. A run of an automation is in the one
    /// queue that a phone has.
    pub async fn home_gateway_queue(&self, profile: &str) -> HashMap<String, HomeGatewayNeedsYou> {
        let sessions = self.sessions_shown_in(profile, false).await;
        let sessions = self.sessions_for_broadcast(sessions).await;
        let held = sessions.into_iter().filter_map(|session| {
            let actions = self.queue_actions(&session);
            let needs = session.needs_you?;
            let asks = needs.asks.unwrap_or_default();
            let automations = session.automations_queue == Some(true);
            (!asks.is_empty() || actions.snooze || automations).then(|| {
                let needs = HomeGatewayNeedsYou {
                    since: gateway_time(&needs.since),
                    asks,
                    settles: actions.settle.then_some(true),
                    priority: session.priority.filter(|first| *first),
                };
                (session.id.to_string(), needs)
            })
        });
        held.collect()
    }

    async fn home_gateway_settle(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewaySessionSettle,
    ) -> Result<(), String> {
        let settled = self
            .settle_from_phone(&conn.phone.profile_id, &asked.session_id)
            .await;
        conn.send(&HomeGatewaySessionSettleResult {
            request_id: asked.request_id,
            error: settled.err().map(|err| err.to_string()),
            ..HomeGatewaySessionSettleResult::new()
        })
        .await
    }

    async fn settle_from_phone(
        self: &Arc<Self>,
        profile: &str,
        session: &str,
    ) -> Result<(), HandlerError> {
        if self
            .store
            .for_profile(profile)
            .session(session)
            .await
            .is_none()
        {
            let why = format!("session {session} is not a session of this pairing's profile");
            return Err(why.into());
        }
        self.settle_turn_of(session).await
    }
}
