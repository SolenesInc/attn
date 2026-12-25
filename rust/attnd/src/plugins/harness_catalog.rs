use std::sync::Arc;

use attn_foundation::modeltiers::LIGHT;
use attn_harness::harness::{Adapter, Harness as Known, Installation, Logo};
use attn_protocol::{
    Harness, HarnessAdapter, HarnessCatalogMessage, HarnessLogo, HarnessLogoMessage,
    HarnessLogoResultMessage, HarnessOptions, HarnessProvider,
};
use attn_rt::CancelCtx;
use attn_rt::receive::From;

use crate::daemon::Daemon;
use crate::daemon::websocket::{Outbound, WsClient};

fn hash(logo: &Logo) -> Option<String> {
    Some(logo.hash()).filter(|hash| !hash.is_empty())
}

pub async fn harness_record(ctx: &CancelCtx, h: &Known) -> Harness {
    let named = h
        .provider
        .as_ref()
        .filter(|provider| !provider.id.is_empty());
    let mut record = Harness {
        id: h.id.clone(),
        name: h.display_name.clone(),
        logo: hash(&h.logo),
        provider: named.map(|provider| HarnessProvider {
            id: provider.id.clone(),
            name: provider.name.clone(),
            logo: hash(&provider.logo),
        }),
        ..Harness::default()
    };
    if let Some(terminal) = &h.terminal {
        record.terminal = Some(adapter_record(ctx, terminal.as_ref()).await);
    }
    if let Some(chat) = &h.chat {
        record.chat = Some(adapter_record(ctx, chat.as_ref()).await);
    }
    record
}

async fn adapter_record(ctx: &CancelCtx, a: &dyn Adapter) -> HarnessAdapter {
    let facts = a.facts();
    let health = a.health(ctx).await;
    let options = &facts.options;
    let activity_effort = facts.tiers.get(LIGHT).map(|light| light.effort.clone());
    HarnessAdapter {
        offered: health.offered,
        installation: match health.installation {
            Installation::Installed => "installed",
            Installation::Missing => "missing",
            Installation::Unknown => "checking",
        }
        .into(),
        options: HarnessOptions {
            resume: options.resume,
            yolo: options.yolo,
            auto_approve: options.auto_approve || options.auto_approve_unreviewed,
            auto_approve_unreviewed: options.auto_approve_unreviewed,
            automation_executable: options.automation_executable,
            initial_prompt: options.initial_prompt,
            launch_instructions: options.launch_instructions,
            model_pin: options.model_pin,
            effort_pin: options.effort_pin,
            discovery: facts.model_discovery,
            context_cap: options.context_cap,
            advisor: options.advisor,
            executable_setting: !facts.executable.default.is_empty(),
            one_shot: a.one_shot().is_some(),
            activity: facts.activity,
            keeps_conversations: a.keeper().is_some(),
        },
        activity_effort: activity_effort.filter(|effort| !effort.is_empty()),
    }
}

impl Daemon {
    /// Sends the harnesses to the clients. No harness is there yet to list, so what the clients have stays true.
    pub async fn project_harness_catalog(&self) {}

    /// The harnesses that Go names for a machine where none is installed.
    pub fn send_harness_catalog(&self, client: &Arc<WsClient>) {
        self.send_outbound(
            client,
            Outbound::Text(include_str!("harness_catalog.json").to_string()),
        );
    }

    pub async fn harness_catalog(self: &Arc<Self>) -> Vec<Harness> {
        let mut catalog = Vec::new();
        for h in self.harnesses().all() {
            catalog.push(harness_record(self.life.ctx(), &h).await);
        }
        catalog.sort_by(|a, b| a.id.cmp(&b.id));
        catalog
    }

    #[expect(dead_code, reason = "no harness is there yet to list")]
    pub async fn harness_catalog_message(self: &Arc<Self>) -> HarnessCatalogMessage {
        HarnessCatalogMessage {
            harnesses: self.harness_catalog().await,
            ..HarnessCatalogMessage::new()
        }
    }

    #[expect(dead_code, reason = "no harness is there yet to show")]
    pub async fn harness_logo(self: Arc<Self>, from: From<Self>, m: HarnessLogoMessage) {
        let hash = m.hash.trim();
        let harnesses = self.harnesses().all();
        let logos = harnesses.iter().flat_map(|h| {
            let provider = h.provider.as_ref().map(|provider| &provider.logo);
            std::iter::once(&h.logo).chain(provider)
        });
        let mut asked = logos.filter(|logo| !hash.is_empty() && logo.hash() == hash);
        let logo = asked.next().map(|logo| HarnessLogo {
            view: logo.view,
            body: logo.body.clone(),
        });
        let result = HarnessLogoResultMessage {
            request_id: m.request_id,
            success: logo.is_some(),
            error: logo
                .is_none()
                .then(|| format!("no harness or provider has logo {hash}")),
            logo,
            ..HarnessLogoResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }
}
