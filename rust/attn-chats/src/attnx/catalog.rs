use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::{Installation, Models};
use attn_protocol::HarnessModel;
use attn_rt::{CancelCtx, gojson};
use serde::Deserialize;

use super::accounts::ReadAccount;
use super::check::Problem;
use super::keys::KeyState::{Accepted, Refused};
use super::keys::{self, GO, OPEN_AI, OPEN_CODE, PROVIDERS, Provider};
use super::wire::Offer;
use super::{Attnx, Harness};
use crate::chat::{Snapshot, doing};

// The catalog's age agreed for the picker (P8, 2026-12-26).
const REFRESH_EVERY: Duration = Duration::from_hours(12);

#[derive(Deserialize)]
struct Refresh {
    failed: BTreeMap<String, String>,
}

impl Harness {
    pub(super) fn refresh_catalog(&self) {
        let harness = self.clone();
        let check = Arc::new(move |ctx| -> attn_rt::BoxFuture<Result<(), Error>> {
            let harness = harness.clone();
            Box::pin(async move {
                if harness.chats.enabled().await
                    && harness.chats.health().await.installation == Installation::Installed
                {
                    let attnx = &harness.attnx;
                    attnx.refresh(&ctx, true).await;
                    if let Err(why) = attnx.read_models(&ctx).await {
                        attnx.forget_models().await;
                        return Err(why);
                    }
                    attnx.models_changed().await;
                }
                Ok(())
            })
        });
        let enqueue =
            self.chats
                .host()
                .register_cron("attnx_catalog_refresh", REFRESH_EVERY, false, check);
        let _ = self.attnx.renew_catalog.set(enqueue);
    }
}

impl Attnx {
    pub(super) async fn enqueue_refresh(&self) {
        if let Some(enqueue) = self.renew_catalog.get() {
            enqueue().await;
        }
    }

    pub(super) async fn refresh_after_change(&self) {
        self.forget_models().await;
        if let Some(servers) = self.servers.get().and_then(Weak::upgrade) {
            servers.program_changed().await;
        }
        self.enqueue_refresh().await;
    }

    async fn refresh(&self, ctx: &CancelCtx, scheduled: bool) {
        let _running = match self.refresh.try_lock() {
            Ok(guard) => guard,
            Err(_) if scheduled => self.refresh.lock().await,
            Err(_) => {
                drop(self.refresh.lock().await);
                return;
            }
        };
        if let Err(why) = self.renew(ctx).await {
            self.host.logf(&format!("refresh the Attnx catalog: {why}"));
        }
    }

    async fn renew(&self, ctx: &CancelCtx) -> Result<(), Error> {
        self.account(ctx, ReadAccount::RefreshingModels).await?;
        let credentials = self.connections.credentials();
        let last_failure = self.standing.lock().last_failure;
        let executable = self.executable().await?;
        let mut keys = Vec::new();
        let mut env: Vec<_> = keys::environment()?;
        for p in &PROVIDERS {
            let value = self.host.secret(ctx, p.key).await?;
            if value.is_empty() {
                continue;
            }
            if p.id == OPEN_CODE {
                let usage = p.usage(ctx, &value).await;
                let mut facts = self.standing.lock();
                if credentials != self.connections.credentials() {
                    return Ok(());
                }
                if facts.last_failure == last_failure {
                    match usage {
                        Ok(plan) => {
                            facts.observe(p.id, Accepted(self.host.clock().now()));
                            facts.plan = plan;
                        }
                        Err(Problem::Refused) => {
                            facts.observe(p.id, Refused(self.host.clock().now()));
                        }
                        Err(Problem::Config(error)) => return Err(error),
                        Err(_) => self.host.logf("could not read OpenCode Go usage"),
                    }
                }
            } else {
                keys.push(p.id);
            }
            env.push(format!("{}={value}", p.env));
        }
        let run = self
            .host
            .run_binary(ctx, &executable, &["refresh"], &env)
            .await;
        run.ended.map_err(|_| "attnx refresh failed")?;
        let result: Refresh = serde_json::from_slice(&run.output)
            .map_err(|_| "attnx refresh gave no catalog result")?;
        let mut facts = self.standing.lock();
        if credentials != self.connections.credentials() || facts.last_failure != last_failure {
            return Ok(());
        }
        for id in keys {
            if !result.failed.contains_key(id) {
                facts.observe(id, Accepted(self.host.clock().now()));
            }
        }
        facts.unavailable.retain(|model| {
            model
                .split_once('/')
                .is_some_and(|(prefix, _)| result.failed.contains_key(prefix))
        });
        for prefix in result.failed.keys() {
            if let Some(provider) = Provider::serving(prefix) {
                self.host.logf(&format!(
                    "refresh the Attnx catalog: could not read {}'s models",
                    provider.name
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn offered_models(
        &self,
        ctx: &CancelCtx,
        refresh: bool,
    ) -> Result<Models, Error> {
        if refresh {
            self.refresh(ctx, false).await;
        }
        self.read_models(ctx).await
    }

    async fn read_models(&self, ctx: &CancelCtx) -> Result<Models, Error> {
        let _reading = self.reading.lock().await;
        let (executable, said) = self.run(ctx, "models").await?;
        let offers: Vec<Offer> = gojson::parse(&said)
            .map_err(|err| doing(format!("read the models of {executable}"), err))?;
        let account = self.account(ctx, ReadAccount::Cached).await?;
        let connections = self.connections(Some(&account)).await;
        let facts = self.standing.lock();
        let mut compact_at = HashMap::new();
        let mut by_name = HashMap::new();
        let mut list = Vec::new();
        for offer in offers {
            let id = offer.model().to_string();
            let Some(on) = connections
                .iter()
                .find(|c| c.serves.contains(&offer.provider))
            else {
                continue;
            };
            let detail = if facts.unavailable.contains(&id) {
                format!("{} is no longer offered.", offer.name)
            } else if on.state == "none" && on.sign_in.is_empty() {
                let key = Provider::serving(&offer.provider).map_or(&*on.name, |p| p.name);
                format!(
                    "{} needs {}, and Attnx has no {key} key.",
                    offer.name, on.name
                )
            } else if on.state != "connected" {
                on.message
                    .clone()
                    .unwrap_or_else(|| format!("{} is not connected", on.name))
            } else {
                String::new()
            };
            if offer.compact_at > 0 {
                compact_at.insert(id.clone(), offer.compact_at);
                by_name
                    .entry(offer.model().model)
                    .and_modify(|at: &mut Option<i64>| {
                        *at = at.filter(|at| *at == offer.compact_at)
                    })
                    .or_insert(Some(offer.compact_at));
            }
            list.push(HarnessModel {
                harness: self.def.id().clone(),
                provider: offer.provider,
                tier_name: Some(id.clone()),
                id,
                name: offer.name,
                effort_support: if offer.efforts.is_empty() {
                    attn_protocol::ModelCapabilitySupport::Unsupported
                } else {
                    attn_protocol::ModelCapabilitySupport::Supported
                },
                effort_levels: offer.efforts,
                access: if detail.is_empty() {
                    attn_protocol::ModelCapabilitySupport::Supported
                } else {
                    attn_protocol::ModelCapabilitySupport::Unsupported
                },
                detail,
                one_shot: attn_protocol::ModelCapabilitySupport::Unsupported,
                price: offer.price,
                more: Some(offer.more),
                context_window: Some(offer.window).filter(|n| *n > 0),
                ..HarnessModel::default()
            });
        }
        let agreed = by_name.into_iter();
        compact_at.extend(agreed.filter_map(|(model, at)| Some((model, at?))));
        self.connections.set(
            Snapshot {
                connections,
                models: list.clone(),
            },
            compact_at,
        );
        Ok(Models {
            list,
            detail: "The models Attnx knows on this machine. Connect a provider to use its models."
                .into(),
        })
    }
}

impl Attnx {
    pub(super) async fn failed(
        &self,
        model: &str,
        credentials: Option<u64>,
        failure: &str,
        resets_at: Option<i64>,
    ) {
        let Some(provider) = Provider::of(model) else {
            return;
        };
        {
            let mut known = self.known.lock().await;
            let mut facts = self.standing.lock();
            if !self.connections.current_for(provider.id, credentials) {
                return;
            }
            match failure {
                "signedOut"
                    if provider.id == OPEN_AI
                        && let Some(plan) =
                            known.as_mut().and_then(|account| account.chatgpt.as_mut()) =>
                {
                    plan.ended = true;
                }
                "signedOut" | "keyRefused" => {
                    facts.observe(provider.id, Refused(self.host.clock().now()));
                }
                "notOffered" => {
                    facts.unavailable.insert(model.into());
                }
                "limit" if model.starts_with("opencode-go/") => {
                    let Some(resets_at) = resets_at else { return };
                    facts.plan.has_go = Some(true);
                    let limits = &mut facts.plan.limits;
                    if let Some(limit) =
                        limits.iter_mut().find(|limit| limit.resets_at == resets_at)
                    {
                        limit.percent = 100;
                    } else {
                        limits.retain(|limit| !limit.name.is_empty());
                        limits.push(attn_protocol::ChatLimit {
                            name: String::new(),
                            percent: 100,
                            serves: vec![GO.into()],
                            resets_at,
                        });
                    }
                }
                _ => return,
            }
            facts.last_failure += 1;
        }
        self.forget_models().await;
    }
}
