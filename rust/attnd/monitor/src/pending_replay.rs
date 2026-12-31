use std::sync::Arc;

use attn_harness::harness::Lifetime;
use attn_protocol::SessionID;
use attn_session_monitor::{Monitor, SavedConversation, Start, View};

use crate::SHELL;
use crate::prelude::*;
use attnd_base::monitor::decode_pending;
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
            if self.session_monitor(id.as_str()).is_none()
                && let Some(shown) = self.terminals.showing(terminal.as_str())
            {
                self.start_monitor_of_pending(id.as_str(), &shown, terminal.as_str(), pending)
                    .await;
            }
        }
        for (_, monitor) in self.monitors.index.each() {
            for (candidate, terminal, recomputes) in monitor.rebuild_candidates().await {
                let mut seeded = false;
                if candidate.session().is_empty() {
                    if !terminal.is_empty()
                        && let Ok(info) = self
                            .backend
                            .session_info(self.life.ctx(), terminal.as_str())
                            .await
                    {
                        let view = candidate.snapshot();
                        let core = &view.record.core;
                        seeded = self
                            .seed_candidate_recovered_evidence(
                                &candidate,
                                &core.state,
                                core.state_since,
                                &info,
                            )
                            .await;
                    }
                    let facts = candidate.session_facts().await;
                    if facts.harness != SHELL && !facts.conversation.is_empty() {
                        candidate.ensure_transcript_watcher(&facts.path);
                    }
                }
                if !seeded && recomputes {
                    candidate.recompute().await;
                }
            }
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
        launch.record.conversation.native_id = held.native_id;
        launch.record.conversation.transcript_path = held.transcript_path;
        launch.record.conversation.forked = false;
        if let Some(loaded) = self.store.load_runtime_record(id).await {
            if !loaded.home_id.is_empty() {
                launch.record.conversation = loaded.record.conversation;
            }
            launch.cost = loaded.cost;
        }
        let links = Arc::new(self.recorded_links(id).await);
        let copied = self.copied_session(id).await;
        let sources = self.monitor_policy_sources().await;
        let (index, bound) = (self.monitors.index.clone(), id.to_string());
        let start = Start {
            session: SessionID::new(id),
            terminal: attn_protocol::TerminalID::new(terminal),
            conversation: launch.record.conversation.native_id.clone(),
            linked: launch.lifetime == Some(Lifetime::InServer),
            candidate: None,
            saved: None,
            fresh_cost: false,
            policy: self.monitor_policy_from(&sources, shown).await,
            launch: Box::pin(async move { launch }),
            on_start: Some(Box::new(move |monitor: &Arc<Monitor>, initial: View| {
                let mut committed = initial.clone();
                committed.record.pull_requests = links;
                index.bind(&bound, Some(monitor.clone()), committed, initial, copied);
            })),
        };
        self.monitor_registry().start(None, start).await;
    }
}
