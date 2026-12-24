use std::sync::Arc;

use attn_foundation::config;
use attn_protocol::{QueryMessage, RunCommandMessage};
use attn_rt::golang::quote;
use attn_rt::receive::SocketCaller;
use attn_rt::{pausepoint, socket};
use serde_json::{Value, json};

use super::Daemon;
use super::callers::CommandRefusal;
use super::websocket::DEFAULT_WS_WRITE_TIMEOUT;
use crate::pausepoints;
use crate::store::{Session, StoreError};

pub async fn listen(d: &Arc<Daemon>) -> Result<(), String> {
    let limits = socket::Limits {
        frame_bytes: attn_protocol::go_values::MAX_SOCKET_FRAME_BYTES as usize,
        write_after_stop: DEFAULT_WS_WRITE_TIMEOUT,
        on_admitted: || Box::pin(pausepoint::at(pausepoints::SOCKET_COMMAND_READ)),
    };
    socket::serve(d, config::socket_path().as_ref(), &d.transports, limits).await
}

impl Daemon {
    pub async fn run_command(self: Arc<Self>, from: SocketCaller, m: RunCommandMessage) -> Value {
        if m.command != "agent list" {
            return CommandRefusal::refused(
                "not_converted",
                format!(
                    "{} is not converted: this daemon runs only the commands it has converted",
                    m.command
                ),
            )
            .answer();
        }
        match self.agent_list(&from, &m).await {
            Ok(agents) => json!({"ok": true, "command_result": {"agents": agents}}),
            Err(refusal) => refusal.answer(),
        }
    }

    async fn agent_list(
        &self,
        from: &SocketCaller,
        m: &RunCommandMessage,
    ) -> Result<Vec<Value>, CommandRefusal> {
        let caller = self.framed_caller(from, m).await?;
        if let Some(name) = m.args.as_ref().and_then(|args| args.keys().next()) {
            return Err(CommandRefusal::usage(format!(
                "arguments: json: unknown field {}",
                quote(name)
            )));
        }
        let (sessions, profiles) = (self.store.list().await?, self.store.list_profiles().await?);
        let name = |id: &str| {
            profiles
                .iter()
                .find(|profile| profile.id == id)
                .map_or("", |profile| &profile.name)
        };
        let mut seen: Vec<_> = sessions
            .iter()
            .filter(|session| caller.sees(&session.profile_id))
            .collect();
        seen.sort_by_key(|session| (name(&session.profile_id), &session.label));
        let row = |session: &&Session| json!({"id": session.id, "label": session.label, "agent": session.agent, "profile": name(&session.profile_id), "directory": session.directory, "state": session.state, "turn_owed": false, "member": ""});
        Ok(seen.iter().map(row).collect())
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
