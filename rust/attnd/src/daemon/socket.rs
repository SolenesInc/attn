use std::sync::Arc;

use attn_protocol::{QueryMessage, RunCommandMessage};
use attn_rt::receive::SocketCaller;
use attn_rt::{pausepoint, socket};
use serde_json::{Value, json};

use super::Daemon;
use super::websocket::DEFAULT_WS_WRITE_TIMEOUT;
use crate::store::{Session, StoreError};
use crate::{config, pausepoints};

pub async fn listen(d: &Arc<Daemon>) -> Result<(), String> {
    let limits = socket::Limits {
        frame_bytes: attn_protocol::go_values::MAX_SOCKET_FRAME_BYTES as usize,
        write_after_stop: DEFAULT_WS_WRITE_TIMEOUT,
        on_admitted: || Box::pin(pausepoint::at(pausepoints::SOCKET_COMMAND_READ)),
    };
    socket::serve(d, &config::socket_path(), &d.transports, limits).await
}

impl Daemon {
    pub async fn run_command(self: Arc<Self>, from: SocketCaller, m: RunCommandMessage) -> Value {
        if m.command != "agent list" {
            let refusal = format!(
                "{} is not converted: this daemon runs only the commands it has converted",
                m.command
            );
            return json!({"ok": false, "error": refusal, "refusal": "not_converted", "command_refusal": {"code": "not_converted", "message": refusal}});
        }
        let read = async {
            Ok::<_, StoreError>((self.store.list().await?, self.store.list_profiles().await?))
        };
        let (sessions, profiles) = match read.await {
            Ok(read) => read,
            Err(err) => return json!({"ok": false, "error": err.to_string()}),
        };
        let name = |id: &str| {
            profiles
                .iter()
                .find(|profile| profile.id == id)
                .map_or("", |profile| &profile.name)
        };
        let mut seen: Vec<_> = sessions
            .iter()
            .filter(|session| from.profile.is_empty() || session.profile_id == from.profile)
            .collect();
        seen.sort_by_key(|session| (name(&session.profile_id), &session.label));
        let row = |session: &&Session| json!({"id": session.id, "label": session.label, "agent": session.agent, "profile": name(&session.profile_id), "directory": session.directory, "state": session.state, "turn_owed": false, "member": ""});
        json!({"ok": true, "command_result": {"agents": seen.iter().map(row).collect::<Vec<_>>()}})
    }

    pub async fn query(self: Arc<Self>, from: SocketCaller, m: QueryMessage) -> Value {
        let read = async {
            Ok::<_, StoreError>((self.store.list().await?, self.store.list_profiles().await?))
        };
        match read.await {
            Ok((sessions, mut profiles)) => {
                let filter = m.filter.unwrap_or_default();
                let visible = |profile: &str| from.profile.is_empty() || profile == from.profile;
                let sessions: Vec<Value> = sessions
                    .iter()
                    .filter(|session| {
                        visible(&session.profile_id)
                            && (filter.is_empty() || session.state == filter)
                    })
                    .map(|session| self.session_for_broadcast(session))
                    .collect();
                profiles.retain(|profile| visible(&profile.id));
                json!({"ok": true, "sessions": sessions, "profiles": profiles})
            }
            Err(err) => json!({"ok": false, "error": format!("query: {err}")}),
        }
    }
}
