use std::sync::{Arc, Weak};

use attn_foundation::crashpoint;
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_rt::{BoxFuture, pausepoint};
use attn_session_monitor::{After, ConversationOutcome, Home, Monitor, View, cost_change};
use attn_store::SessionPullRequestRecord;
use futures_util::future::BoxFuture as Borrowed;
use serde::Serialize;

use crate::prelude::*;
use crate::reactions::{Reacting, input_may_place, may_close_compacting};
use attnd_base::monitor::home::{CRASH_CONVERSATION_APPLIED, moved_the_view};
use attnd_base::monitor::index::Applying;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CRASH_BEFORE_LINK_RECORDED: &str = "pull-request-link-saved-before-record";

const SESSION_PULL_REQUEST_CHANGED: &str = "session.pull_request.changed";

#[derive(Serialize)]
struct PullRequestFact<'a> {
    pr_id: &'a str,
}

pub(super) struct MonitorHome {
    pub daemon: Weak<Daemon>,
    pub monitor: Weak<Monitor>,
}

impl Home for MonitorHome {
    fn apply_view(&self, view: View) -> Borrowed<'_, (bool, After)> {
        Box::pin(async move {
            let (Some(d), Some(monitor)) = (self.daemon.upgrade(), self.monitor.upgrade()) else {
                return (false, None);
            };
            let point = format!(
                "{}:{}",
                pausepoints::MONITOR_VIEW_APPLYING,
                view.record.core.state
            );
            pausepoint::at(&point).await;
            let applying = Applying {
                session: monitor.session(),
                monitor: Some(monitor),
                bridge: None,
                save: false,
            };
            d.apply_view(applying, view).await
        })
    }

    fn resolve_conversation(&self, view: View) -> Borrowed<'_, ConversationOutcome> {
        Box::pin(async move {
            let undecided = ConversationOutcome::default();
            let (Some(d), Some(monitor)) = (self.daemon.upgrade(), self.monitor.upgrade()) else {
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
                let shown = d.terminals.showing(&pending.terminal).unwrap_or_default();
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
                .resolve_monitor_conversation(&session, pending, Some(&monitor))
                .await;
            if outcome.kind.is_some_and(moved_the_view) {
                crashpoint::at(CRASH_CONVERSATION_APPLIED).await;
                pausepoint::at(pausepoints::CONVERSATION_MOVE_SAVED).await;
            }
            outcome
        })
    }
}

#[methods]
impl Daemon {
    /// Go's apply. What it answers runs once the monitor's own gate is open.
    pub(crate) async fn apply_view(
        self: &Arc<Self>,
        from: Applying<'_>,
        view: View,
    ) -> (bool, After) {
        let index = &self.monitors.index;
        let mut _connected = None;
        if let Some(bridge) = from.bridge {
            _connected = Some(index.outpost_apply.read().await);
            if !bridge.active() {
                return (false, None);
            }
        }
        let session = &*from.session;
        let unbound = async || {
            let core = &view.record.core;
            if !session.is_empty() && !core.epoch.is_empty() {
                let holds = index.release_holds_up_to(session, &core.epoch, core.revision);
                self.release_and_announce(holds).await;
            }
            (true, None)
        };
        let Some(binding) = from.binding(index) else {
            return unbound().await;
        };
        let mut committed = binding.committed.lock().await;
        let current = from.binding(index);
        if !current.is_some_and(|current| Arc::ptr_eq(&current, &binding)) {
            drop(committed);
            return unbound().await;
        }
        let previous = committed.applied.clone();
        let (prev_core, next_core) = (&previous.record.core, &view.record.core);
        let old = prev_core.epoch == next_core.epoch && prev_core.revision >= next_core.revision;
        if binding.copied || old {
            if !old {
                committed.applied = view.clone();
                index.commit_snapshot(session, &view);
                index.views_changed.send_replace(());
            }
            let taken = index.take_committed_facts(session, &next_core.epoch, next_core.revision);
            drop(committed);
            self.release_and_announce(taken.holds).await;
            if binding.copied {
                if input_may_place(&previous, &view) {
                    self.place_returned(session);
                }
                if may_close_compacting(&previous, &view) {
                    self.kick_compacting_close(session);
                }
            }
            return (true, None);
        }
        let saved = &committed.saved;
        let saved_core = &saved.record.core;
        if from.save
            && (saved_core.epoch != next_core.epoch || saved_core.revision < next_core.revision)
        {
            if self.save_applied(session, saved, &view).await.is_err() {
                return (false, None);
            }
            committed.saved = view.clone();
        }
        let linked = match self.record_pull_requests(session, &previous, &view).await {
            Ok(linked) => linked,
            Err(err) => {
                let applied = prev_core.revision;
                self.catch_up(&from, &binding, applied, Some(err));
                let holds = index.release_holds(session);
                drop(committed);
                self.release_and_announce(holds).await;
                return (false, None);
            }
        };
        committed.applied = view.clone();
        index.commit_snapshot(session, &view);
        let recoverable = next_core.state == STATE_RECOVERABLE || !next_core.live;
        self.sync_session_monitor_liveness(session, recoverable)
            .await;
        self.catch_up(&from, &binding, next_core.revision, None);
        let taken = index.take_committed_facts(session, &next_core.epoch, next_core.revision);
        let reacting = Reacting {
            session,
            previous: &previous,
            view: &view,
            committed: taken,
            linked,
            usage_changed: cost_change(&previous, &view).usage_changed,
        };
        let after: Option<BoxFuture<()>> = self.react_monitor_view(reacting).await;
        drop(committed);
        (true, after)
    }

    /// Whether a link is new.
    async fn record_pull_requests(
        &self,
        session: &str,
        previous: &View,
        view: &View,
    ) -> Result<bool, String> {
        let mut inserted = false;
        for (id, link) in view.record.pull_requests.iter() {
            let known = previous
                .record
                .pull_requests
                .get(id)
                .cloned()
                .unwrap_or_default();
            let target = |link: &attn_session_monitor::PullRequest| {
                (link.repository.clone(), link.number, link.url.clone())
            };
            if target(&known) == target(link) {
                continue;
            }
            crashpoint::at(CRASH_BEFORE_LINK_RECORDED).await;
            let record = SessionPullRequestRecord {
                session_id: session.into(),
                pr_id: id.clone(),
                repository: link.repository.clone(),
                number: link.number,
                url: link.url.clone(),
                ..SessionPullRequestRecord::default()
            };
            let now = attn_rt::clock::process().wall();
            let facts = vec![pull_request_fact(session, id)];
            let recorded = self
                .store
                .record_session_pull_request(record, now, facts)
                .await
                .map_err(|err| format!("pull request {id}: {err}"))?;
            inserted |= recorded;
        }
        Ok(inserted)
    }
}

pub(super) fn pull_request_fact(session: &str, id: &str) -> attn_rt::bus::Event {
    let payload = PullRequestFact { pr_id: id };
    attn_rt::bus::Event::with_payload(SESSION_PULL_REQUEST_CHANGED, session, &payload)
}
