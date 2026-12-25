//! A phone runs a block of an ask in a shell that the ask holds.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_links::homegateway::*;
use attn_protocol::{SessionPlacement, SpawnSessionMessage};
use uuid::Uuid;

use super::home_gateway::PhoneConn;
use super::home_gateway_commands::ask_command_open_unread;
use crate::daemon::{Daemon, Features};
use crate::sessions::SpawnPolicy;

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

impl Daemon {
    async fn home_gateway_ask_command_open(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayAskCommandOpen,
    ) {
        let (ask, index) = (asked.ask_id, asked.index);
        let profile = &conn.phone.profile_id;
        let start = SpawnSessionMessage {
            id: Uuid::new_v4().to_string(),
            agent: AGENT_SHELL.into(),
            profile_id: profile.clone(),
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
        result.terminal_id = (!terminal.is_empty()).then_some(terminal);
        if let Some(opened) = self.store.for_profile(profile).session(&session).await {
            let host = opened.host.unwrap_or_default();
            let machine = self.machine_names_by_host().await.remove(&host);
            result.machine = Some(machine.unwrap_or_default());
            result.path = Some(opened.directory);
        }
        let _ = conn.send(&result).await;
    }
}
