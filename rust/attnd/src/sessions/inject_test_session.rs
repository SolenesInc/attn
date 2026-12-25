use std::sync::Arc;

use attn_foundation::protocol::SESSION_KIND_CHAT;
use attn_garden::layouttree::DIRECTION_VERTICAL;
use attn_garden::profiles::{PANE_KIND_AGENT, PANE_KIND_CHAT, PANE_STATUS_READY};
use attn_protocol::{InjectTestSessionMessage, Session};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{quote, rfc3339_nano};
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use attn_session_monitor::Evidence;
use attn_store::SessionPlacementRequest;
use serde_json::{Value, json};

use crate::daemon::facts::{PROFILE_ARRANGEMENT_CHANGED, SESSION_REGISTERED};
use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::answer_inject_test_session,
        everyone::<_, InjectTestSessionMessage>("test-only session injection"),
        Recovery::Served,
    );
}

fn stamp_session_timestamps(session: &mut Session, now: &str) {
    for at in [
        &mut session.state_since,
        &mut session.state_updated_at,
        &mut session.last_seen,
    ] {
        if at.trim().is_empty() {
            *at = now.into();
        }
    }
}

impl Daemon {
    async fn answer_inject_test_session(
        self: Arc<Self>,
        _: SocketCaller,
        m: InjectTestSessionMessage,
    ) -> Value {
        match self.inject_test_session(m).await {
            Ok(()) => json!({"ok": true}),
            Err(err) => json!({"ok": false, "error": err}),
        }
    }

    async fn inject_test_session(
        self: &Arc<Self>,
        m: InjectTestSessionMessage,
    ) -> Result<(), String> {
        let mut session = m.session;
        if session.id.is_empty() {
            return Err("Session ID cannot be empty".into());
        }
        session.agent = to_lower(&session.agent).trim().into();
        stamp_session_timestamps(&mut session, &rfc3339_nano(self.clock.wall()));
        let profile = match session.profile_id.trim() {
            "" => self.store.most_recently_used_profile().await,
            profile => self.store.live_profile(profile).await,
        };
        session.profile_id = profile.map_err(|err| err.to_string())?.id;
        let member = session.crew_member.clone().unwrap_or_default();
        let member = member.trim();
        if !member.is_empty() {
            let claimed = self.claim_crew_binding(member, &session.id).await;
            claimed.map_err(|err| format!("crew bind {}: {err}", quote(member)))?;
        }
        let label = session.label.clone();
        let session = match self.store.add_checked(session.clone(), &label).await {
            Ok(added) => added,
            Err(err) => {
                self.release_crew_binding_if_session(&session.id).await;
                return Err(err.to_string());
            }
        };
        if !member.is_empty() {
            self.record_member_session(member, &session.id).await;
        }
        if !m.unplaced.unwrap_or_default() {
            self.place_injected_session(&session).await;
        }
        self.start_session_monitor_seeded(&session, Evidence::default())
            .await;
        self.publish_fact(SESSION_REGISTERED, &session.id).await;
        Ok(())
    }

    async fn place_injected_session(&self, session: &Session) {
        let kind = match session.kind == SESSION_KIND_CHAT {
            true => PANE_KIND_CHAT,
            false => PANE_KIND_AGENT,
        };
        let place = SessionPlacementRequest {
            session_id: session.id.clone(),
            kind: kind.into(),
            direction: DIRECTION_VERTICAL.into(),
            title: session.label.clone(),
            status: PANE_STATUS_READY.into(),
            focus: true,
            ..SessionPlacementRequest::default()
        };
        match self.store.place_launched_session(place).await {
            Ok((desktop, _)) => {
                self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &desktop.profile_id)
                    .await;
            }
            Err(err) => self.logf(&format!(
                "cannot place session {} in profile {}: placing it on desktop \"\" beside pane \"\" failed: {err}",
                session.id, session.profile_id
            )),
        }
    }
}
