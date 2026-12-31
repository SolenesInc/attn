use std::sync::Arc;
use std::time::Duration;

use attn_protocol::{TerminalReadTextMessage, TerminalText};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use serde_json::json;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const TERMINAL_READ_TIMEOUT: Duration = Duration::from_secs(3);

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::terminal_read_text,
        Beside,
        within_profile(|d: &Daemon, profile, m: &TerminalReadTextMessage| {
            Box::pin(d.require_terminal_in_profile(profile, m.terminal_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(Daemon::refuse_terminal_read_text),
            ..Rules::default()
        },
    );
}

#[methods]
impl Daemon {
    pub async fn terminal_read_text(self: Arc<Self>, from: From<Self>, m: TerminalReadTextMessage) {
        let (ctx, _done) = CancelCtx::background().with_timeout(TERMINAL_READ_TIMEOUT);
        let mut reply = json!({"event": "terminal_read_text_result", "request_id": m.request_id.clone().unwrap_or_default()});
        let read = TerminalReadTextMessage {
            request_id: None,
            ..m
        };
        let read: Result<TerminalText, _> = self.call(&ctx, read).await;
        match read {
            Ok(read) => (reply["success"], reply["text"]) = (json!(true), json!(read.text)),
            Err(err) => (reply["success"], reply["error"]) = (json!(false), json!(err.to_string())),
        }
        self.send_to_client(&from.client, &reply);
    }

    fn refuse_terminal_read_text(
        &self,
        client: &Arc<WsClient>,
        m: &TerminalReadTextMessage,
        refusal: &Refusal,
    ) {
        self.send_to_client(client, &json!({"event": "terminal_read_text_result", "request_id": m.request_id.clone().unwrap_or_default(), "success": false, "error": refusal.reason()}));
    }
}
