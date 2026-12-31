//! The logs of closed chats that can still go on: those of a bot's workers and of agents that a server started. Each goes
//! some time after its chat closed, and a worker's also with its bot.

use std::sync::Arc;
use std::time::Duration;

use attn_machine::jobs::{CRON_KEY, EnqueueOptions, HandlerConfig};
use attn_protocol::{AgentLaunchCloseMessage, Session, SessionID};
use attn_rt::receive::PartError;

use crate::agent_close_machine::{RELEASED, phase_of};
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const PRUNE: &str = "kept_chat_logs_prune";

const PRUNE_EVERY: Duration = Duration::from_hours(1);

/// Claude Code deletes a conversation 30 days after it was last used (cleanupPeriodDays), so the chat could not go on
/// after that.
const KEPT_FOR: Duration = Duration::from_hours(30 * 24);

pub fn register(f: &mut Features) {
    f.cron(
        PRUNE,
        Runs::AtHome,
        |_| Some(PRUNE_EVERY),
        HandlerConfig::default(),
        |d, _, _| async move {
            d.delete_spent_chat_logs().await;
            Ok("null".into())
        },
    );
}

#[methods]
impl Daemon {
    /// Starts the deletion of the kept logs that nobody can use any more, without a wait for it.
    pub async fn queue_kept_chat_logs_prune(&self) {
        let Some(jobs) = self.jobs.runner() else {
            return;
        };
        let options = EnqueueOptions {
            unique_key: CRON_KEY.into(),
            run_now: true,
            ..EnqueueOptions::default()
        };
        if let Err(err) = jobs.enqueue(PRUNE, options).await {
            self.logf(&format!("queue the deletion of kept chat logs: {err}"));
        }
    }

    /// One whose machine does not answer stays for the next time.
    async fn delete_spent_chat_logs(self: &Arc<Self>) {
        for chat in self.spent_chat_logs().await {
            let _lifecycle = self.lock_session_lifecycle(chat.as_str()).await;
            if !self.spent_chat_logs().await.contains(&chat) {
                continue;
            }
            if let Err(err) = self.delete_kept_chat_log(chat.as_str()).await {
                self.logf(&format!("delete the kept log of chat {chat}: {err}"));
            }
        }
    }

    async fn spent_chat_logs(&self) -> Vec<SessionID> {
        let before = self.clock.wall() - KEPT_FOR;
        let spent = self.store.spent_chat_logs(before).await;
        spent.unwrap_or_else(|err| {
            self.logf(&err.to_string());
            Vec::new()
        })
    }

    async fn delete_kept_chat_log(self: &Arc<Self>, id: &str) -> Result<(), PartError> {
        if let Some(entry) = self
            .store
            .across_profiles("read ledger entry for spent chat log cleanup")
            .session_ledger_entry(id)
            .await
        {
            let released = AgentLaunchCloseMessage {
                agent: Some(entry.agent),
                kind: Some(attn_protocol::SessionKind::Chat),
                profile: Some(entry.profile_id.clone()),
                ..phase_of(id, RELEASED)
            };
            self.agent_close_call(released).await?;
            let closed = Session {
                id: SessionID::new(id),
                kind: attn_protocol::SessionKind::Chat,
                profile_id: entry.profile_id,
                ..Session::default()
            };
            self.forget_session_pictures(&closed).await;
        }
        Ok(self.store.forget_kept_chat_log(id).await?)
    }
}
