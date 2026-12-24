use attn_harness::Error;
use attn_harness::harness::{
    Kind, Models, OneShot, OneShotFailure, OneShotRequest, OneShotResult, Spare, SpareStarter,
    discover_models, user_env,
};
use attn_harness::headless::run_one_shot;
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::ClaudeHarness;
use super::cli::ClaudeCli;
use super::harness::{CLAUDE_ID, facts};
use super::models::ClaudeModelDiscoverer;
use super::spare::start_spare;

impl ClaudeHarness {
    async fn executable(&self) -> Result<String, Error> {
        let named = facts().executable;
        let host = &self.host;
        host.executable(CLAUDE_ID, Kind::Terminal, &named, "").await
    }

    pub(super) async fn offered_models(&self, ctx: &CancelCtx) -> Result<Models, Error> {
        let executable = self.executable().await?;
        let discoverer = ClaudeModelDiscoverer {
            host: self.host.clone(),
            cli: self.cli.clone(),
        };
        discover_models(ctx, &discoverer, &executable).await
    }
}

impl OneShot for ClaudeHarness {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>> {
        Box::pin(async move {
            let executable = self.executable().await;
            let executable = executable
                .map_err(|err| Error::from(format!("resolve claude executable: {err}")))?;
            let cli = ClaudeCli {
                life: self.host.life().clone(),
            };
            let env = user_env(&*self.host).await;
            run_one_shot(ctx, &cli, &executable, env, req).await
        })
    }
}

impl SpareStarter for ClaudeHarness {
    fn start_spare<'a>(
        &'a self,
        ctx: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Box<dyn Spare>, Error>> {
        Box::pin(async move {
            let executable = self.executable().await;
            let executable =
                executable.map_err(|err| format!("claude executable was not found: {err}"))?;
            let spare = start_spare(ctx, &*self.host, executable).await?;
            Ok(Box::new(spare) as Box<dyn Spare>)
        })
    }
}
