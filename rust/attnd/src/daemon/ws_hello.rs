use std::sync::Arc;

use attn_foundation::config;
use attn_protocol::ClientHelloMessage;
use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_rt::files;
use attn_rt::receive::From;
use serde_json::json;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::Daemon;
use super::websocket::WsClient;

fn token_matches(required: &str, provided: &str) -> bool {
    let (required, provided) = (required.as_bytes(), provided.trim().as_bytes());
    !required.is_empty()
        && required.len() == provided.len()
        && required
            .iter()
            .zip(provided)
            .fold(0, |seen, (a, b)| seen | (a ^ b))
            == 0
}

impl Daemon {
    pub async fn client_hello(self: Arc<Self>, from: From<Self>, m: ClientHelloMessage) {
        let client = &from.client;
        let given = |field: &Option<String>| field.clone().unwrap_or_default();
        if !token_matches(&self.client_token, &given(&m.client_token)) {
            self.logf(&format!(
                "rejecting client hello from kind={:?}: client_token mismatch",
                m.client_kind
            ));
            let reason = format!(
                "client_hello refused: client_token does not match this daemon's. Read it from {} (owner-only) and send it as client_token; the daemon serving instance {:?} minted it.",
                self.data_root.join("client-token").display(),
                config::instance_label()
            );
            self.send_to_client(client, &json!({"event": "command_error", "cmd": "client_hello", "success": false, "error": reason, "error_code": "unauthorized_client"}));
            client.close_send_channel_with_status(CloseCode::Policy, "unauthorized_client");
            return;
        }
        let selected = self.hello_profile(given(&m.profile_id).trim()).await;
        let browser_token = files::run(config::browser_host_token).await;
        let first = {
            let mut identity = client.identity.lock();
            let first = !identity.said_hello;
            identity.said_hello = true;
            identity.kind = m.client_kind.clone();
            identity.capabilities = m.capabilities.iter().cloned().collect();
            identity.trusted = client.web_origin.is_empty()
                && m.client_kind == CLIENT_KIND_NATIVE_APP
                && token_matches(&browser_token, &given(&m.browser_host_token));
            first
        };
        self.select_profile(client, selected).await;
        self.logf(&format!(
            "client hello: kind={:?} version={:?} client_id={:?} capabilities={:?}",
            m.client_kind,
            m.version,
            given(&m.client_id).trim(),
            m.capabilities
        ));
        if first {
            self.hub.add(client);
            self.logf(&format!(
                "WebSocket client connected ({} total)",
                self.hub.client_count()
            ));
            if !self.recovery.lock().holds_back(client) {
                self.send_initial_state(client).await;
            }
        }
    }

    /// The profile a client asks for, or the one used last when that one does not exist.
    async fn hello_profile(&self, asked: &str) -> String {
        if !asked.is_empty()
            && let Ok(profile) = self.store.get_profile(asked).await
            && !profile.deleted()
        {
            return profile.id;
        }
        let used_last = self.store.most_recently_used_profile().await;
        used_last.map(|profile| profile.id).unwrap_or_default()
    }

    /// Go's selectProfile, for what is converted: the old profile's context ends and its terminals detach.
    pub async fn select_profile(self: &Arc<Self>, client: &Arc<WsClient>, selected: String) {
        if !client.select_profile(self.life.ctx(), selected) {
            return;
        }
        let terminals: Vec<String> = client.attached.lock().keys().cloned().collect();
        for terminal in terminals {
            self.detach_session(client, &terminal).await;
        }
    }
}
