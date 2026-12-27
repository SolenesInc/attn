//! The harnesses of this machine, over HTTP.

use std::sync::Arc;

use attn_harness::harness::{
    Descriptor, HEALTH_HEALTHY, HEALTH_UNHEALTHY, HEALTH_UNKNOWN, Installation, Kind,
};
use attn_network::answers::HttpBody;
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde_json::json;

use crate::prelude::*;
use attnd_base::daemon::websocket::fresh_json;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.http(
        "/agents",
        |d: Arc<Daemon>, _: Request<Incoming>| async move { d.serve_agent_catalog().await },
    );
}

#[methods]
impl Daemon {
    async fn serve_agent_catalog(&self) -> Response<HttpBody> {
        fresh_json(&json!({"agents": self.agent_catalog().await}))
    }

    async fn agent_catalog(&self) -> Vec<Descriptor> {
        let mut agents = Vec::new();
        for harness in self.harnesses().all() {
            for kind in [Kind::Terminal, Kind::Chat] {
                let Some(adapter) = harness.adapter(kind) else {
                    continue;
                };
                let health = adapter.health(self.life.ctx()).await;
                if !health.offered {
                    continue;
                }
                let options = adapter.facts().options;
                let installed = health.installation == Installation::Installed;
                agents.push(Descriptor {
                    name: harness.id,
                    display_name: harness.display_name,
                    plugin: harness.owner,
                    detail: match installed && health.reason.is_empty() {
                        true => health.executable.clone(),
                        false => health.reason,
                    },
                    executable: health.executable,
                    health: match health.installation {
                        Installation::Installed => HEALTH_HEALTHY,
                        Installation::Missing => HEALTH_UNHEALTHY,
                        Installation::Unknown => HEALTH_UNKNOWN,
                    }
                    .into(),
                    model_pin: options.model_pin,
                    effort_pin: options.effort_pin,
                });
                break;
            }
        }
        agents.sort_by(|a, b| a.name.cmp(&b.name));
        agents
    }
}
