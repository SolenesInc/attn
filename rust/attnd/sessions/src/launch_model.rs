//! The one place that decides which model a session launches with.

use std::sync::Arc;

use attn_foundation::launchmodel::{LaunchModel, ModelChoice, resolve};
use attn_harness::Error;
use attn_harness::harness::Kind;
use attn_protocol::{AgentCatalogMessage, AgentCatalogResult, HarnessModel};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The exact model for the choice, from the catalog of the machine that the session runs on. It waits for a discovery
    /// that runs. A harness that lists nothing launches what was named, or its own unnamed default.
    pub async fn launch_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
    ) -> Result<LaunchModel, Error> {
        let harness = self.harnesses().find(&target.harness)?;
        let facts = self.adapter(&harness.id, target.kind)?.facts();
        let choice = match (choice, target.kind) {
            (ModelChoice::Unset, Kind::Terminal) => {
                ModelChoice::from(&*self.default_terminal_model(&harness.id))
            }
            (choice, _) => choice,
        };
        if !facts.options.model_pin {
            return Ok(resolve(&choice, &[]).unwrap_or_default());
        }
        let listed = self.launch_catalog(ctx, target, false).await?;
        if let Ok(model) = resolve(&choice, &listed) {
            return Ok(model);
        }
        let listed = self.launch_catalog(ctx, target, true).await?;
        resolve(&choice, &listed).map_err(|refused| {
            let named = match &choice {
                ModelChoice::Unset => "",
                ModelChoice::Named(named) => named,
            };
            let kind = target.kind.as_str();
            refused.text(&harness.display_name, kind, named).into()
        })
    }

    /// Nothing when the machine cannot say.
    async fn launch_catalog(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        refresh: bool,
    ) -> Result<Vec<HarnessModel>, Error> {
        let asked = AgentCatalogMessage {
            host: target.host.clone(),
            models_for: Some(target.harness.clone()),
            models_kind: Some(target.kind.as_str().into()),
            profile_id: Some(target.profile.clone()),
            refresh_models: refresh.then_some(true),
            ..AgentCatalogMessage::default()
        };
        let answer: Result<AgentCatalogResult, _> = self.call(ctx, asked).await;
        match (answer, ctx.err()) {
            (Ok(catalog), _) => Ok(catalog.models.unwrap_or_default()),
            (Err(_), Some(ended)) => Err(format!("resolve launch model: {ended}").into()),
            (Err(why), None) => {
                self.logf(&format!(
                    "launch: {} lists no models: {why}",
                    target.harness
                ));
                Ok(Vec::new())
            }
        }
    }
}
