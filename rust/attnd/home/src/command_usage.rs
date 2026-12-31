//! How often the user runs each command of the palette.

use std::sync::Arc;

use attn_machine::analytics::Stream;
use attn_protocol::{
    CommandUsage, GetCommandUsageMessage, GetCommandUsageResultMessage, RecordCommandUsageMessage,
    RecordCommandUsageResultMessage,
};
use attn_rt::golang::{quote, rfc3339_nano};
use attn_rt::receive::From;
use serde_json::json;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn command_usage_scope(selected: &str, request_id: &str, profile: &str) -> Result<(), String> {
    if request_id.trim().is_empty() {
        return Err("command usage needs a request_id".into());
    }
    if profile.is_empty() || profile != selected {
        return Err(format!(
            "command usage profile {} does not match the selected profile",
            quote(profile)
        ));
    }
    Ok(())
}

#[methods]
impl Daemon {
    pub(super) async fn get_command_usage(
        self: Arc<Self>,
        from: From<Self>,
        m: GetCommandUsageMessage,
    ) {
        let read = match command_usage_scope(&from.profile, &m.request_id, m.profile_id.as_str()) {
            Ok(()) => {
                let store = self.store.for_profile(m.profile_id.as_str());
                store.command_usage().await.map_err(|err| err.to_string())
            }
            Err(err) => Err(err),
        };
        let mut result = GetCommandUsageResultMessage {
            request_id: m.request_id,
            profile_id: m.profile_id,
            ..GetCommandUsageResultMessage::new()
        };
        match read {
            Ok(entries) => {
                result.success = true;
                let entries = entries.into_iter().map(|entry| CommandUsage {
                    command_id: entry.command_id,
                    score: entry.score,
                    last_used_at: rfc3339_nano(entry.last_used_at),
                });
                result.entries = entries.collect();
            }
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    pub(super) async fn record_command_usage(
        self: Arc<Self>,
        from: From<Self>,
        m: RecordCommandUsageMessage,
    ) {
        let recorded = self.count_command(&from.profile, &m).await;
        if recorded.is_ok() {
            let props = json!({"id": m.command_id});
            self.record_analytics(Stream::APP, "palette_command", "", &props)
                .await;
        }
        let result = RecordCommandUsageResultMessage {
            request_id: m.request_id,
            success: recorded.is_ok(),
            error: recorded.err(),
            ..RecordCommandUsageResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn count_command(
        &self,
        selected: &str,
        m: &RecordCommandUsageMessage,
    ) -> Result<(), String> {
        command_usage_scope(selected, &m.request_id, m.profile_id.as_str())?;
        if m.command_id.trim().is_empty() {
            return Err("command usage needs a command_id".into());
        }
        let store = self.store.for_profile(m.profile_id.as_str());
        let counted = store.record_command_usage(&m.command_id).await;
        counted.map_err(|err| err.to_string())
    }
}
