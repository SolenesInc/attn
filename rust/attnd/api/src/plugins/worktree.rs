use attn_adapters::plugin::registration::log_value;
use attn_git::Error;
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::plugins::worktree::CALL_TIMER;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::plugins::registry::SurfaceHandler;

#[methods]
impl Daemon {
    pub async fn dispatch_worktree_hooks(
        &self,
        ctx: &CancelCtx,
        surface: &str,
        params: &(impl Serialize + Sync),
    ) -> attn_git::Result<()> {
        for handler in self.plugins.registry().handlers_for_surface(surface) {
            self.call_worktree_hook(ctx, &handler, surface, params)
                .await?;
        }
        Ok(())
    }

    async fn call_worktree_hook(
        &self,
        ctx: &CancelCtx,
        handler: &SurfaceHandler,
        surface: &str,
        params: &(impl Serialize + Sync),
    ) -> attn_git::Result<()> {
        let plugin = &handler.plugin;
        let (ctx, _within_the_limit) = self.clock.with_timeout(ctx, CALL_TIMER, handler.timeout);
        let called = match self.connected_plugin(plugin) {
            Ok(connection) => connection.request(&ctx, surface, params).await,
            Err(err) => Err(err),
        };
        match called.map_err(Error::from) {
            Ok(_) => {
                self.logf(&format!(
                    "worktree hook plugin={plugin} surface={surface} status=completed"
                ));
                Ok(())
            }
            Err(err) => {
                let why = log_value(&err.to_string());
                self.logf(&format!(
                    "worktree hook plugin={plugin} surface={surface} status=call_failed error={why}"
                ));
                let named = quote(plugin);
                Err(err.within(&format!("worktree hook {named} {surface} call failed")))
            }
        }
    }

    pub async fn run_worktree_hook(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        surface: &str,
        params: &(impl Serialize + Sync),
    ) -> attn_git::Result<()> {
        let handler = self.await_surface_handler(ctx, plugin, surface).await?;
        self.call_worktree_hook(ctx, &handler, surface, params)
            .await
    }
}
