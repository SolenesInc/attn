use std::sync::Arc;

use attn_protocol::QueryMessage;
use attn_rt::receive::{Recovery, SocketCaller, everyone};
use serde_json::{Value, json};

use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::query,
        everyone::<_, QueryMessage>("the handler shows the caller's own profile"),
        Recovery::Served,
    );
}

impl Daemon {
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
