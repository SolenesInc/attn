//! The user asks an agent to wait for a time.

use std::sync::Arc;

use attn_harness::Error;
use attn_protocol::{Command, WaitSessionMessage};
use attn_rt::CancelCtx;
use attn_rt::golang::{parse_rfc3339, quote, rfc3339, rfc3339_local};
use attn_rt::receive::{From, Recovery, Rules, Way, within_profile};
use attn_session_monitor::{Delivery, Stage};
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::wait_session_of_app,
        |d: &Daemon, m: &WaitSessionMessage| {
            Way::InOrderBeside(d.session_order(m.session_id.as_str().trim()))
        },
        within_profile(|d: &Daemon, profile, m: &WaitSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(|d, client, m, refusal| {
                d.refuse_answering(client, WaitSessionMessage::CMD, &m.request_id, refusal);
            }),
            ..Rules::default()
        },
    );
}

#[methods]
impl Daemon {
    async fn wait_session_of_app(self: Arc<Self>, from: From<Self>, m: WaitSessionMessage) {
        let asked = self.wait_session(m.session_id.as_str().trim(), &m).await;
        let refusal = asked.err().map(|err| err.to_string());
        if let Some(refusal) = &refusal {
            self.logf(&format!("wait request rejected: {refusal}"));
        }
        let outcome = refusal.as_deref().map_or(Ok(()), Err);
        let answered = self.answer_command(&from.client, m.request_id.as_deref(), outcome);
        if let Some(refusal) = refusal.filter(|_| !answered) {
            self.send_command_error(&from.client, WaitSessionMessage::CMD, &refusal);
        }
    }

    async fn wait_session(
        self: &Arc<Self>,
        id: &str,
        asked: &WaitSessionMessage,
    ) -> Result<(), Error> {
        let unknown = || format!("unknown live session {id}");
        let profile = self.store.session_profile_id(id).await;
        let store = self
            .store
            .for_profile(profile.map_err(|_| unknown())?.as_str());
        store.session(id).await.ok_or_else(unknown)?;
        let until = parse_rfc3339(&asked.until)
            .ok_or_else(|| format!("{} is no time to wait until", quote(&asked.until)))?;
        if until <= self.clock.wall() {
            let asked = rfc3339(until);
            return Err(format!(
                "session {id}: a wait until {asked} is in the past; choose a future time"
            )
            .into());
        }
        let carries_tools = self.session_carries_agent_tools(id).await.to_string();
        let request = render_text(
            "session",
            "wait-request",
            &[
                ("until", &*rfc3339_local(until)),
                ("agent_tools", &*carries_tools),
            ],
        );
        let mut delivery = Delivery::composed(&uuid::Uuid::new_v4().to_string(), &request);
        delivery.expected_conversation = store.session_conversation(id).await.native_id;
        let attempt = self
            .place_delivery(&CancelCtx::background(), id, &delivery)
            .await;
        if attempt.stage == Stage::Placed {
            return Ok(());
        }
        let why = attempt.err.map(|err| err.to_string()).unwrap_or_default();
        Err(format!("session {id}: could not ask the agent to wait: {why}").into())
    }
}
