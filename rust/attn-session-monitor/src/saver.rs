use std::sync::Arc;
use std::time::Duration;

use attn_machine::jobs::{BACKOFF_BASE, BACKOFF_CAP};
use attn_rt::clock::FuncTimer;
use attn_rt::{BoxFuture, pausepoint};
use tokio::sync::MutexGuard;

use crate::conversation::ConversationReceipt;
use crate::cost::SavedCost;
use crate::home::After;
use crate::pausepoints;
use crate::registry::{Locked, Monitor};
use crate::view::{Conversation, View};

pub const SAVE_RETRY_TIMER: &str = "monitorSaveRetry";

async fn run_after(after: After) {
    if let Some(after) = after {
        after.await;
    }
}

fn same_pending_head(
    started_conversation: &Conversation,
    started_receipt: Option<&Arc<ConversationReceipt>>,
    current_conversation: &Conversation,
    current_receipt: Option<&Arc<ConversationReceipt>>,
) -> bool {
    match (started_receipt, current_receipt) {
        (Some(started), Some(current)) => Arc::ptr_eq(started, current),
        (None, None) => started_conversation == current_conversation,
        _ => false,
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

impl Locked<'_> {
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

    pub async fn publish(self: &Arc<Self>, view: View) -> bool {
        let gate = self.publish_lock.lock().await;
        self.publish_in_gate(gate, view).await
    }

    pub(crate) async fn publish_in_gate(
        self: &Arc<Self>,
        gate: MutexGuard<'_, ()>,
        mut view: View,
    ) -> bool {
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
            return true;
        }
        let Ok(after) = self.commit_in_gate(&view).await else {
            drop(gate);
            return false;
        };
        let needs_pending = {
            let locked = self.lock();
            if locked.saved.view.record.core.epoch == view.record.core.epoch
                && locked.saved.view.record.core.revision > view.record.core.revision
            {
                view = locked.saved.view.clone();
            }
            locked.pending_dirty || !view.pending_conversation.observation.native_id.is_empty()
        };
        if !needs_pending {
            drop(gate);
            run_after(after).await;
            return true;
        }
        let pending_saved = self.save_pending().await;
        let head_receipt = {
            let mut locked = self.lock();
            let same_head = view.pending_conversation == locked.pending_head();
            if !pending_saved
                || !same_head
                || locked.conversation_applying
                || view.pending_conversation.observation.native_id.is_empty()
            {
                None
            } else {
                locked.conversation_applying = true;
                Some(locked.pending_head_receipt())
            }
        };
        let Some(head_receipt) = head_receipt else {
            drop(gate);
            run_after(after).await;
            return pending_saved;
        };
        drop(gate);
        run_after(after).await;
        let host = &self.registry.host;
        let settled = host.clock().hold();
        let work = self.apply_conversation(view, head_receipt);
        let started = host.life().go("applyMonitorConversation", async move {
            work.await;
            drop(settled);
        });
        if started {
            return true;
        }
        self.lock().conversation_applying = false;
        false
    }

    fn apply_conversation(
        self: &Arc<Self>,
        view: View,
        head_receipt: Option<Arc<ConversationReceipt>>,
    ) -> BoxFuture<()> {
        let monitor = self.clone();
        Box::pin(async move {
            let host = &monitor.registry.host;
            let outcome = host.resolve_conversation(&monitor, view.clone()).await;
            if !outcome.conversation.is_empty() {
                host.conversation_applied(&monitor, outcome).await;
            }
            pausepoint::at(pausepoints::CONVERSATION_SETTLED).await;
            let refreshes = {
                let _gate = monitor.publish_lock.lock().await;
                let mut locked = monitor.lock();
                locked.conversation_applying = false;
                let unsaved = locked.saved.force
                    || locked.saved.view.record.core.epoch != monitor.epoch
                    || locked.revision > locked.saved.view.record.core.revision;
                let current_conversation = locked.pending_head();
                let current_receipt = locked.pending_head_receipt();
                let advanced = !current_conversation.observation.native_id.is_empty()
                    && !same_pending_head(
                        &view.pending_conversation,
                        head_receipt.as_ref(),
                        &current_conversation,
                        current_receipt.as_ref(),
                    );
                !locked.stopped && (unsaved || advanced || locked.pending_dirty)
            };
            if refreshes {
                monitor.refresh().await;
            }
        })
    }

    pub(crate) async fn commit_view(self: &Arc<Self>, view: &View) -> bool {
        let gate = self.publish_lock.lock().await;
        let committed = self.commit_in_gate(view).await;
        drop(gate);
        match committed {
            Ok(after) => {
                run_after(after).await;
                true
            }
            Err(()) => false,
        }
    }

    async fn commit_in_gate(self: &Arc<Self>, view: &View) -> Result<After, ()> {
        let (session, cost, changed_cost) = {
            let locked = self.lock();
            if locked.stopped {
                return Err(());
            }
            if locked.session.is_empty() {
                drop(locked);
                self.trace_applied(view);
                return Ok(None);
            }
            if !locked.saved.force
                && locked.saved.view.record.core.epoch == view.record.core.epoch
                && locked.saved.view.record.core.revision >= view.record.core.revision
            {
                return Ok(None);
            }
            let cost = SavedCost {
                initialized: locked.cost_initialized,
                sources: locked.cost.clone(),
            };
            let changed = cost.save_after(&locked.saved.cost);
            (locked.session.clone(), cost, changed)
        };
        let after = match self
            .registry
            .host
            .commit_runtime(self, view.clone(), changed_cost)
            .await
        {
            Ok(after) => after,
            Err(err) => {
                self.lock().retry_save();
                self.log(format!("monitor save failed: session={session}: {err}"));
                return Err(());
            }
        };
        {
            let mut locked = self.lock();
            locked.saved.view = view.clone();
            locked.saved.force = false;
            locked.saved.cost = cost;
            locked.stop_save_retry();
        }
        Ok(after)
    }

    pub async fn refresh(self: &Arc<Self>) -> bool {
        let view = self.lock().view();
        self.publish(view).await
    }
}
