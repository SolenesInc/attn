use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::crashpoint;
use attn_git::git::BranchInfo;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, Conversation, ConversationRef, Custody, Input, Lifetime as SessionLifetime, Outcome,
    SessionFacts, TerminalID, typed_conversation,
};
use attn_protocol::SessionID;
use attn_rt::{CancelCtx, Clock, Lifetime, pausepoint};
use attn_session_monitor::{
    After, ClassifyRequest, ConversationOutcome, CostSave, Host, Monitor, Run, SavedConversation,
    TitleError, View,
};
use futures_util::future::BoxFuture;

use crate::commit::encode_pending;
use crate::prelude::*;
use attnd_base::monitor::index::Committing;
use attnd_base::monitor::{CRASH_CONVERSATION_APPLIED, moved_the_view};
use attnd_base::pausepoints;
use attnd_state::conversations::agent_close_compact::PluginCompactTarget;
use attnd_state::daemon::Daemon;

const GONE: &str = "the daemon has stopped";

const IDENTITY_READ: GitTask = GitTask::deferred(GitTaskKind::SessionIdentity);

pub(super) struct MonitorHost {
    pub daemon: Weak<Daemon>,
    pub life: Lifetime,
    pub clock: Clock,
    pub debug: bool,
}

impl MonitorHost {
    pub fn daemon(&self) -> Result<Arc<Daemon>, Error> {
        self.daemon.upgrade().ok_or_else(|| GONE.into())
    }
}

impl Host for MonitorHost {
    fn life(&self) -> &Lifetime {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn log(&self, line: String) {
        if let Some(d) = self.daemon.upgrade() {
            d.logf(&line);
        }
    }

    fn debug(&self) -> bool {
        self.debug
    }

    fn commit_runtime<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        view: View,
        cost: Option<CostSave>,
    ) -> BoxFuture<'a, Result<After, Error>> {
        Box::pin(async move {
            let d = self.daemon()?;
            let from = Committing {
                session: SessionID::new(monitor.session()),
                monitor: Some(monitor.clone()),
                bridge: None,
            };
            d.commit_runtime(from, view, cost).await
        })
    }

    fn resolve_conversation<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        view: View,
    ) -> BoxFuture<'a, ConversationOutcome> {
        Box::pin(async move {
            let undecided = ConversationOutcome::default();
            let Some(d) = self.daemon.upgrade() else {
                return undecided;
            };
            let session = monitor.session();
            let pending = &view.pending_conversation;
            let native = &pending.observation.native_id;
            if d.monitors.index.copied(&session) {
                let current = &view.record.conversation.native_id;
                if !pending.terminal.is_empty() && !current.is_empty() && native != current {
                    pausepoint::at(pausepoints::OUTPOST_CONVERSATION_APPLIED).await;
                }
                return undecided;
            }
            if !native.is_empty() && pending.terminal.is_empty() {
                pausepoint::at(pausepoints::CONVERSATION_REPORT_READY).await;
            }
            if !native.is_empty() && !pending.terminal.is_empty() {
                let shown = d
                    .terminals
                    .showing(pending.terminal.as_str())
                    .unwrap_or_default();
                let held = d
                    .store
                    .across_profiles(
                        "checks the shown session's bound conversation before conversation decision",
                    )
                    .session_conversation(&shown)
                    .await
                    .native_id;
                if !held.is_empty() && held != *native {
                    pausepoint::at(pausepoints::CONVERSATION_DECISION).await;
                }
            }
            if !monitor.still_proposes(pending) {
                return undecided;
            }
            let outcome = d
                .resolve_monitor_conversation(&session, pending, Some(monitor))
                .await;
            if outcome.kind.as_ref().is_some_and(moved_the_view) {
                crashpoint::at(CRASH_CONVERSATION_APPLIED).await;
                pausepoint::at(pausepoints::CONVERSATION_MOVE_SAVED).await;
            }
            outcome
        })
    }

    fn move_pending<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        remaining: Vec<SavedConversation>,
        moved: Vec<SavedConversation>,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.daemon()?;
            let mut pending = HashMap::from([(SessionID::new(from), encode_pending(&remaining))]);
            pending.insert(SessionID::new(to), encode_pending(&moved));
            d.store.save_session_pending_conversations(pending).await?;
            Ok(())
        })
    }

    fn classify<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        request: ClassifyRequest,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move { self.daemon()?.run_classifier(ctx, request).await })
    }

    fn read_branch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        directory: &'a str,
    ) -> BoxFuture<'a, Result<BranchInfo, Error>> {
        Box::pin(async move {
            let d = self.daemon()?;
            Ok(d.read_branch_info(ctx, IDENTITY_READ, directory).await?)
        })
    }

    fn read_screen<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            let d = self.daemon()?;
            let read = d.backend.read_text(ctx, terminal, "screen", 0).await?;
            Ok(read.text)
        })
    }

    fn live_terminals<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async move {
            let daemon = self.daemon.upgrade();
            let live = daemon.map(|d| d.backend.terminal_ids()).unwrap_or_default();
            live.into_iter().map(TerminalID::new).collect()
        })
    }

    fn view_owner(&self, terminal: &str) -> String {
        let daemon = self.daemon.upgrade();
        let shown = daemon.and_then(|d| d.terminals.showing(terminal));
        shown.unwrap_or_default()
    }

    fn input<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { Ok(self.daemon()?.backend.input(ctx, terminal, data).await?) })
    }

    fn place_input<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
        within: Duration,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let d = self.daemon()?;
            Ok(d.backend.place_input(ctx, terminal, data, within).await?)
        })
    }

    fn conversation(&self, facts: &SessionFacts) -> Box<dyn Conversation> {
        let Some(d) = self.daemon.upgrade() else {
            return typed_conversation(Some(GONE.into()));
        };
        let facts = SessionFacts {
            kind: d.monitors.index.kind(facts.session.as_str()),
            ..facts.clone()
        };
        let conversation = d
            .adapter_of(&facts.harness, facts.kind)
            .conversation(&facts);
        let by_plugin = facts.lifetime != Some(SessionLifetime::InServer)
            && !facts.run_owner.is_empty()
            && !facts.run.is_empty()
            && facts.route == "direct"
            && !facts.conversation.is_empty();
        if !by_plugin {
            return conversation;
        }
        Box::new(PluginCompaction {
            conversation,
            daemon: self.daemon.clone(),
            session: facts.session,
            target: PluginCompactTarget {
                plugin: facts.run_owner,
                run: facts.run,
                conversation: facts.conversation,
            },
        })
    }

    fn locate_transcript(&self, conversation: ConversationRef) -> BoxFuture<'_, String> {
        Box::pin(async move {
            let Some(d) = self.daemon.upgrade() else {
                return String::new();
            };
            let conversations = d.conversations_of(&conversation).await;
            conversations.locate(&conversation).await
        })
    }

    fn adapter(&self, session: &str, agent: &str) -> Arc<dyn Adapter> {
        match self.daemon.upgrade() {
            Some(d) => d.adapter_of(agent, d.monitors.index.kind(session)),
            None => Arc::new(attnd_base::sessions::no_harness::NoHarness),
        }
    }

    fn note_key(&self, terminal: &str, at: Duration) {
        if let Some(d) = self.daemon.upgrade() {
            d.terminals.note_key(terminal, at);
        }
    }

    fn last_key(&self, terminal: &str) -> Option<Duration> {
        self.daemon.upgrade()?.terminals.last_key_of(terminal)
    }

    fn enqueue_title<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        conversation: &'a str,
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), TitleError>> {
        Box::pin(async move {
            match self.daemon.upgrade() {
                Some(d) => {
                    d.enqueue_session_title(monitor, conversation.into(), source.into())
                        .await
                }
                None => Err(TitleError::NoRunner),
            }
        })
    }

    fn messages_added(&self, session: &str) {
        if let Some(d) = self.daemon.upgrade() {
            d.messages_may_be_new(session);
        }
    }

    fn conversation_applied<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        outcome: ConversationOutcome,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(d) = self.daemon.upgrade() {
                d.conversation_applied(monitor, outcome).await;
            }
        })
    }

    fn run_ended<'a>(&'a self, monitor: &'a Arc<Monitor>, run: Run) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(d) = self.daemon.upgrade() {
                d.record_run_ended(&monitor.session(), run).await;
            }
        })
    }
}

/// Tells the close that waits for a compaction which run of a plugin was asked for it.
struct PluginCompaction {
    conversation: Box<dyn Conversation>,
    daemon: Weak<Daemon>,
    session: SessionID,
    target: PluginCompactTarget,
}

impl Conversation for PluginCompaction {
    fn deliver<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        self.conversation.deliver(ctx, input)
    }

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody> {
        Box::pin(async move {
            let id = input.id.clone();
            let daemon = self.daemon.upgrade();
            let Some(d) = daemon.filter(|d| {
                let compactions = &d.conversations.compactions;
                compactions.bind_plugin(self.session.as_str(), &id, &self.target)
            }) else {
                return Custody {
                    reason: "the compact request is no longer pending".into(),
                    ..Custody::default()
                };
            };
            let custody = self.conversation.compact(ctx, input).await;
            let may_run = custody.outcome == Outcome::Taken
                || (custody.outcome == Outcome::Deferred && custody.uncertain);
            if !may_run {
                let compactions = &d.conversations.compactions;
                compactions.unbind_plugin(self.session.as_str(), &id, &self.target);
            }
            custody
        })
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.conversation.can_compact()
    }
}
