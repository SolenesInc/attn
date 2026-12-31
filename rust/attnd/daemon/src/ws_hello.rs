use std::sync::Arc;

use attn_foundation::config;
use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_protocol::{ClientHelloMessage, ProfileID};
use attn_rt::files;
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::home::analytics::AppIdentity;
use attnd_state::machines::app_relay::AppRelay;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::client_hello,
        Holds,
        everyone("initial handshake before profile selection"),
        Recovery::Served,
        Rules {
            announces: true,
            ..Rules::default()
        },
    );
}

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

#[methods]
impl Daemon {
    pub async fn client_hello(self: Arc<Self>, from: From<Self>, m: ClientHelloMessage) {
        let client = &from.client;
        client.stages.finish("dispatch");
        let given = |field: &Option<String>| field.clone().unwrap_or_default();
        if let Some(refusal) = self.hello_refusal(client.relay.as_deref(), &m) {
            self.logf(&format!(
                "rejecting client hello from kind={:?}: client_token mismatch",
                m.client_kind
            ));
            self.send_to_client(client, &refusal);
            client.close_send_channel_with_status(CloseCode::Policy, "unauthorized_client");
            client.stages.finish("refuse_hello");
            return;
        }
        let asked = m.profile_id.as_ref().map_or("", ProfileID::as_str);
        let selected = self.hello_profile(asked.trim()).await;
        let browser_token = match &client.relay {
            Some(relay) => relay.credentials.browser_host_token.clone(),
            None => files::run(config::browser_host_token).await,
        };
        let first = {
            let mut identity = client.identity.lock();
            let first = !identity.said_hello;
            identity.said_hello = true;
            identity.kind = m.client_kind.clone();
            identity.capabilities = m.capabilities.iter().cloned().collect();
            identity.trusted = client.web_origin.is_empty()
                && m.client_kind == CLIENT_KIND_NATIVE_APP
                && token_matches(&browser_token, &given(&m.browser_host_token));
            identity.pid = m
                .app_pid
                .filter(|_| client.relay.is_none())
                .and_then(|pid| i32::try_from(pid).ok())
                .unwrap_or_default();
            first
        };
        let (version, channel) = (given(&m.app_version), given(&m.app_channel));
        if !version.is_empty() || !channel.is_empty() {
            *self.home.analytics.app.lock() = AppIdentity { version, channel };
        }
        client.stages.finish("identify_client");
        self.select_profile(client, selected.into_inner()).await;
        client.stages.finish("select_profile");
        self.logf(&format!(
            "client hello: kind={:?} version={:?} client_id={:?} capabilities={:?} relayed_from={:?}",
            m.client_kind,
            m.version,
            given(&m.client_id).trim(),
            m.capabilities,
            self.relayed_from(client)
        ));
        if first && self.hub.add(client) {
            self.logf(&format!(
                "WebSocket client connected ({} total)",
                self.hub.client_count()
            ));
            if !self.recovery.lock().holds_back(client) {
                client.stages.finish("admit_client");
                self.send_initial_state(client, Some(&client.stages)).await;
            }
        }
        client.stages.finish("finish_hello");
    }

    /// What to tell an app whose token is not the one of the machine that it connected to.
    pub fn hello_refusal(&self, relay: Option<&AppRelay>, m: &ClientHelloMessage) -> Option<Value> {
        let (required, reason) = match relay {
            Some(relay) => (
                &relay.credentials.client_token,
                "client_hello refused: client_token does not match the one of the daemon this app connected to, which relayed it here.".to_string(),
            ),
            None => (
                &self.client_token,
                format!(
                    "client_hello refused: client_token does not match this daemon's. Read it from {} (owner-only) and send it as client_token; the daemon serving instance {:?} minted it.",
                    self.data_root.join("client-token").display(),
                    config::instance()
                ),
            ),
        };
        if token_matches(required, m.client_token.as_deref().unwrap_or_default()) {
            return None;
        }
        Some(
            json!({"event": "command_error", "cmd": "client_hello", "success": false, "error": reason, "error_code": "unauthorized_client"}),
        )
    }

    /// The profile a client asks for, or the one used last when that one does not exist.
    async fn hello_profile(&self, asked: &str) -> ProfileID {
        if !asked.is_empty()
            && let Ok(profile) = self.store.get_profile(asked).await
            && !profile.deleted()
        {
            return profile.id;
        }
        let used_last = self.store.most_recently_used_profile().await;
        used_last.map(|profile| profile.id).unwrap_or_default()
    }

    /// Ends the context of the profile that the client leaves, and has each feature let go of what it holds for it.
    pub async fn select_profile(self: &Arc<Self>, client: &Arc<WsClient>, selected: String) {
        if !client.select_profile(self.life.ctx(), selected) {
            return;
        }
        self.features.tell_left_profile(self, client).await;
    }
}
