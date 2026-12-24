use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_claude_sdk::claudesdk::query::{self, PrewarmParams, Prompt};
use attn_claude_sdk::claudesdk::{self, ClaimOptions};
use attn_harness::harness::{
    Bound, Host, OneShotFailure, OneShotRequest, OneShotResult, Spare, SpareUnusable, user_env,
};
use attn_harness::headless::{self, TaskRequest, classify_failure, one_shot_result};
use attn_harness::{Error, Scratch};
use attn_rt::{CancelCtx, CancelGuard, files};
use futures_util::future::BoxFuture;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::cli::{Stderr, claude_headless_options, claude_task_result};

#[derive(Debug)]
struct Unusable(String);

impl fmt::Display for Unusable {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{SpareUnusable}: {}", self.0)
    }
}

impl std::error::Error for Unusable {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&SpareUnusable)
    }
}

fn spare_unusable(why: impl Into<String>) -> Error {
    Unusable(why.into()).into()
}

type Prewarmed = Option<Result<Arc<query::Spare>, claudesdk::Error>>;

/// Prewarms claude as a cold one-shot starts it, in a scratch folder of its own and with no instructions or model yet: a call
/// claims it with those and gets the answer a cold call would.
pub(super) async fn start_spare(
    ctx: &CancelCtx,
    host: &dyn Host,
    executable: String,
) -> Result<ClaudeSpare, Error> {
    if !headless::enabled() {
        return Err(headless::refusal("claude spare").into());
    }
    let dir = Scratch::dir("attn-one-shot-").await;
    let dir = dir.map_err(|err| format!("create the spare's scratch directory: {err}"))?;
    let request = TaskRequest {
        executable,
        user_env: user_env(host).await,
        work_dir: dir.path().into(),
        disable_tools: true,
        ..TaskRequest::default()
    };
    let options = files::outside(move |fs| claude_headless_options(fs, &request)).await;
    let mut options = match options {
        Ok(options) => options,
        Err(err) => {
            dir.remove().await;
            return Err(err);
        }
    };
    let stderr = Stderr::default();
    options.stderr = Some(stderr.writer());
    let (ctx, cancel) = ctx.with_cancel();
    let (prewarmed, ready) = watch::channel::<Prewarmed>(None);
    let ended = CancellationToken::new();
    let (dir, life) = (Arc::new(dir), host.life().clone());
    let parked = {
        let (dir, ended) = (dir.clone(), ended.clone().drop_guard());
        async move {
            let params = PrewarmParams {
                options,
                ..PrewarmParams::default()
            };
            let spare = query::prewarm(&life, &ctx, params).await.map(Arc::new);
            prewarmed.send_replace(Some(spare.clone()));
            tokio::select! {
                _ = ctx.done() => {}
                () = life.done().cancelled() => {}
            }
            if let Ok(spare) = spare {
                spare.close().await;
                spare.exited().await;
            }
            dir.remove().await;
            drop(ended);
        }
    };
    if !host.life().go("claudeSpare", parked) {
        dir.remove().await;
        return Err(spare_unusable("attn is stopping"));
    }
    Ok(ClaudeSpare {
        dir,
        cancel,
        ended,
        ready,
        stderr,
        used: AtomicBool::new(false),
    })
}

/// A task of its own keeps the program and its folder. Once `cancel` is called or dropped, it ends the one, removes the
/// other, and then says so in `ended`.
pub(super) struct ClaudeSpare {
    dir: Arc<Scratch>,
    cancel: CancelGuard,
    ended: CancellationToken,
    ready: watch::Receiver<Prewarmed>,
    stderr: Stderr,
    used: AtomicBool,
}

struct EndOnDrop<'a>(&'a ClaudeSpare);

impl Drop for EndOnDrop<'_> {
    fn drop(&mut self) {
        self.0.cancel.cancel();
    }
}

impl ClaudeSpare {
    async fn prewarmed(&self) -> Result<Arc<query::Spare>, claudesdk::Error> {
        let mut ready = self.ready.clone();
        let prewarmed = ready.wait_for(Option::is_some).await;
        let prewarmed = prewarmed.ok().and_then(|prewarmed| prewarmed.clone());
        prewarmed.unwrap_or(Err(claudesdk::Error::Closed))
    }

    async fn end(&self) {
        self.cancel.cancel();
        self.ended.cancelled().await;
    }

    async fn answer_once(
        &self,
        ctx: &CancelCtx,
        request: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        let more = !request.effort.is_empty() || !request.schema.is_empty();
        if more || request.bound != Bound::default() || !request.dir.is_empty() {
            let refusal = "a claim sets only the model and the instructions";
            return Err(spare_unusable(refusal).into());
        }
        let prewarmed = ctx.wait(self.prewarmed()).await.map_err(Error::from)?;
        let spare = prewarmed
            .map_err(|err| spare_unusable(format!("start claude: {err}{}", self.diagnostics())))?;
        let set = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        let claim = ClaimOptions {
            cwd: self.dir.path().into(),
            model: set(&request.model),
            append_system_prompt: set(&request.system),
            ..ClaimOptions::default()
        };
        let claimed = spare.claim(Prompt::Text(request.input), claim);
        let query = claimed.map_err(|err| spare_unusable(format!("claim: {err}")))?;
        let run = claude_task_result(&query, &self.stderr).await;
        if let Err(refused) = spare.claimed().await
            && ctx.err().is_none()
        {
            let why = format!("claude refused the call: {refused}{}", self.diagnostics());
            return Err(spare_unusable(why).into());
        }
        run.map(one_shot_result).map_err(|failure| OneShotFailure {
            result: Box::new(one_shot_result(failure.result)),
            error: failure.error,
        })
    }

    fn diagnostics(&self) -> String {
        match self.stderr.text().trim() {
            "" => String::new(),
            text => format!(": {}", classify_failure(text)),
        }
    }
}

impl Spare for ClaudeSpare {
    fn answer<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(async move {
            if self.used.swap(true, Ordering::AcqRel) {
                return Err(spare_unusable("the spare already answered a call").into());
            }
            let _ends = EndOnDrop(self);
            let result = {
                let answering = self.answer_once(ctx, req);
                tokio::pin!(answering);
                tokio::select! {
                    biased;
                    result = &mut answering => result,
                    _ = ctx.done() => {
                        self.cancel.cancel();
                        answering.await
                    }
                }
            };
            self.end().await;
            result
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.end())
    }
}
