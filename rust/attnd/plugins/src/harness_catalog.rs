use std::sync::Arc;

use attn_foundation::setting;
use attn_protocol::{
    Harness, HarnessCatalogMessage, HarnessLogo, HarnessLogoMessage, HarnessLogoResultMessage,
};
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone, own_view};

use crate::prelude::*;
use attnd_api::plugins::harness_catalog::harness_record;
use attnd_base::daemon::facts::{
    PLUGIN_DISCONNECTED, PLUGIN_DRIVER_REGISTERED, PLUGIN_HEALTH_CHANGED, SETTING_CHANGED,
};
use attnd_base::daemon::fields_of;
use attnd_base::daemon::settings_registry::harness_of_executable_setting;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const HARNESS_CATALOG: &str = "harness_catalog";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::harness_logo,
        Holds,
        everyone("harness logos are static machine-wide assets"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::harness_models,
        Beside,
        own_view(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands
        .machine(false, Daemon::receive_harness_models_report);
    f.setting_changed(
        [
            &setting::CHAT_EXECUTABLE,
            &setting::CLAUDE_TERMINAL_EXECUTABLE,
            &setting::CODEX_TERMINAL_EXECUTABLE,
            &setting::TERMINAL_EXECUTABLE,
        ],
        |d, change| async move {
            if let Some(harness) = harness_of_executable_setting(&change.key) {
                d.invalidate_harness_models(&harness);
                d.ensure_available_agent_skills().await;
            }
        },
    );
    f.snapshot_for_all(HARNESS_CATALOG, |d| async move {
        fields_of(&d.harness_catalog_message().await)
    });
    f.projections.on(
        [
            SETTING_CHANGED,
            PLUGIN_DRIVER_REGISTERED,
            PLUGIN_DISCONNECTED,
            PLUGIN_HEALTH_CHANGED,
        ],
        |d, _| async move { d.project_harness_catalog().await },
    );
}

#[methods]
impl Daemon {
    /// Sends the harnesses to every client.
    pub async fn project_harness_catalog(self: &Arc<Self>) {
        self.project_snapshot(HARNESS_CATALOG).await;
    }

    pub async fn send_harness_catalog(self: &Arc<Self>, client: &Arc<WsClient>) {
        self.send_to_client(client, &self.harness_catalog_message().await);
    }

    pub async fn harness_catalog(self: &Arc<Self>) -> Vec<Harness> {
        let mut catalog = Vec::new();
        for h in self.harnesses().all() {
            catalog.push(harness_record(self.life.ctx(), &h).await);
        }
        catalog.sort_by(|a, b| a.id.cmp(&b.id));
        catalog
    }

    pub async fn harness_catalog_message(self: &Arc<Self>) -> HarnessCatalogMessage {
        HarnessCatalogMessage {
            harnesses: self.harness_catalog().await,
            ..HarnessCatalogMessage::new()
        }
    }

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
