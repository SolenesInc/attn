//! A harness that waits, started, for the next paired sender's question.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_harness::harness::{Kind, OneShotFailure, OneShotRequest, OneShotResult, Spare};
use attn_harness::headless;
use attn_rt::CancelCtx;
use attn_rt::clock::FuncTimer;
use tokio::sync::Mutex;

use crate::daemon::Daemon;

const EXPIRY_TIMER: &str = "model-call-spare-expiry";

// The user's "several hours" (plot s-jhntry, D4): a constant, not a setting.
const IN_USE_FOR: Duration = Duration::from_hours(4);

/// Held while a spare starts or ends, so a call that comes meanwhile takes that spare instead of a second one.
#[derive(Default)]
pub(crate) struct SpareSlot(Mutex<Slot>);

#[derive(Default)]
struct Slot {
    ready: Option<ReadySpare>,
    last_use: Option<SystemTime>,
    expiry: Option<FuncTimer>,
}

pub(crate) struct ReadySpare {
    harness: String,
    spare: Box<dyn Spare>,
}

impl ReadySpare {
    pub async fn answer(
        self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        let answered = self.spare.answer(ctx, req).await;
        self.spare.close().await;
        answered
    }
}

impl Daemon {
    pub(crate) async fn model_call_spare_used(self: &Arc<Self>) {
        let mut slot = self.monitors.spare.0.lock().await;
        let default = self.model_call_default_harness();
        slot.last_use = Some(self.clock.now());
        let d = self.clone();
        let life = &self.life;
        slot.expiry = Some(
            life.after_func(&self.clock, EXPIRY_TIMER, IN_USE_FOR, move || {
                Box::pin(async move { d.check_model_call_spare().await })
            }),
        );
        if slot
            .ready
            .as_ref()
            .is_none_or(|ready| ready.harness != default)
        {
            self.settle_spare(&mut slot).await;
        }
    }

    pub(super) async fn take_model_call_spare(
        self: &Arc<Self>,
        harness: &str,
    ) -> Option<ReadySpare> {
        let mut slot = self.monitors.spare.0.lock().await;
        let taken = slot.ready.take_if(|ready| ready.harness == harness)?;
        drop(slot);
        let d = self.clone();
        let next = async move { d.check_model_call_spare().await };
        self.life.go("modelCallSpareNext", next);
        Some(taken)
    }

    pub(crate) async fn check_model_call_spare(self: &Arc<Self>) {
        let mut slot = self.monitors.spare.0.lock().await;
        self.settle_spare(&mut slot).await;
    }

    async fn settle_spare(&self, slot: &mut Slot) {
        let wanted = self.model_call_default_harness();
        let refused = self.spare_refused(&wanted, slot.last_use).await;
        let stale = |ready: &mut ReadySpare| refused.is_some() || ready.harness != wanted;
        if let Some(ending) = slot.ready.take_if(stale) {
            let why = match &refused {
                Some(why) => why.clone(),
                None => format!("model calls now default to {wanted}"),
            };
            let harness = &ending.harness;
            self.logf(&format!(
                "model call spare: ending the {harness} spare: {why}"
            ));
            ending.spare.close().await;
        }
        if refused.is_some() || slot.ready.is_some() {
            return;
        }
        let Ok(adapter) = self.adapter(&wanted, Kind::Terminal) else {
            return;
        };
        let Some(starter) = adapter.spare_starter() else {
            return;
        };
        match starter.start_spare(self.life.ctx()).await {
            Ok(spare) => {
                slot.ready = Some(ReadySpare {
                    harness: wanted,
                    spare,
                });
            }
            Err(err) => self.logf(&format!(
                "model call spare: start {wanted}, so calls run cold: {err}"
            )),
        }
    }

    /// Why no harness is started ahead, or None to start one.
    async fn spare_refused(&self, harness: &str, last_use: Option<SystemTime>) -> Option<String> {
        if !headless::enabled() {
            return Some("headless tasks are off".into());
        }
        let idle = last_use.map(|at| self.clock.now().duration_since(at).unwrap_or_default());
        if idle.is_none_or(|idle| idle >= IN_USE_FOR) {
            return Some("no presence and no model call in 4 hours".into());
        }
        let paired = self.store.has_paired_senders().await.unwrap_or_else(|err| {
            self.logf(&format!("model call spare: read paired senders: {err}"));
            false
        });
        if !paired {
            return Some("no sender is paired".into());
        }
        let adapter = self.adapter(harness, Kind::Terminal).ok();
        let starts = adapter.is_some_and(|adapter| adapter.spare_starter().is_some());
        (!starts).then(|| format!("{harness} cannot start ahead"))
    }
}
