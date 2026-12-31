use std::net::{Ipv4Addr, SocketAddrV4};

use attn_foundation::{config, http};
use attn_harness::Error;
use attn_protocol::ChatLimit;
use attn_rt::{CancelCtx, golang};
use reqwest::{Client, Response, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::keys::{GO, OPEN_AI, OPEN_CODE, Provider};
use crate::chat::millis_of;

const TEST_SERVER: &str = "ATTN_ATTNX_TEST_SERVER";
const GO_USAGE: &str = "/inference/go/v1/usage";

#[derive(Default, Clone)]
pub(super) struct Plan {
    pub has_go: Option<bool>,
    pub limits: Vec<ChatLimit>,
}

pub(super) struct CheckedPlan {
    key_hash: [u8; 32],
    plan: Plan,
}

impl CheckedPlan {
    pub(super) fn for_key(self, key: &str) -> Option<Plan> {
        let key_hash: [u8; 32] = Sha256::digest(key).into();
        (self.key_hash == key_hash).then_some(self.plan)
    }
}

#[derive(Deserialize)]
struct Used {
    status: String,
    percent: i64,
    #[serde(rename = "resetsAt")]
    resets_at: String,
}

impl Used {
    fn limit(self, name: &str) -> Option<ChatLimit> {
        let reset = golang::parse_rfc3339(&self.resets_at)?;
        let percent = match self.status.as_str() {
            "ok" if (0..=100).contains(&self.percent) => self.percent.min(99),
            "rate-limited" => 100,
            _ => return None,
        };
        Some(ChatLimit {
            serves: vec![GO.into()],
            name: name.into(),
            percent,
            resets_at: millis_of(reset) / 1000,
        })
    }
}

fn test_server(address: &str, testing: bool) -> Result<Option<String>, Error> {
    if address.is_empty() {
        return Ok(None);
    }
    let socket = address
        .strip_prefix("http://")
        .and_then(|host| host.parse::<SocketAddrV4>().ok());
    if testing && socket.is_some_and(|s| *s.ip() == Ipv4Addr::LOCALHOST && s.port() != 0) {
        return Ok(Some(address.into()));
    }
    Err(format!("{TEST_SERVER} requires a test instance and http://127.0.0.1:port").into())
}

/// The stand-in for every provider that this attn asks, in a test.
pub(super) fn tested_with() -> Result<Option<String>, Error> {
    let testing =
        config::instance_label() != "default" || !config::harness_notebook_root().is_empty();
    test_server(&config::env(TEST_SERVER), testing)
}

pub(super) enum Problem {
    Refused,
    MissingScopes,
    Unreachable,
    Status(u16),
    Config(Error),
}

struct Check<'a> {
    client: Client,
    root: String,
    provider: &'a Provider,
    key: &'a str,
}

impl<'a> Check<'a> {
    async fn new(provider: &'a Provider, key: &'a str) -> Result<Self, Problem> {
        let server = tested_with().map_err(Problem::Config)?;
        let client = http::client(http::Proxies::of_environment(), |builder| {
            builder
                .redirect(Policy::none())
                .timeout(attn_network::http::CONNECT_WITHIN)
        })
        .await
        .map_err(|_| Problem::Unreachable)?;
        let root = server.unwrap_or_else(|| provider.root.into());
        Ok(Self {
            client,
            root,
            provider,
            key,
        })
    }

    async fn get(&self, path: &str) -> Result<Response, Problem> {
        let request = self.client.get(format!("{}{path}", self.root));
        let request = match self.provider.id {
            "anthropic" => request
                .header("x-api-key", self.key)
                .header("anthropic-version", "2026-10-21"),
            _ => request.bearer_auth(self.key),
        };
        let response = request.send().await.map_err(|_| Problem::Unreachable)?;
        match response.status().as_u16() {
            200 => Ok(response),
            401 if self.provider.id == OPEN_AI => {
                let body = response.bytes().await.map_err(|_| Problem::Unreachable)?;
                if String::from_utf8_lossy(&body).contains("Missing scopes") {
                    return Err(Problem::MissingScopes);
                }
                Err(Problem::Refused)
            }
            401 => Err(Problem::Refused),
            403 if path == GO_USAGE => Ok(response),
            status => Err(Problem::Status(status)),
        }
    }

    async fn plan(&self) -> Result<Plan, Problem> {
        #[derive(Deserialize)]
        struct Usage {
            rolling: Used,
            weekly: Used,
            monthly: Used,
        }
        let response = self.get(GO_USAGE).await?;
        let forbidden = response.status() == 403;
        let bytes = response.bytes().await.map_err(|_| Problem::Unreachable)?;
        let mut data: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| Problem::Unreachable)?;
        if forbidden {
            if data["error"]["type"] != "EntitlementError" {
                return Err(Problem::Status(403));
            }
            return Ok(Plan {
                has_go: Some(false),
                limits: Vec::new(),
            });
        }
        let usage: Usage =
            serde_json::from_value(data["usage"].take()).map_err(|_| Problem::Unreachable)?;
        let limits = [
            usage.rolling.limit("5-hour"),
            usage.weekly.limit("weekly"),
            usage.monthly.limit("monthly"),
        ];
        let limits = limits
            .into_iter()
            .collect::<Option<_>>()
            .ok_or(Problem::Unreachable)?;
        Ok(Plan {
            has_go: Some(true),
            limits,
        })
    }
}

impl Provider {
    pub(super) async fn usage(&self, ctx: &CancelCtx, key: &str) -> Result<Plan, Problem> {
        ctx.wait(async { Check::new(self, key).await?.plan().await })
            .await
            .map_err(|_| Problem::Unreachable)?
    }

    pub(super) async fn check(
        &self,
        ctx: &CancelCtx,
        key: &str,
        machine: &str,
    ) -> Result<(Option<String>, Option<CheckedPlan>), Error> {
        let ask = async {
            let check = Check::new(self, key).await?;
            check.get(self.list).await?;
            if self.id != OPEN_CODE {
                return Ok((None, None));
            }
            let plan = check.plan().await?;
            let message = if plan.has_go == Some(true) {
                "OpenCode accepted the key. It pays for OpenCode Go and, from your balance, for OpenCode."
            } else {
                "OpenCode accepted the key. It has no Go subscription. OpenCode's models are paid from your balance, and only an answer shows if there is credit."
            };
            let checked = CheckedPlan {
                key_hash: Sha256::digest(key).into(),
                plan,
            };
            Ok((Some(message.into()), Some(checked)))
        };
        let name = self.name;
        match ctx.wait(ask).await {
            Ok(Ok(checked)) => Ok(checked),
            Ok(Err(Problem::MissingScopes)) => Ok((Some("OpenAI knows this key, but the key may not list models. Only an answer shows which models it can use.".into()), None)),
            Ok(Err(Problem::Config(error))) => Err(error),
            Ok(Err(Problem::Refused)) => Err(format!(
                "{name} refused this key: Invalid credential. Nothing is saved."
            )
            .into()),
            Ok(Err(Problem::Status(status))) if status < 500 => {
                Err(format!("{name} answered {status}. Nothing is saved.").into())
            }
            _ => Err(format!("{machine} cannot reach {name}. Nothing is saved.").into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_test_instance_can_receive_a_key_in_place_of_the_provider() {
        let local = "http://127.0.0.1:4020";
        assert!(test_server(local, false).is_err());
        assert_eq!(test_server(local, true).unwrap().as_deref(), Some(local));
        for server in [
            "http://localhost:80",
            "http://127.0.0.1:80@evil.com",
            "http://127.0.0.1:0",
            "http://192.0.2.1:80",
            "https://127.0.0.1:80",
        ] {
            assert!(test_server(server, true).is_err());
        }
    }
}
