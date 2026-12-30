use std::sync::Arc;

use attn_harness::harness::Lifetime;
use attn_session_monitor::{Monitor, SavedConversation, Start, View};

use crate::prelude::*;
use attnd_base::monitor::saver::decode_pending;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Takes up what terminals reported before a stop, and that no session took yet.
    pub(crate) async fn replay_pending_conversations(self: &Arc<Self>) {
        for (id, raw) in self.store.pending_session_conversations().await {
            let pending = decode_pending(&raw);
            let Some(first) = pending.first() else {
                continue;
            };
            let terminal = first.conversation.terminal.clone();
            if self.session_monitor(&id).is_none()
                && let Some(shown) = self.terminals.showing(&terminal)
            {
                self.start_monitor_of_pending(&id, &shown, &terminal, pending)
                    .await;
            }
        }
        for (_, monitor) in self.monitors.index.each() {
            monitor.rebuild_candidates().await;
            if monitor.pending_conversation().is_some() {
                monitor.refresh().await;
            }
        }
    }

    async fn start_monitor_of_pending(
        self: &Arc<Self>,
        id: &str,
        shown: &str,
        terminal: &str,
        pending: Vec<SavedConversation>,
    ) {
        let mut launch = self.monitor_launch(shown).await;
        launch.pending_conversations = pending;
        let held = self
            .store
            .across_profiles("replays a pending conversation monitor by session id")
            .session_conversation(id)
            .await;
        launch.conversation.native_id = held.native_id;
        launch.conversation.transcript_path = held.transcript_path;
        launch.conversation.forked = false;
        let records = self.store.session_runtime_records(id).await;
        if !records.home_id.is_empty() {
            launch.conversation.native_id = records.conversation_native_id;
            launch.conversation.transcript_path = records.conversation_transcript_path;
        }
        if let Ok(cost) = self.store.session_cost_checkpoint(id).await {
            launch.cost = cost;
        }
        let links = Arc::new(self.recorded_links(id).await);
        let copied = self.copied_session(id).await;
        let sources = self.monitor_policy_sources().await;
        let (index, bound) = (self.monitors.index.clone(), id.to_string());
        let start = Start {
            session: id.into(),
            terminal: terminal.into(),
            conversation: launch.conversation.native_id.clone(),
            linked: launch.lifetime == Some(Lifetime::InServer),
            candidate: None,
            saved: View::default(),
            fresh_cost: false,
            policy: self.monitor_policy_from(&sources, shown).await,
            launch: Box::pin(async move { launch }),
            on_start: Some(Box::new(move |monitor: &Arc<Monitor>, initial: View| {
                let initial = View {
                    pull_requests: links,
                    ..initial
                };
                index.bind(&bound, Some(monitor.clone()), initial, copied);
            })),
        };
        self.monitor_registry().start(None, start).await;
    }
}
