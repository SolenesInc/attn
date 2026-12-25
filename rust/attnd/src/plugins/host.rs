use std::sync::Weak;

use attn_harness::harness::{PluginDriver, PluginHealth, PluginHost};
use attn_harness::{Error, RawJson};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;
use serde_json::Value;

use crate::daemon::{Daemon, STOPPING};

/// The connected plugins, for the adapters of the agents they register.
#[expect(
    dead_code,
    reason = "the registry of harnesses reaches plugins through it, and is not converted"
)]
pub struct DaemonPlugins(pub Weak<Daemon>);

impl PluginHost for DaemonPlugins {
    fn drivers(&self) -> Vec<PluginDriver> {
        let d = self.0.upgrade();
        d.map(|d| d.plugins.registry().drivers())
            .unwrap_or_default()
    }

    fn driver(&self, agent: &str) -> Option<PluginDriver> {
        self.0.upgrade()?.plugins.registry().driver(agent)
    }

    fn health(&self, plugin: &str) -> PluginHealth {
        let d = self.0.upgrade();
        let connection = d.and_then(|d| d.plugins.registry().get(plugin));
        let Some(connection) = connection else {
            return PluginHealth::default();
        };
        let health = connection.health();
        PluginHealth {
            status: health.status,
            detail: health.message,
            connected: true,
        }
    }

    fn call<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        plugin: &'a str,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<RawJson, Error>> {
        Box::pin(async move {
            let d = self.0.upgrade().ok_or(STOPPING)?;
            let connection = d.connected_plugin(plugin)?;
            Ok(connection.peer.ask(ctx, method, &params).await?)
        })
    }
}
