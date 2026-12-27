use std::sync::Arc;

use attn_protocol::HarnessModel;
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::plugins::harness_models::{ModelCatalog, ModelScope};

#[methods]
impl Daemon {
    /// One model of the harness. An answer known before is asked for again when `recheck` says so of the model.
    pub async fn harness_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &ModelScope,
        id: &str,
        recheck: impl Fn(&HarnessModel) -> bool,
    ) -> Result<Option<HarnessModel>, String> {
        let named = |catalog: ModelCatalog| catalog.models.into_iter().find(|m| m.id == id);
        let (catalog, known_before) = self.load_harness_models(ctx, scope, false).await?;
        let model = named(catalog);
        if !known_before || !model.as_ref().is_some_and(recheck) {
            return Ok(model);
        }
        let (catalog, _) = self.load_harness_models(ctx, scope, true).await?;
        Ok(named(catalog))
    }
}
