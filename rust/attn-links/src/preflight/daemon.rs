use std::time::Duration;

use attn_foundation::http::Proxies;
use attn_network::http::{client, innermost, status_line, unanswered};
use attn_rt::{CancelCtx, gojson, golang};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// A healthy daemon answers from memory.
const ANSWERS_WITHIN: Duration = Duration::from_secs(1);

gojson::from_json! {
    pub(super) struct Health {
        pub status: String,
        pub protocol: String,
        pub instance: String,
        pub data_dir: String,
        pub socket_path: String,
        pub routing_path_error: String,
        pub headless_tasks: String,
        port: Value,
    }

    #[derive(Clone)]
    pub(super) struct Agent {
        pub name: String,
        pub plugin: String,
        pub executable: String,
        pub health: String,
        pub detail: String,
        pub model_pin: bool,
        pub effort_pin: bool,
    }

    struct Agents {
        agents: Vec<Agent>,
    }
}

impl Health {
    /// Older daemons say it as a text.
    pub(super) fn port(&self) -> String {
        match &self.port {
            Value::String(port) => port.clone(),
            Value::Number(port) => golang::float(port.as_f64().unwrap_or_default()),
            Value::Null => "<nil>".into(),
            other => other.to_string(),
        }
    }
}

pub(super) async fn daemon_health(ctx: &CancelCtx, port: &str) -> Result<Health, String> {
    fetch(ctx, port, "/health").await
}

pub(super) async fn daemon_agents(ctx: &CancelCtx, port: &str) -> Result<Vec<Agent>, String> {
    let listed: Agents = fetch(ctx, port, "/agents").await?;
    Ok(listed.agents)
}

async fn fetch<T: DeserializeOwned>(ctx: &CancelCtx, port: &str, path: &str) -> Result<T, String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let client = client(Proxies::default()).await?;
    let (ctx, _cancel) = ctx.with_timeout(ANSWERS_WITHIN);
    let ended = |err: &dyn std::fmt::Display| format!("Get {}: {err}", golang::quote(&url));
    let answer = ctx.wait(client.get(&url).send()).await;
    let answer = answer.map_err(|err| ended(&err))?;
    let answer = answer.map_err(|err| match err.is_connect() {
        true => ended(&format!(
            "dial tcp 127.0.0.1:{port}: connect: {}",
            innermost(&err)
        )),
        false => unanswered("Get", &url, &err),
    })?;
    if answer.status() != StatusCode::OK {
        return Err(format!("HTTP {}", status_line(&answer)));
    }
    let body = ctx
        .wait(answer.bytes())
        .await
        .map_err(|err| err.to_string())?;
    let body = body.map_err(|err| innermost(&err))?;
    gojson::parse(&body).map_err(|err| err.to_string())
}
