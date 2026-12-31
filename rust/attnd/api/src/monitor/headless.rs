use std::sync::Arc;

use attn_harness::harness::{OneShot, OneShotFailure, OneShotRequest, OneShotResult};
use attn_harness::headless::Task;
use attn_protocol::{ModelCall, SessionID};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::monitor::headless::outcome;
use attnd_state::daemon::Daemon;

/// A task's leave to ask one harness, for one profile.
pub struct HeadlessCall {
    pub d: Arc<Daemon>,
    pub task: Task,
    pub harness: String,
    pub session: SessionID,
    pub profile: String,
    pub one_shot: Arc<dyn OneShot>,
}

impl HeadlessCall {
    pub async fn run(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        self.run_counted(ctx, req).await.0
    }

    pub async fn run_counted(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> (Result<OneShotResult, OneShotFailure>, ModelCall) {
        let (d, model) = (&self.d, req.model.clone());
        let (started, began) = (d.clock.now(), d.clock.monotonic());
        let answered = self.answer(ctx, req).await;
        let took = d.clock.monotonic().saturating_sub(began);
        let result = match &answered {
            Ok(result) => result,
            Err(failure) => &failure.result,
        };
        let ended = outcome(ctx, answered.is_ok());
        let (harness, session) = (&self.harness, self.session.as_str());
        let call = d
            .model_call(
                self.task, harness, session, started, took, &model, result, ended,
            )
            .await;
        d.keep_model_call(&self.profile, call.clone()).await;
        (answered, call)
    }

    pub fn asked(&self, req: OneShotRequest) -> OneShotRequest {
        OneShotRequest {
            profile: self.profile.clone(),
            ..req
        }
    }

    pub async fn answer(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        self.one_shot.run(ctx, self.asked(req)).await
    }
}
