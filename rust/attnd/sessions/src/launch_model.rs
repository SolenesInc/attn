//! The one place that decides which model a session launches with.

use std::sync::Arc;

use attn_foundation::launchmodel::{LaunchModel, ModelChoice, NotOffered, resolve};
use attn_foundation::setting;
use attn_harness::Error;
use attn_harness::harness::{Harness, Kind};
use attn_protocol::{AgentCatalogMessage, AgentCatalogResult, HarnessModel, ProfileID, Session};
use attn_rt::CancelCtx;
use attn_rt::golang::text::equal_fold;

use crate::prelude::*;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_base::sessions::spawn_pipeline::SpawnRequest;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.setting_check(
        &setting::DEFAULT_TERMINAL_MODEL,
        |d, key, value| async move { d.check_default_terminal_model(&key, &value).await },
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// A model that can answer now.
    Access,
    Listed,
}

#[methods]
impl Daemon {
    /// The exact model for the choice, from the catalog of the machine that the session runs on. It waits for a discovery
    /// that runs, and asks once more when the catalog failed or does not list the choice. A harness that lists nothing launches what was named, or its own unnamed default.
    pub async fn launch_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
    ) -> Result<LaunchModel, Error> {
        self.offered_model(ctx, target, choice, Needs::Access).await
    }

    /// The exact model for a choice that is kept for later. A listed model that cannot answer yet is kept too, and the
    /// session that needs it says why it cannot.
    pub async fn chosen_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
    ) -> Result<LaunchModel, Error> {
        self.offered_model(ctx, target, choice, Needs::Listed).await
    }

    /// Refuses to save a model that the harness does not list. The caller asks only about a model that its save changes.
    pub async fn accept_saved_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        model: &str,
    ) -> Result<(), Error> {
        let choice = ModelChoice::from(model);
        if choice == ModelChoice::Unset || self.adapter(&target.harness, target.kind).is_err() {
            return Ok(());
        }
        self.chosen_model(ctx, target, choice).await.map(drop)
    }

    async fn check_default_terminal_model(
        self: &Arc<Self>,
        key: &str,
        value: &str,
    ) -> Result<(), String> {
        let of = |harness: &Harness| setting::DEFAULT_TERMINAL_MODEL.named(&harness.id).key == key;
        let Some(harness) = self.harnesses().all().into_iter().find(of) else {
            return Ok(());
        };
        if value.trim() == self.default_terminal_model(&harness.id) {
            return Ok(());
        }
        let target = LaunchTarget {
            host: String::new(),
            profile: String::new(),
            harness: harness.id,
            kind: Kind::Terminal,
        };
        let accepted = self.accept_saved_model(self.life.ctx(), &target, value);
        accepted.await.map_err(|err| err.to_string())
    }

    async fn offered_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
        needs: Needs,
    ) -> Result<LaunchModel, Error> {
        let harness = self.harnesses().find(&target.harness)?;
        let facts = self.adapter(&harness.id, target.kind)?.facts();
        let choice = match (choice, target.kind) {
            (ModelChoice::Unset, Kind::Terminal) => {
                ModelChoice::from(&*self.default_terminal_model(&harness.id))
            }
            (choice, _) => choice,
        };
        let decide = |listed: &[HarnessModel]| match resolve(&choice, listed) {
            Err(NotOffered::NoAccess(_)) if needs == Needs::Listed => {
                Ok(LaunchModel::recorded(choice.named().unwrap_or_default()))
            }
            decided => decided,
        };
        if !facts.options.model_pin {
            return Ok(decide(&[]).unwrap_or_default());
        }
        let listed = match self.launch_catalog(ctx, target, false).await? {
            Some(listed) => listed,
            None => {
                let retried = self.launch_catalog(ctx, target, true).await?;
                retried.unwrap_or_default()
            }
        };
        let refused = match decide(&listed) {
            Ok(model) => return Ok(model),
            Err(refused) => refused,
        };
        let renewed = self.launch_catalog(ctx, target, true).await?;
        let refused = match renewed.filter(|listed| !listed.is_empty()) {
            None => refused,
            Some(listed) => match decide(&listed) {
                Ok(model) => return Ok(model),
                Err(refused) => refused,
            },
        };
        let named = choice.named().unwrap_or_default();
        let kind = target.kind.as_str();
        Err(refused.text(&harness.display_name, kind, named).into())
    }

    /// Decides the model of the start once. One that repeats a launch takes the model that was recorded, listed or not.
    pub async fn settle_launch_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        req: &mut SpawnRequest,
    ) -> Result<(), Error> {
        if req.is_shell || req.model.is_some() {
            return Ok(());
        }
        let choice = ModelChoice::from(&req.msg.model);
        let recorded = match &req.policy.recorded_model {
            LaunchModel::Unknown => self.recorded_launch_model(req).await,
            known => known.clone(),
        };
        let repeats = choice.named().is_none_or(|named| named == recorded.id());
        let goes_on = req.chat() && req.existing.is_some();
        let model = match goes_on || repeats && !recorded.is_unknown() {
            true => recorded,
            false => {
                let target = LaunchTarget {
                    host: req.host().into(),
                    profile: req.profile.id.to_string(),
                    harness: req.agent.clone(),
                    kind: req.kind,
                };
                self.launch_model(ctx, &target, choice).await?
            }
        };
        let id = model.id();
        req.msg.model = (!id.is_empty()).then(|| id.into());
        if !req.policy.unattended_launch.is_zero() {
            req.policy.unattended_launch.model = id.into();
        }
        req.model = Some(model);
        Ok(())
    }

    async fn recorded_launch_model(&self, req: &SpawnRequest) -> LaunchModel {
        let same = |session: &Session| equal_fold(&session.agent, &req.agent);
        if !req.existing.as_ref().is_none_or(same) {
            return LaunchModel::Unknown;
        }
        let intent = self.store.launch_intent(req.msg.id.as_str()).await;
        intent
            .map(|intent| intent.launched_model())
            .unwrap_or_default()
    }

    /// None when the machine cannot say.
    async fn launch_catalog(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        refresh: bool,
    ) -> Result<Option<Vec<HarnessModel>>, Error> {
        let asked = AgentCatalogMessage {
            host: target.host.clone(),
            models_for: Some(target.harness.clone()),
            models_kind: Some(target.kind.to_wire()),
            profile_id: Some(ProfileID::new(&target.profile)),
            refresh_models: refresh.then_some(true),
            ..AgentCatalogMessage::default()
        };
        let answer: Result<AgentCatalogResult, _> = self.call(ctx, asked).await;
        match (answer, ctx.err()) {
            (Ok(catalog), _) => Ok(Some(catalog.models.unwrap_or_default())),
            (Err(_), Some(ended)) => Err(format!("resolve launch model: {ended}").into()),
            (Err(why), None) => {
                self.logf(&format!(
                    "launch: {} lists no models: {why}",
                    target.harness
                ));
                Ok(None)
            }
        }
    }
}
