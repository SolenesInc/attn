use std::sync::Arc;

use attn_protocol::{CallerSessionMessage, QueryMessage};
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use serde_json::{Value, json};

use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::query,
        everyone::<_, QueryMessage>("the handler shows the caller's own profile"),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::caller_session,
        everyone::<_, CallerSessionMessage>("returns the caller's own session identity"),
        Recovery::Served,
    );
}

impl Daemon {
    async fn caller_session(self: Arc<Self>, from: SocketCaller, _: CallerSessionMessage) -> Value {
        match from.session.as_str() {
            "" => json!({"ok": true}),
            session => json!({"ok": true, "caller_session_id": session}),
        }
    }

    pub async fn query(self: Arc<Self>, from: SocketCaller, m: QueryMessage) -> Value {
        let filter = m.filter.unwrap_or_default();
        let mut profiles = match self.live_protocol_profiles().await {
            Ok(profiles) => profiles,
            Err(err) => return json!({"ok": false, "error": format!("query: {err}")}),
        };
        let sessions = match from.profile.as_str() {
            "" => self.store.sessions(&filter).await,
            profile => self.store.sessions_of_profile(profile, &filter).await,
        };
        profiles.retain(|profile| from.profile.is_empty() || profile.id == from.profile);
        let sessions = self.sessions_for_broadcast(sessions).await;
        json!({"ok": true, "sessions": sessions, "profiles": profiles})
    }
}
