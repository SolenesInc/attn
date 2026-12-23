use std::sync::Arc;

use attn_protocol::ClientHelloMessage;
use attn_rt::files;
use attn_rt::receive::From;
use serde_json::json;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use super::Daemon;
use crate::config;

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
        let selected = match self.store.hello_profile(given(&m.profile_id).trim()).await {
            Ok(selected) => selected.unwrap_or_default(),
            Err(err) => {
                self.logf(&format!("client hello: choosing a profile: {err}"));
                String::new()
            }
        };
        let root = self.data_root.clone();
        let browser_token = files::run(move |fs| config::browser_host_token(fs, &root)).await;
        let first = {
            let mut identity = client.identity.lock();
            let first = !identity.said_hello;
            identity.said_hello = true;
            identity.kind = m.client_kind.clone();
            identity.capabilities = m.capabilities.iter().cloned().collect();
            identity.trusted = client.web_origin.is_empty()
                && token_matches(&browser_token, &given(&m.browser_host_token));
            identity.profile_id = selected;
            first
        };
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
}
