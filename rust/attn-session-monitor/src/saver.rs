use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use attn_harness::Error;
use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};
use attn_rt::clock::FuncTimer;
use attn_rt::{BoxFuture, pausepoint};
use futures_util::future::BoxFuture as Borrowed;
use tokio::sync::MutexGuard;
use tokio_util::sync::CancellationToken;

use crate::conversation::SavedConversation;
use crate::cost::{CostSave, SavedCost};
use crate::home::After;
use crate::pausepoints;
use crate::registry::{Locked, Monitor};
use crate::view::View;

pub const SAVE_RETRY_TIMER: &str = "monitorSaveRetry";

pub trait Saver: Send + Sync {
    fn save_runtime<'a>(
        &'a self,
        session: &'a str,
        saved: &'a View,
        view: &'a View,
        cost: Option<CostSave>,
    ) -> Borrowed<'a, Result<(), Error>>;

    /// Lets go of the saves up to the revision, and answers with what runs once the commit gate is open.
    fn release_save(&self, session: &str, epoch: &str, revision: u64) -> After;

    fn move_pending<'a>(
        &'a self,
        from: &'a str,
        to: &'a str,
        remaining: Vec<SavedConversation>,
        moved: Vec<SavedConversation>,
    ) -> Borrowed<'a, Result<(), Error>>;
}

pub(crate) async fn run_after(after: After) {
    if let Some(after) = after {
        after.await;
    }
}

fn newer_release(view: View, saved: View) -> View {
    let (v, s) = (&view.record.core, &saved.record.core);
    let other_epoch = !v.epoch.is_empty() && s.epoch != v.epoch;
    if s.epoch.is_empty() || other_epoch {
        return view;
    }
    match v.epoch.is_empty() || s.revision > v.revision {
        true => saved,
        false => view,
    }
}

#[derive(Default)]
pub(crate) struct SavedView {
    pub view: View,
    pub force: bool,
    pub cost: SavedCost,
    retry: Option<(u64, FuncTimer)>,
    retry_delay: Duration,
}

/// The apply of a view that proposes a conversation, which runs beside the publish that started it.
pub(crate) struct ConversationApply {
    revision: u64,
    resolving: AtomicBool,
    applied: AtomicBool,
    done: CancellationToken,
}

impl ConversationApply {
    fn new(revision: u64) -> Arc<ConversationApply> {
        Arc::new(ConversationApply {
            revision,
            resolving: AtomicBool::new(false),
            applied: AtomicBool::new(false),
            done: CancellationToken::new(),
        })
    }

    /// For a view whose proposal is no longer the first: older than any view, and done.
    fn head_moved() -> Arc<ConversationApply> {
        let moved = ConversationApply::new(0);
        moved.done.cancel();
        moved
    }
}

type Queued = Option<Arc<ConversationApply>>;

impl Locked<'_> {
    fn saves_await_apply(&self) -> bool {
        let applying = self.conversation_applying.as_ref();
        applying.is_some_and(|apply| !apply.resolving.load(Ordering::Acquire))
    }

    pub(crate) fn retry_save(&mut self) {
        if self.saved.retry.is_some() || self.stopped || self.host().life().ended() {
            return;
        }
        let delay = match self.saved.retry_delay {
            Duration::ZERO => BACKOFF_BASE,
            delay => (delay * 2).min(BACKOFF_CAP),
        };
        self.saved.retry_delay = delay;
        self.timers += 1;
        let (monitor, id) = (self.monitor.clone(), self.timers);
        let host = self.host();
        let timer = host
            .life()
            .after_func(host.clock(), SAVE_RETRY_TIMER, delay, move || {
                Box::pin(async move {
                    let due = monitor
                        .lock()
                        .saved
                        .retry
                        .take_if(|(retry, _)| *retry == id);
                    if due.is_some() {
                        monitor.refresh().await;
                    }
                })
            });
        self.saved.retry = Some((id, timer));
    }

    pub(crate) fn stop_save_retry(&mut self) {
        self.saved.retry = None;
        self.saved.retry_delay = Duration::ZERO;
    }
}

impl Monitor {
    pub fn session(self: &Arc<Self>) -> String {
        self.lock().session.clone()
    }

    pub(crate) fn release_save(self: &Arc<Self>, view: &View) -> After {
        let saver = self.registry.saver.as_ref()?;
        let session = self.session();
        let core = &view.record.core;
        if core.epoch.is_empty() || session.is_empty() {
            return None;
        }
        saver.release_save(&session, &core.epoch, core.revision)
    }

    /// Opens the gate, after it let go of the view's save unless an apply still needs that.
    async fn open_gate(self: &Arc<Self>, gate: MutexGuard<'_, ()>, view: &View) {
        let awaits_apply = self.lock().saves_await_apply();
        let after = match awaits_apply {
            true => None,
            false => self.release_save(view),
        };
        drop(gate);
        run_after(after).await;
    }

    pub(crate) async fn release_save_if_idle(self: &Arc<Self>, view: &View) {
        if !view.record.core.epoch.is_empty() {
            let gate = self.commit_gate.lock().await;
            self.open_gate(gate, view).await;
        }
    }

    pub async fn publish(self: &Arc<Self>, view: View) -> bool {
        self.publish_or_queue(view).await.0
    }

    pub(crate) async fn publish_acknowledged(self: &Arc<Self>, mut view: View) -> bool {
        loop {
            let revision = view.record.core.revision;
            let (applied, queued) = self.publish_or_queue(view).await;
            let Some(queued) = queued else {
                return applied;
            };
            pausepoint::at(pausepoints::CONVERSATION_APPLY_AWAITED).await;
            queued.done.cancelled().await;
            if queued.revision >= revision {
                return queued.applied.load(Ordering::Acquire);
            }
            view = self.lock().view();
        }
    }

    async fn publish_or_queue(self: &Arc<Self>, view: View) -> (bool, Queued) {
        let gate = self.commit_gate.lock().await;
        self.publish_in_gate(gate, view).await
    }

    pub(crate) async fn publish_in_gate(
        self: &Arc<Self>,
        gate: MutexGuard<'_, ()>,
        mut view: View,
    ) -> (bool, Queued) {
        let (stopped, unbound) = {
            let locked = self.lock();
            (locked.stopped, locked.session.is_empty())
        };
        if !stopped && unbound {
            self.trace_applied(&view);
            self.save_progress().await;
            drop(gate);
            if view.record.core.turn.opened_at.is_some() {
                pausepoint::at(pausepoints::CONVERSATION_CANDIDATE_TURN).await;
            }
            return (true, None);
        }
        if stopped || !self.save_in_gate(&view).await {
            let saved = self.lock().saved.view.clone();
            self.open_gate(gate, &saved).await;
            return (false, None);
        }
        let already_applied = {
            let locked = self.lock();
            if locked.saved.view.record.core.revision > view.record.core.revision {
                view = locked.saved.view.clone();
            }
            locked.applied_revision >= view.record.core.revision
                && !locked.saved.force
                && view.pending_conversation.observation.native_id.is_empty()
        };
        if already_applied {
            self.open_gate(gate, &view).await;
            return (true, None);
        }
        let pending_saved = self.save_pending().await;
        let (saved, head_moved, applying) = {
            let locked = self.lock();
            let moved = view.pending_conversation != locked.pending_head();
            let applying = locked.conversation_applying.clone();
            (locked.saved.view.clone(), moved, applying)
        };
        if !pending_saved || head_moved {
            self.open_gate(gate, &newer_release(view, saved)).await;
            let moved = pending_saved.then(ConversationApply::head_moved);
            return (pending_saved, moved);
        }
        if applying.is_some() {
            self.open_gate(gate, &view).await;
            return (true, applying);
        }
        if view.pending_conversation.observation.native_id.is_empty() {
            let (applied, after) = self.apply_in_gate(&view).await;
            let release = match applied {
                true => None,
                false => self.release_save(&view),
            };
            drop(gate);
            run_after(after).await;
            run_after(release).await;
            return (applied, None);
        }
        let apply = ConversationApply::new(view.record.core.revision);
        self.lock().conversation_applying = Some(apply.clone());
        drop(gate);
        let host = &self.registry.host;
        let settled = host.clock().hold();
        let work = self.apply_conversation(view.clone(), apply.clone());
        let started = host.life().go("applyMonitorConversation", async move {
            work.await;
            drop(settled);
        });
        if started {
            return (true, Some(apply));
        }
        let gate = self.commit_gate.lock().await;
        let saved = {
            let mut locked = self.lock();
            locked.conversation_applying = None;
            locked.saved.view.clone()
        };
        let after = self.release_save(&newer_release(view, saved));
        drop(gate);
        apply.done.cancel();
        run_after(after).await;
        (false, None)
    }

    async fn apply_in_gate(self: &Arc<Self>, view: &View) -> (bool, After) {
        let (applied, after) = self.home.apply_view(view.clone()).await;
        if applied {
            let mut locked = self.lock();
            locked.applied_revision = locked.applied_revision.max(view.record.core.revision);
        }
        (applied, after)
    }

    fn apply_conversation(
        self: &Arc<Self>,
        mut view: View,
        apply: Arc<ConversationApply>,
    ) -> BoxFuture<()> {
        let monitor = self.clone();
        Box::pin(async move {
            let gate = monitor.commit_gate.lock().await;
            {
                let locked = monitor.lock();
                let saved = &locked.saved.view;
                if saved.record.core.revision > view.record.core.revision
                    && saved.pending_conversation == view.pending_conversation
                {
                    view = saved.clone();
                }
            }
            let (applied, after) = monitor.apply_in_gate(&view).await;
            apply.resolving.store(applied, Ordering::Release);
            drop(gate);
            run_after(after).await;
            if applied {
                let outcome = monitor.home.resolve_conversation(view.clone()).await;
                if !outcome.conversation.is_empty() {
                    let host = &monitor.registry.host;
                    host.conversation_applied(&monitor, outcome).await;
                }
                pausepoint::at(pausepoints::CONVERSATION_SETTLED).await;
            }
            let gate = monitor.commit_gate.lock().await;
            let (saved, refreshes) = {
                let mut locked = monitor.lock();
                locked.conversation_applying = None;
                let newer = locked.revision > view.record.core.revision;
                let moved = locked.pending_head() != view.pending_conversation;
                if !applied {
                    locked.retry_save();
                }
                (locked.saved.view.clone(), applied && (newer || moved))
            };
            let target = newer_release(view, saved);
            let after = match refreshes {
                true => None,
                false => monitor.release_save(&target),
            };
            drop(gate);
            apply.applied.store(applied, Ordering::Release);
            apply.done.cancel();
            run_after(after).await;
            if refreshes && !monitor.refresh().await {
                monitor.release_save_if_idle(&target).await;
            }
        })
    }

    pub(crate) async fn save(self: &Arc<Self>, view: &View) -> bool {
        let _gate = self.commit_gate.lock().await;
        self.save_in_gate(view).await
    }

    async fn save_in_gate(self: &Arc<Self>, view: &View) -> bool {
        let session = self.session();
        let saver = self.registry.saver.as_ref();
        let Some(saver) = saver.filter(|_| !session.is_empty()) else {
            self.trace_applied(view);
            return true;
        };
        let _saving = self.saving.lock().await;
        let (saved, cost, changed_cost) = {
            let locked = self.lock();
            if locked.stopped {
                return false;
            }
            if !locked.saved.force
                && locked.saved.view.record.core.revision >= view.record.core.revision
            {
                return true;
            }
            let cost = SavedCost {
                initialized: locked.cost_initialized,
                sources: locked.cost.clone(),
            };
            let changed = cost.save_after(&locked.saved.cost);
            (locked.saved.view.clone(), cost, changed)
        };
        let done = saver
            .save_runtime(&session, &saved, view, changed_cost)
            .await;
        if let Err(err) = done {
            self.lock().retry_save();
            self.log(format!("monitor save failed: session={session}: {err}"));
            return false;
        }
        let point = format!(
            "{}:{}",
            pausepoints::MONITOR_RUNTIME_SAVED,
            view.record.core.state
        );
        pausepoint::at(&point).await;
        {
            let mut locked = self.lock();
            locked.saved.view = view.clone();
            locked.saved.force = false;
            locked.saved.cost = cost;
            locked.stop_save_retry();
        }
        self.trace_applied(view);
        true
    }

    pub async fn refresh(self: &Arc<Self>) -> bool {
        let view = self.lock().view();
        self.publish(view).await
    }
}
