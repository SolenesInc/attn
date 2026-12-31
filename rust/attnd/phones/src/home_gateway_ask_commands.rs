//! A phone runs a block of an ask in a shell that the ask holds.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_links::homegateway::*;
use attn_protocol::{ProfileID, SessionID, SessionPlacement, SpawnSessionMessage};
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::ask_command_open_unread;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "ask_command_open",
        ask_command_open_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayAskCommandOpen", async move {
                d.home_gateway_ask_command_open(&conn, asked).await;
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    async fn home_gateway_ask_command_open(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayAskCommandOpen,
    ) {
        let (ask, index) = (asked.ask_id, asked.index);
        let profile = &conn.phone.profile_id;
        let start = SpawnSessionMessage {
            id: SessionID::new(Uuid::new_v4().to_string()),
            agent: AGENT_SHELL.into(),
            profile_id: ProfileID::new(profile),
            cols: asked.cols,
            rows: asked.rows,
            placement: Some(SessionPlacement {
                ask_id: Some(ask.clone()),
                ask_command: Some(index),
                ..SessionPlacement::default()
            }),
            ..SpawnSessionMessage::new()
        };
        let policy = SpawnPolicy {
            user_started: true,
            opener: Some(conn.id),
            ..SpawnPolicy::default()
        };
        let mut result = HomeGatewayAskCommandOpenResult {
            request_id: asked.request_id,
            ask_id: ask,
            index,
            ..HomeGatewayAskCommandOpenResult::new()
        };
        let placed = match self.run_spawn_pipeline(start, policy, None).await {
            Ok(placed) => placed,
            Err(err) => {
                self.logf(&format!(
                    "asks: phone {} could not run block {index} of ask {}: {err}",
                    conn.phone.id, result.ask_id
                ));
                result.error = Some(err.to_string());
                let _ = conn.send(&result).await;
                return;
            }
        };
        let already = !placed.shown.is_empty();
        result.shown = already.then_some(true);
        let session = if already {
            placed.shown
        } else {
            placed.session
        };
        let terminal = self.primary_terminal(&session).await;
        result.terminal_id = (!terminal.is_empty()).then(|| terminal.into_inner());
        if let Some(opened) = self.store.for_profile(profile).session(&session).await {
            let host = opened.host.unwrap_or_default();
            let machine = self.machine_names_by_host().await.remove(&host);
            result.machine = Some(machine.unwrap_or_default());
            result.path = Some(opened.directory.into_unverified_string());
        }
        let _ = conn.send(&result).await;
    }
}
