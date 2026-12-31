//! The views of an outpost's sessions: the outpost sends each newer one to its home, and the home applies them.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use attn_foundation::crashpoint;
use attn_harness::attention;
use attn_harness::harness::chat_anchor;
use attn_harness::runtime::StandingVerdict;
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_links::bridge::Conn;
use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};
use attn_protocol as protocol;
use attn_protocol::{ApplyMonitorViewMessage, ApplyMonitorViewResult};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_session_monitor::{
    Cause, ConversationOutcome, ConversationOutcomeKind, Monitor, Origin, View,
};

use crate::prelude::*;
use attnd_base::monitor::index::Committing;
use attnd_base::monitor::{CRASH_CONVERSATION_APPLIED, moved_the_view};
use attnd_base::pausepoints::{
    CONVERSATION_DECISION, CONVERSATION_MOVE_SAVED, OUTPOST_VIEWS_SENDING,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::machines::bridge_session::BridgeSession;

const RETRY_TIMER: &str = "outpost-views-retry";

static RECOVERY_EPOCH: AtomicU64 = AtomicU64::new(0);

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::apply_monitor_view);
}

fn shown_outcome(outcome: ConversationOutcome) -> Option<protocol::ConversationOutcome> {
    (!outcome.conversation.is_empty()).then(|| protocol::ConversationOutcome {
        conversation: outcome.conversation,
        kind: outcome
            .kind
            .map_or("", ConversationOutcomeKind::as_str)
            .into(),
        reason: Some(outcome.reason).filter(|reason| !reason.is_empty()),
    })
}

#[methods]
impl Daemon {
    async fn apply_monitor_view(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ApplyMonitorViewMessage,
    ) -> Result<ApplyMonitorViewResult, PartError> {
        let session = &*m.session_id;
        let origin = self.origin_of(&ctx);
        if let Some(origin) = &origin
            && self.session_host(session).await != origin.host
        {
            return Err(format!("session {session} does not run on {}", origin.name).into());
        }
        let view: View = serde_json::from_str(&m.view)?;
        if view.record.core.epoch != m.epoch {
            return Err("monitor epoch differs from its view".into());
        }
        let proposed = view.pending_conversation.clone();
        let bridge = origin.as_ref().map(|origin| &*origin.session);
        if !self.apply_home_view(session, view, bridge).await {
            return Err("monitor view was not applied".into());
        }
        if !proposed.terminal.is_empty() {
            let shown = self.terminals.showing(&proposed.terminal);
            let shown = shown.unwrap_or_default();
            let held = self
                .store
                .across_profiles("outpost monitor view checks held conversation across profiles")
                .session_conversation(&shown)
                .await
                .native_id;
            if !held.is_empty() && held != proposed.observation.native_id {
                pausepoint::at(CONVERSATION_DECISION).await;
            }
        }
        let resolved = self.resolve_monitor_conversation(session, &proposed, None);
        let outcome = resolved.await;
        if outcome.kind.is_some_and(moved_the_view) {
            crashpoint::at(CRASH_CONVERSATION_APPLIED).await;
            pausepoint::at(CONVERSATION_MOVE_SAVED).await;
        }
        Ok(ApplyMonitorViewResult {
            outcome: shown_outcome(outcome),
        })
    }

    /// An outpost knows no bots, so it opens a turn when a worker stops. Only a turn that the worker asked for stays open.
    async fn without_a_workers_own_turn(&self, session: &str, mut view: View) -> View {
        let turn = &view.record.core.turn;
        let owed = turn.opened_at > turn.settled_at;
        let asked_for = attention::turn_by_agent(turn.opened_at, turn.settled_at, turn.agent_at);
        if owed && !asked_for && self.bot_of_worker(session).await.is_some() {
            view.record.core.turn.opened_at = None;
        }
        view
    }

    /// Whether the view of a session of another machine is this home's now. It is too when the home has no such session.
    pub async fn apply_home_view(
        self: &Arc<Self>,
        session: &str,
        view: View,
        bridge: Option<&BridgeSession>,
    ) -> bool {
        if self
            .store
            .across_profiles("outpost monitor view checks whether session exists on home")
            .session(session)
            .await
            .is_none()
        {
            return true;
        }
        let view = self.without_a_workers_own_turn(session, view).await;
        let index = &self.monitors.index;
        if index.binding(session).is_none() {
            let stored = self.stored_runtime_view(session).await.unwrap_or_default();
            index.bind_if_absent(session, stored);
        }
        let from = Committing {
            session: session.into(),
            monitor: None,
            bridge,
        };
        match self.commit_runtime(from, view, None).await {
            Ok(after) => {
                if let Some(after) = after {
                    after.await;
                }
                true
            }
            Err(err) => {
                self.logf(&format!(
                    "outpost view commit failed: session={session}: {err}"
                ));
                false
            }
        }
    }

    /// Sends the home each view of this machine's agents that it does not have, until the bridge ends.
    pub async fn send_outpost_views(self: &Arc<Self>, ctx: &CancelCtx, conn: &Conn) {
        pausepoint::at(OUTPOST_VIEWS_SENDING).await;
        let mut acknowledged = HashMap::new();
        let mut retry: Option<Duration> = None;
        let mut changes = self.monitors.index.views_changed.subscribe();
        loop {
            changes.mark_unchanged();
            let sent = self.send_newer_views(ctx, &mut acknowledged).await;
            let mut again = None;
            match sent {
                Ok(()) => retry = None,
                Err(err) => {
                    let wait = retry.map_or(BACKOFF_BASE, |last| (last * 2).min(BACKOFF_CAP));
                    retry = Some(wait);
                    let shown = golang::duration_string(wait);
                    self.logf(&format!("outpost views: {err}; sending again in {shown}"));
                    again = Some(self.clock.new_timer(RETRY_TIMER, wait));
                }
            }
            let due = async {
                match &mut again {
                    Some(timer) => {
                        timer.fired().await;
                    }
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = changes.changed() => {}
                () = due => {}
                () = conn.done() => return,
                _ = ctx.done() => return,
            }
        }
    }

    async fn send_newer_views(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        acknowledged: &mut HashMap<String, View>,
    ) -> Result<(), PartError> {
        let live = self.live_terminals().await;
        let nothing_sent = View::default();
        for (id, monitor) in self.monitors.index.each() {
            if !self.monitors.index.copied(&id) {
                continue;
            }
            let Some(view) = self.committed_session_view(&id) else {
                continue;
            };
            let terminal = &view.key.terminal;
            let shown = self.terminals.of(&id);
            let running = match shown.is_empty() {
                true => live.contains(terminal),
                false => shown.iter().any(|shown| live.contains(shown)),
            };
            if !running && *terminal != chat_anchor(&id) && view.record.exit.is_none() {
                continue;
            }
            let previous = acknowledged.get(&id).unwrap_or(&nothing_sent);
            let same_epoch = previous.record.core.epoch == view.record.core.epoch;
            if same_epoch && previous.record.core.revision >= view.record.core.revision {
                continue;
            }
            let message = ApplyMonitorViewMessage {
                session_id: id.clone(),
                epoch: view.record.core.epoch.clone(),
                view: golang::json(&view)?,
                ..ApplyMonitorViewMessage::default()
            };
            let result: ApplyMonitorViewResult = self.call(ctx, message).await?;
            if let Some(outcome) = result.outcome {
                self.apply_outpost_conversation(&monitor, outcome).await;
            }
            let known = same_epoch && previous.record.exit == view.record.exit;
            let exit = view.record.exit.clone().filter(|exit| !exit.held && !known);
            acknowledged.insert(id, view);
            if let Some(exit) = exit {
                monitor.record_exit_published(&exit).await;
            }
        }
        Ok(())
    }

    async fn apply_outpost_conversation(
        self: &Arc<Self>,
        monitor: &Arc<Monitor>,
        reply: protocol::ConversationOutcome,
    ) {
        let outcome = ConversationOutcome {
            conversation: reply.conversation,
            kind: ConversationOutcomeKind::read(&reply.kind),
            reason: reply.reason.unwrap_or_default(),
            ..ConversationOutcome::default()
        };
        self.conversation_applied(monitor, outcome).await;
    }

    /// Marks a session whose agent no longer runs as one that can start again. The home does it itself for a session of
    /// another machine, whose monitor is gone.
    pub async fn recover_session_state(self: &Arc<Self>, id: &str) {
        if self.session_host(id).await.is_empty() {
            return self.lose_runtime(id, Cause::StartupRecovery).await;
        }
        let mut view = self.runtime_view(id).await;
        let now = Some(self.clock.wall());
        StandingVerdict::preserve_waiting(
            &mut view.record.standing_verdict,
            &view.record.core.state,
            view.record.core.state_since,
            &view.record.core.failure,
        );
        let core = &mut view.record.core;
        core.state = STATE_RECOVERABLE.into();
        core.state_since = now;
        core.state_updated = now;
        core.state_sequence += 1;
        core.state_reason.clear();
        core.quiet = false;
        core.silent = false;
        core.failure.clear();
        core.pick_failure.clear();
        core.live = false;
        let recovery = RECOVERY_EPOCH.fetch_add(1, Ordering::Relaxed) + 1;
        core.epoch = format!("home:{}:{recovery}", self.daemon_instance_id);
        core.revision = 1;
        view.state_origin = Origin::default();
        view.state_cause = Cause::StartupRecovery.name();
        view.state_touch = false;
        view.state_broadcast = true;
        self.apply_home_view(id, view, None).await;
        self.mark_session_recoverable(id).await;
    }
}
