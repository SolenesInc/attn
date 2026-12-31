//! Adds a session that runs nothing, for a test.

use std::sync::Arc;

use attn_harness::Error;
use attn_harness::harness::StartedConversation;
use attn_protocol::{InjectTestSessionMessage, InjectTestStartedConversationMessage};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{quote, rfc3339_nano};
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use attn_session_monitor::Evidence;
use serde_json::json;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_REGISTERED;
use attnd_base::pausepoints;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.socket(
        |d: Arc<Daemon>, _: SocketCaller, m| async move {
            match d.inject_test_session(m).await {
                Ok(()) => json!({"ok": true}),
                Err(err) => json!({"ok": false, "error": err.to_string()}),
            }
        },
        everyone("test-only session injection"),
        Recovery::Served,
    );
    f.commands.socket(
        |d: Arc<Daemon>, from: SocketCaller, m: InjectTestStartedConversationMessage| async move {
            if std::env::var_os(pausepoints::ENV_SOCKET).is_none() {
                return json!({"ok": false, "error": "inject_test_started_conversation is only available in tests"});
            }
            let started = StartedConversation {
                parent: m.parent_session_id,
                conversation: m.conversation,
                title: m.title.unwrap_or_default(),
                reopen: m.resume.unwrap_or_default(),
            };
            let result = match d.start_server_conversation(started).await {
                Some(receipt) => receipt(from.ctx).await,
                None => Ok(()),
            };
            match result {
                Ok(()) => json!({"ok": true}),
                Err(err) => json!({"ok": false, "error": err.to_string()}),
            }
        },
        everyone("test-only started conversation injection"),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    async fn inject_test_session(
        self: &Arc<Self>,
        m: InjectTestSessionMessage,
    ) -> Result<(), Error> {
        let mut session = m.session;
        if session.id.is_empty() {
            return Err("Session ID cannot be empty".into());
        }
        session.agent = to_lower(&session.agent).trim().into();
        let now = rfc3339_nano(self.clock.wall());
        for time in [
            &mut session.state_since,
            &mut session.state_updated_at,
            &mut session.last_seen,
        ] {
            if time.trim().is_empty() {
                time.clone_from(&now);
            }
        }
        let profile = match session.profile_id.as_str().trim() {
            "" => self.store.most_recently_used_profile().await?,
            _ => {
                self.live_launch_profile(session.profile_id.as_str())
                    .await?
            }
        };
        session.profile_id = profile.id;
        let member = session.crew_member.as_deref().unwrap_or_default().trim();
        if !member.is_empty() {
            let claimed = self.claim_crew_binding(member, &session.id).await;
            claimed.map_err(|err| format!("crew bind {}: {err}", quote(member)))?;
        }
        let label = session.label.clone();
        let session = match self.store.add_checked(session.clone(), &label).await {
            Ok(added) => added,
            Err(err) => {
                self.release_crew_binding_if_session(session.id.as_str())
                    .await;
                return Err(err.into());
            }
        };
        if !member.is_empty() {
            self.record_member_session(member, &session.id).await;
        }
        if !m.unplaced.unwrap_or_default() {
            let placement = LaunchPlacement {
                focus: true,
                ..LaunchPlacement::vertical()
            };
            let _placed = self
                .place_announcing(&session, Some(&placement), None, None)
                .await;
        }
        self.start_session_monitor_seeded(&session, Evidence::default())
            .await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the session is live and placed"
        )]
        self.publish_fact(SESSION_REGISTERED, session.id.as_str())
            .await;
        Ok(())
    }
}
