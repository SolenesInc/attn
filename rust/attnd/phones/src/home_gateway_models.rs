//! What a phone reads to pick an agent, model and effort for a chat on its machine.

use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::harness::{Kind, NoChat};
use attn_links::homegateway::*;
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, ChatConnection, ChatLimit, ChatProviderStatus,
    ChatProvidersMessage, ChatProvidersResult, Harness, HarnessInstallation, HarnessModel,
    ModelCapabilitySupport, ModelPrice, ProfileID, SessionID, SessionKind,
};
use attn_rt::files;

use crate::prelude::*;
use attnd_base::daemon::home_name::home_display_name;
use attnd_base::phones::home_gateway_commands::chat_models_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "chat_models",
        chat_models_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayChatModels", async move {
                d.home_gateway_chat_models(&conn, asked).await;
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    async fn home_gateway_chat_models(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayChatModels,
    ) {
        let (answer, renew) = self.read_chat_models(conn, asked).await;
        if let Err(err) = conn.send(&answer).await {
            self.logf(&format!(
                "Home Gateway: answering the chat models of phone {}: {err}",
                conn.phone.id
            ));
            return;
        }
        if let Some(catalog) = renew {
            self.renew_agent_models(catalog);
        }
    }

    async fn read_chat_models(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayChatModels,
    ) -> (HomeGatewayChatModelsResult, Option<AgentCatalogMessage>) {
        let HomeGatewayChatModels {
            request_id,
            session_id,
            agent,
            renew,
            ..
        } = asked;
        let profile = conn.phone.profile_id.clone();
        if let Err(err) = self.chat_profile_for(&profile, &session_id).await {
            return (chat_models_error(request_id, err.to_string()), None);
        }
        let Some(session) = self.store.for_profile(&profile).session(&session_id).await else {
            return (
                chat_models_error(request_id, NoChat(SessionID::new(session_id)).to_string()),
                None,
            );
        };
        if session.kind != SessionKind::Chat {
            return (
                chat_models_error(request_id, NoChat(SessionID::new(session_id)).to_string()),
                None,
            );
        }

        let host = session.host.clone().unwrap_or_default();
        let machine = if host.is_empty() {
            files::outside(|_| home_display_name()).await
        } else {
            self.outpost_name(&host).await
        };
        if !host.is_empty() && !self.outpost_is_connected(&host).await {
            return (
                HomeGatewayChatModelsResult {
                    request_id,
                    error: Some(format!("{machine} is not connected")),
                    machine: Some(machine),
                    ..HomeGatewayChatModelsResult::new()
                },
                None,
            );
        }

        let own_agent = match self.chat_picked_harness(&conn.ctx, &session_id).await {
            Ok(picked) if !picked.is_empty() => picked,
            Ok(_) => session.agent.clone(),
            Err(err) => {
                return (
                    HomeGatewayChatModelsResult {
                        request_id,
                        error: Some(err.to_string()),
                        machine: Some(machine),
                        ..HomeGatewayChatModelsResult::new()
                    },
                    None,
                );
            }
        };
        let target = agent
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| own_agent.clone());

        let catalog_req = AgentCatalogMessage {
            host: host.clone(),
            models_for: Some(target.clone()),
            models_kind: Some(SessionKind::Chat),
            profile_id: Some(ProfileID::new(profile)),
            ..AgentCatalogMessage::default()
        };
        let provider_req = ChatProvidersMessage {
            host: host.clone(),
            agent: target.clone(),
            ..ChatProvidersMessage::new()
        };
        let has_no_accounts = self
            .harnesses()
            .find(&target)
            .ok()
            .and_then(|found| found.adapter(Kind::Chat))
            .is_some_and(|chat| chat.accounts().is_none());
        let read_provider = async {
            if has_no_accounts {
                return Ok(None);
            }
            self.call::<_, ChatProvidersResult>(&conn.ctx, provider_req)
                .await
                .map(|read| Some(read.provider))
        };
        let (catalog_res, provider_res) = tokio::join!(
            self.call::<_, AgentCatalogResult>(&conn.ctx, catalog_req.clone()),
            read_provider,
        );

        let (harnesses, models, catalog_err) = match catalog_res {
            Ok(catalog) => (catalog.harnesses, catalog.models.unwrap_or_default(), None),
            Err(err) => {
                let fallback = AgentCatalogMessage {
                    host,
                    ..AgentCatalogMessage::default()
                };
                match self
                    .call::<_, AgentCatalogResult>(&conn.ctx, fallback)
                    .await
                {
                    Ok(catalog) => (catalog.harnesses, Vec::new(), Some(err.to_string())),
                    Err(fallback_err) => {
                        return (
                            HomeGatewayChatModelsResult {
                                request_id,
                                error: Some(fallback_err.to_string()),
                                machine: Some(machine),
                                agent: Some(target),
                                ..HomeGatewayChatModelsResult::new()
                            },
                            None,
                        );
                    }
                }
            }
        };

        let agents = self.chat_model_agents(&harnesses, &own_agent, &session.agent);

        let (status, connections) = match provider_res {
            Ok(Some(provider)) => {
                let connections = provider.connections.filter(|list| !list.is_empty());
                let status = match provider.status {
                    ChatProviderStatus::SignedOut if connections.is_some() => {
                        HOME_GATEWAY_CHAT_AGENT_STATUS_READY
                    }
                    ref status => map_provider_status(status),
                };
                (status, connections)
            }
            Ok(None) => (HOME_GATEWAY_CHAT_AGENT_STATUS_READY, None),
            Err(err) => {
                return (
                    HomeGatewayChatModelsResult {
                        request_id,
                        error: Some(err.to_string()),
                        machine: Some(machine),
                        agent: Some(target),
                        agents,
                        ..HomeGatewayChatModelsResult::new()
                    },
                    None,
                );
            }
        };

        if status == HOME_GATEWAY_CHAT_AGENT_STATUS_READY
            && let Some(err) = catalog_err
        {
            return (
                HomeGatewayChatModelsResult {
                    request_id,
                    error: Some(err),
                    machine: Some(machine),
                    agent: Some(target),
                    agents,
                    ..HomeGatewayChatModelsResult::new()
                },
                None,
            );
        }

        let groups = if status == HOME_GATEWAY_CHAT_AGENT_STATUS_READY {
            let effort_pin = harnesses
                .iter()
                .find(|h| h.id == target)
                .and_then(|h| h.chat.as_ref())
                .is_none_or(|chat| chat.options.effort_pin);
            let now_secs = self
                .clock
                .wall()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            build_model_groups(&models, connections.as_deref(), effort_pin, now_secs)
        } else {
            Vec::new()
        };

        let renew = (renew == Some(true) && catalog_err.is_none()).then_some(catalog_req);
        (
            HomeGatewayChatModelsResult {
                request_id,
                error: None,
                machine: Some(machine),
                agent: Some(target),
                agents,
                status: Some(status.to_owned()),
                groups,
                ..HomeGatewayChatModelsResult::new()
            },
            renew,
        )
    }

    fn chat_model_agents(
        &self,
        harnesses: &[Harness],
        own_agent: &str,
        running_agent: &str,
    ) -> Vec<HomeGatewayChatAgent> {
        let mut out: Vec<HomeGatewayChatAgent> = harnesses
            .iter()
            .filter(|h| {
                h.id == own_agent
                    || h.id == running_agent
                    || h.chat.as_ref().is_some_and(|chat| {
                        chat.offered && chat.installation == HarnessInstallation::Installed
                    })
            })
            .map(|h| HomeGatewayChatAgent {
                id: h.id.clone(),
                name: if h.name.is_empty() {
                    h.id.clone()
                } else {
                    h.name.clone()
                },
                logo: h.logo.clone().filter(|hash| !hash.is_empty()),
            })
            .collect();

        for required in [own_agent, running_agent] {
            if required.is_empty() || out.iter().any(|agent| agent.id == required) {
                continue;
            }
            let (name, logo) = match self.harnesses().find(required) {
                Ok(found) => (
                    if found.display_name.is_empty() {
                        found.id
                    } else {
                        found.display_name
                    },
                    Some(found.logo.hash()).filter(|hash| !hash.is_empty()),
                ),
                Err(_) => (required.to_owned(), None),
            };
            out.push(HomeGatewayChatAgent {
                id: required.to_owned(),
                name,
                logo,
            });
        }

        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }
}

fn chat_models_error(request_id: String, error: String) -> HomeGatewayChatModelsResult {
    HomeGatewayChatModelsResult {
        request_id,
        error: Some(error),
        ..HomeGatewayChatModelsResult::new()
    }
}

fn map_provider_status(status: &ChatProviderStatus) -> &'static str {
    match status {
        ChatProviderStatus::Ready | ChatProviderStatus::Unconfirmed => {
            HOME_GATEWAY_CHAT_AGENT_STATUS_READY
        }
        ChatProviderStatus::SignedOut => HOME_GATEWAY_CHAT_AGENT_STATUS_SIGNED_OUT,
        ChatProviderStatus::NotInstalled | ChatProviderStatus::Unavailable => {
            HOME_GATEWAY_CHAT_AGENT_STATUS_UNAVAILABLE
        }
        ChatProviderStatus::Unrecognized(_) => HOME_GATEWAY_CHAT_AGENT_STATUS_UNKNOWN,
    }
}

fn build_model_groups(
    models: &[HarnessModel],
    connections: Option<&[ChatConnection]>,
    effort_pin: bool,
    now_secs: i64,
) -> Vec<HomeGatewayModelGroup> {
    let ordered = order_by_tier(models);
    if let Some(connections) = connections {
        let mut groups = Vec::new();
        for c in connections {
            if c.state != "connected" {
                groups.push(HomeGatewayModelGroup {
                    name: Some(c.name.clone()),
                    detail: None,
                    unusable: Some(unusable_reason(c)),
                    models: Vec::new(),
                });
                continue;
            }
            for payer in c.payers.iter().flatten() {
                let group_models: Vec<HomeGatewayModel> = ordered
                    .iter()
                    .filter(|m| m.provider == payer.serves)
                    .map(|m| to_gateway_model(m, effort_pin))
                    .collect();
                if group_models.is_empty() {
                    continue;
                }
                let detail = if payer.per_token {
                    Some("$ in / out per million".into())
                } else {
                    fullest_limit(c, &payer.serves, now_secs).map(format_limit_used)
                };
                groups.push(HomeGatewayModelGroup {
                    name: Some(payer.name.clone()),
                    detail,
                    unusable: None,
                    models: group_models,
                });
            }
        }
        return groups;
    }

    let single: Vec<HomeGatewayModel> = ordered
        .iter()
        .map(|m| to_gateway_model(m, effort_pin))
        .collect();
    if single.is_empty() {
        return Vec::new();
    }
    vec![HomeGatewayModelGroup {
        name: None,
        detail: None,
        unusable: None,
        models: single,
    }]
}

fn order_by_tier(models: &[HarnessModel]) -> Vec<&HarnessModel> {
    let mut ordered = Vec::with_capacity(models.len());
    for tier in ["deep", "standard", "light", "no tier"] {
        for m in models {
            if m.access == ModelCapabilitySupport::Unsupported {
                continue;
            }
            let model_tier = m
                .tier
                .as_ref()
                .map_or("no tier", attn_protocol::ModelTier::as_str);
            if model_tier == tier {
                ordered.push(m);
            }
        }
    }
    ordered
}

fn to_gateway_model(m: &HarnessModel, effort_pin: bool) -> HomeGatewayModel {
    let efforts = if effort_pin && m.effort_support != ModelCapabilitySupport::Unsupported {
        m.effort_levels.clone()
    } else {
        Vec::new()
    };
    let default_effort = (!efforts.is_empty())
        .then(|| m.default_effort.clone().filter(|e| !e.is_empty()))
        .flatten();
    HomeGatewayModel {
        id: m.id.clone(),
        name: if m.name.is_empty() {
            m.id.clone()
        } else {
            m.name.clone()
        },
        efforts,
        default_effort,
        price: m.price.as_ref().map(format_price),
        more: (m.more == Some(true)).then_some(true),
    }
}

fn format_price(price: &ModelPrice) -> String {
    let dollars = |value: f64| {
        if value.fract() == 0.0 || value * 100.0 < 1.0 {
            format!("${value}")
        } else {
            format!("${value:.2}")
        }
    };
    format!("{} / {}", dollars(price.input), dollars(price.output))
}

fn fullest_limit<'a>(
    c: &'a ChatConnection,
    provider: &str,
    now_secs: i64,
) -> Option<&'a ChatLimit> {
    let active = || {
        c.limits
            .iter()
            .flatten()
            .filter(move |l| l.resets_at > now_secs && l.serves.iter().any(|s| s == provider))
    };
    active()
        .filter(|l| l.percent >= 100)
        .max_by_key(|l| l.resets_at)
        .or_else(|| active().next())
}

fn format_limit_used(l: &ChatLimit) -> String {
    let period = match l.name.as_str() {
        "weekly" => "the week".into(),
        "monthly" => "the month".into(),
        name => name
            .strip_suffix("-hour")
            .map_or_else(|| name.into(), |hours| format!("{hours} hours")),
    };
    format!("{}% of {period}", l.percent)
}

fn unusable_reason(c: &ChatConnection) -> String {
    match c.state.as_str() {
        "ended" => "Sign in on your computer.".into(),
        "refused" => "Your API key was rejected. Replace it on your computer.".into(),
        "unsubscribed" => format!("Your key has no {} subscription", c.name),
        _ if !c.sign_in.is_empty() => "Sign in on your computer.".into(),
        _ => "No key. Add it on your computer.".into(),
    }
}
