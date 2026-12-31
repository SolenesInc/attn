use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::delegationprefs::validate_selection;
use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_foundation::{modeltiers, setting};
use attn_harness::chat_commands::ModelEfforts;
use attn_harness::harness::{Adapter, Health, Installation, Kind, executable_stamp};
use attn_protocol::{
    DelegationSelection, HarnessModel, HarnessModelsChangedMessage, HarnessModelsMessage,
    HarnessModelsReportMessage, HarnessModelsResultMessage, ModelCapabilitySupport, ModelTier,
    ModelTierSource, TierDefaults,
};
use attn_rt::receive::{From, PartError};
use attn_rt::{CancelCtx, files, golang};
use tokio::sync::watch;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::{Daemon, STOPPING};
use attnd_state::plugins::harness_models::{
    CatalogKey, Discovery, Known, ModelCatalog, ModelCatalogs, ModelScope,
};

// Go's own limit.
const DISCOVERY_TIMEOUT: Duration = Duration::from_mins(1);

#[methods]
impl ModelScope {
    pub fn terminal(profile: &str, harness: &str) -> ModelScope {
        ModelScope {
            profile: profile.into(),
            harness: harness.into(),
            kind: Kind::Terminal.as_str().into(),
        }
    }

    fn shares_catalog(&self, other: &Self) -> bool {
        self.harness == other.harness
            && self.kind == other.kind
            && (self.profile.is_empty()
                || other.profile.is_empty()
                || self.profile == other.profile)
    }

    fn selection(&self, model: &str) -> DelegationSelection {
        DelegationSelection {
            harness: self.harness.clone(),
            model: model.into(),
            ..DelegationSelection::default()
        }
    }
}

#[methods]
impl Known {
    /// None once the program at the path is another one than the one that answered.
    fn stored(&self, key: &CatalogKey, binary: &str) -> Option<Arc<Discovery>> {
        let entry = self.stored.get(key)?;
        let updated = !binary.is_empty() && binary != entry.binary;
        (!updated).then(|| entry.clone())
    }
}

async fn stamp(executable: String) -> String {
    files::glance(move |fs| executable_stamp(fs, &executable)).await
}

fn support(said: &ModelCapabilitySupport) -> ModelCapabilitySupport {
    match said {
        ModelCapabilitySupport::Supported | ModelCapabilitySupport::Unsupported => said.clone(),
        ModelCapabilitySupport::Unknown | ModelCapabilitySupport::Unrecognized(_) => {
            ModelCapabilitySupport::Unknown
        }
    }
}

fn valid_models(
    scope: &ModelScope,
    list: Vec<HarnessModel>,
    repeated: &mut Vec<String>,
) -> Result<Vec<HarnessModel>, String> {
    let mut listed = HashSet::new();
    let mut models = Vec::new();
    for m in list {
        if m.harness != scope.harness || m.id.trim().is_empty() {
            return Err("model discovery returned an invalid identity".into());
        }
        if !listed.insert(m.id.clone()) {
            repeated.push(m.id);
            continue;
        }
        validate_selection(&scope.selection(&m.id), true)?;
        models.push(HarnessModel {
            effort_support: support(&m.effort_support),
            access: support(&m.access),
            one_shot: support(&m.one_shot),
            ..m
        });
    }
    Ok(models)
}

pub fn signed_out(m: &HarnessModel) -> bool {
    m.access == ModelCapabilitySupport::Unsupported
}

#[methods]
impl Daemon {
    /// Says too whether the answer was known before.
    async fn load_harness_models(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &ModelScope,
        refresh: bool,
    ) -> Result<(ModelCatalog, bool), String> {
        if let Some(ended) = ctx.err() {
            return Err(ended.to_string());
        }
        validate_selection(&scope.selection(""), true)?;
        let (harness, kind) = (&scope.harness, &scope.kind);
        let no_such = || {
            format!(
                "agent {} does not run in a {kind} session",
                golang::quote(harness)
            )
        };
        let of_kind = Kind::read(kind).ok_or_else(no_such)?;
        let a = self
            .adapter(harness, of_kind)
            .map_err(|err| err.to_string())?;
        let key = CatalogKey {
            scope: scope.clone(),
            executable: self.setting(&executable_setting(&scope.harness, &scope.kind)),
        };
        let catalogs = self.plugins.models();
        let health = a.health(self.life.ctx()).await;
        let binary = stamp(health.executable.clone()).await;
        let mut answered = {
            let mut known = catalogs.0.lock();
            if refresh {
                known
                    .asked
                    .retain(|other, _| !scope.shares_catalog(&other.scope));
            } else if let Some(entry) = known.stored(&key, &binary) {
                return entry.catalog.clone().map(|catalog| (catalog, true));
            }
            match known.asked.get(&key) {
                Some(asked) => asked.clone(),
                None => {
                    let (answer, answered) = watch::channel(None);
                    let d = self.clone();
                    let (key, asked) = (key.clone(), key);
                    let started = self.life.go("harness model discovery", async move {
                        let (entry, offered) = d
                            .discover_harness_models(&key, a, health, binary, refresh)
                            .await;
                        {
                            let mut known = d.plugins.models().0.lock();
                            let waits = known.asked.get(&key);
                            let current =
                                waits.is_some_and(|waits| waits.same_channel(&answer.subscribe()));
                            if current {
                                known.asked.remove(&key);
                            }
                            if current
                                && offered
                                && (entry.catalog.is_ok() || !known.stored.contains_key(&key))
                            {
                                if refresh {
                                    let scope = &key.scope;
                                    known
                                        .stored
                                        .retain(|other, _| !scope.shares_catalog(&other.scope));
                                }
                                known.stored.insert(key, entry.clone());
                            }
                        }
                        answer.send_replace(Some(entry));
                    });
                    if started {
                        known.asked.insert(asked, answered.clone());
                    }
                    answered
                }
            }
        };
        let answer = ctx.wait(answered.wait_for(Option::is_some)).await;
        let entry = match answer.map_err(|ended| ended.to_string())? {
            Ok(entry) => entry.clone(),
            Err(_) => return Err(STOPPING.into()),
        };
        match entry {
            Some(entry) => entry.catalog.clone().map(|catalog| (catalog, false)),
            None => Err(STOPPING.into()),
        }
    }

    /// Says too whether the harness is one to keep the answer of.
    async fn discover_harness_models(
        self: &Arc<Self>,
        key: &CatalogKey,
        a: Arc<dyn Adapter>,
        mut health: Health,
        mut binary: String,
        refresh: bool,
    ) -> (Arc<Discovery>, bool) {
        let catalog = self
            .query_harness_models(&key.scope, a.as_ref(), refresh)
            .await;
        if binary.is_empty() {
            health = a.health(self.life.ctx()).await;
            binary = stamp(health.executable.clone()).await;
        }
        let offered = health.installation != Installation::Missing && health.offered;
        (Arc::new(Discovery { catalog, binary }), offered)
    }

    async fn query_harness_models(
        &self,
        scope: &ModelScope,
        a: &dyn Adapter,
        refresh: bool,
    ) -> Result<ModelCatalog, String> {
        let (ctx, _within_the_limit) = self.life.ctx().with_timeout(DISCOVERY_TIMEOUT);
        let offered = a.models(&ctx, &scope.profile, refresh).await;
        let offered = offered.map_err(|err| err.to_string())?;
        let mut repeated = Vec::new();
        let models = valid_models(scope, offered.list, &mut repeated)?;
        if !repeated.is_empty() {
            let repeated: Vec<String> = repeated.iter().map(|id| golang::quote(id)).collect();
            self.logf(&format!(
                "{} model discovery repeated model ids [{}]; kept the first entry of each",
                scope.harness,
                repeated.join(" ")
            ));
        }
        Ok(ModelCatalog {
            models,
            detail: offered.detail,
            tier_defaults: TierDefaults::default(),
        })
    }

    /// The name of the model in what the harness last listed there, or else its id.
    pub fn known_model_name(&self, scope: &ModelScope, id: &str) -> String {
        let known = self.plugins.models().0.lock();
        let listed = known.stored.iter();
        let listed = listed.filter(|(key, _)| scope.shares_catalog(&key.scope));
        let mut models = listed.flat_map(|(_, found)| found.catalog.iter().flat_map(|c| &c.models));
        let named = models.find(|model| model.id == id && !model.name.is_empty());
        named.map_or_else(|| id.into(), |model| model.name.clone())
    }

    /// The effort levels of the model (or the harness's default model when `id` is empty) in what the harness last listed.
    pub fn known_model_efforts(&self, scope: &ModelScope, id: &str) -> ModelEfforts {
        let executable = self.setting(&executable_setting(&scope.harness, &scope.kind));
        let known = self.plugins.models().0.lock();
        let listed = known
            .stored
            .iter()
            .filter(|(key, _)| scope.shares_catalog(&key.scope) && key.executable == executable);
        let mut models = listed.flat_map(|(_, found)| found.catalog.iter().flat_map(|c| &c.models));
        let matched = match id.is_empty() {
            true => models.find(|model| model.default == Some(true)),
            false => models.find(|model| model.id == id),
        };
        matched.map_or(ModelEfforts::Unknown, |model| {
            ModelEfforts::from_catalog(model.effort_support.as_str(), &model.effort_levels)
        })
    }

    pub fn invalidate_harness_models(&self, harness: &str) {
        self.plugins.models().forget(harness, None, "");
    }

    /// Forgets the models of one kind, or of every kind, and tells the apps.
    pub async fn harness_models_changed(
        self: &Arc<Self>,
        harness: &str,
        kind: Option<&str>,
        profile: &str,
    ) {
        let mut changed = self.plugins.models().forget(harness, kind, profile);
        changed.extend(kind.map(String::from));
        for kind in changed {
            self.tell_models_changed(harness, &kind).await;
        }
    }

    pub(crate) async fn receive_harness_models_report(
        self: Arc<Self>,
        _: CancelCtx,
        m: HarnessModelsReportMessage,
    ) -> Result<Nothing, PartError> {
        self.tell_models_changed(&m.harness, m.kind.as_str()).await;
        Ok(Nothing {})
    }

    pub(crate) async fn tell_models_changed(self: &Arc<Self>, harness: &str, kind: &str) {
        if self.is_outpost() {
            let report = HarnessModelsReportMessage {
                harness: harness.into(),
                kind: attn_protocol::SessionKind::from_wire(kind),
                ..HarnessModelsReportMessage::new()
            };
            self.enqueue_home_report(report, None);
        }
        let message = HarnessModelsChangedMessage {
            harness: harness.into(),
            kind: attn_protocol::SessionKind::from_wire(kind),
            ..HarnessModelsChangedMessage::new()
        };
        let key = format!("{}:{harness}:{kind}", message.event);
        let d = Arc::downgrade(self);
        let tell = move || async move {
            let Some(d) = d.upgrade() else { return };
            d.hub.broadcast_home_wide(|client| {
                if !client.machine_link && !client.selected_profile().is_empty() {
                    d.send_to_client(client, &message);
                }
            });
        };
        self.snapshots.send(&key, tell).await;
    }

    /// The harness's models with the tier of each.
    pub async fn models_of_harness(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &ModelScope,
        refresh: bool,
    ) -> Result<ModelCatalog, String> {
        let (mut catalog, _) = self.load_harness_models(ctx, scope, refresh).await?;
        let overrides = self.setting(&setting::MODEL_TIER_OVERRIDES);
        let overrides = modeltiers::parse_overrides(&overrides)?;
        let named = |name: &'static str| (!name.is_empty()).then(|| ModelTier::from_wire(name));
        for model in &mut catalog.models {
            let key = modeltiers::Key {
                harness: scope.harness.clone(),
                kind: scope.kind.clone(),
                model: model.id.clone(),
            };
            let tier_name = model.tier_name.as_deref().unwrap_or_default();
            let assignment = modeltiers::assign(&overrides, &key, tier_name);
            model.tier = named(assignment.tier);
            model.shipped_tier = named(assignment.shipped);
            model.tier_source = ModelTierSource::from_wire(assignment.source);
        }
        let first =
            |tier| modeltiers::first_of(&catalog.models, tier).map(|model| model.id.clone());
        catalog.tier_defaults = TierDefaults {
            light: first(LIGHT),
            standard: first(STANDARD),
            deep: first(DEEP),
        };
        Ok(catalog)
    }

    /// The model of a background call: the named one, or the first of the tier that the catalog lists. Empty for a harness
    /// that picks its own, because it has no list or none on it is of the tier.
    pub async fn resolve_tier_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        harness: &str,
        tier: &str,
        explicit: &str,
    ) -> Result<String, String> {
        if !explicit.trim().is_empty() {
            return Ok(explicit.trim().into());
        }
        let facts = self.facts_or_none(harness, Kind::Terminal);
        if !facts.model_discovery {
            return Ok(String::new());
        }
        let scope = ModelScope::terminal(profile, harness);
        let catalog = match self.models_of_harness(ctx, &scope, false).await {
            Ok(catalog) => Ok(catalog),
            Err(_) => self.models_of_harness(ctx, &scope, true).await,
        };
        let mut models = catalog
            .map_err(|err| format!("{harness} lists no models: {err}"))?
            .models;
        models.retain(|m| m.one_shot != ModelCapabilitySupport::Unsupported);
        let first = modeltiers::first_of(&models, tier);
        let default = || models.iter().find(|model| model.default == Some(true));
        match first.or_else(default) {
            Some(model) => Ok(model.id.clone()),
            None if models.is_empty() => Err(format!("{harness} lists no {tier} model")),
            None => Ok(String::new()),
        }
    }

    /// Why the model answers no background call. What cannot be found out refuses nothing.
    pub async fn one_shot_model_refused(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        agent: &str,
        model: &str,
    ) -> Result<(), String> {
        if model.is_empty() {
            return Ok(());
        }
        let scope = ModelScope::terminal(profile, agent);
        let recheck =
            |m: &HarnessModel| m.one_shot != ModelCapabilitySupport::Unsupported && signed_out(m);
        match self.harness_model(ctx, &scope, model, recheck).await {
            Ok(Some(m)) if m.one_shot == ModelCapabilitySupport::Unsupported || signed_out(&m) => {
                Err(format!(
                    "{model} cannot answer a background call; choose a model of another provider"
                ))
            }
            _ => Ok(()),
        }
    }

    pub async fn harness_models(self: Arc<Self>, from: From<Self>, m: HarnessModelsMessage) {
        let mut result = HarnessModelsResultMessage {
            request_id: m.request_id,
            ..HarnessModelsResultMessage::new()
        };
        if result.request_id.trim().is_empty() {
            result.error = Some("missing request id".into());
            self.send_to_client(&from.client, &result);
            return;
        }
        let scope = ModelScope {
            harness: m.harness.trim().into(),
            kind: m.kind.as_str().to_owned(),
            profile: match m.machine_models {
                Some(true) => String::new(),
                _ => from.client.selected_profile(),
            },
        };
        let renew = m.renew.unwrap_or_default();
        let refresh = !renew && m.refresh.unwrap_or_default();
        let ctx = CancelCtx::background();
        match self.models_of_harness(&ctx, &scope, refresh).await {
            Ok(catalog) => {
                result.success = true;
                result.models = catalog.models;
                result.detail = catalog.detail;
                result.tier_defaults = catalog.tier_defaults;
            }
            Err(err) => {
                result.error = Some(format!("{err}. Refresh models after fixing the harness."));
            }
        }
        self.send_to_client(&from.client, &result);
        if renew {
            let d = self.clone();
            self.life.go("renew harness models", async move {
                match d.load_harness_models(d.life.ctx(), &scope, true).await {
                    Ok(_) => d.tell_models_changed(&scope.harness, &scope.kind).await,
                    Err(why) => d.logf(&format!("renew {} models: {why}", scope.harness)),
                }
            });
        }
    }
}

pub fn executable_setting(agent: &str, kind: &str) -> setting::Setting {
    let family = match Kind::read(kind) {
        Some(Kind::Chat) => &setting::CHAT_EXECUTABLE,
        _ => &setting::TERMINAL_EXECUTABLE,
    };
    family.named(golang::text::to_lower(agent).trim())
}

#[methods]
impl ModelCatalogs {
    /// Gives the kinds of which something was forgotten. The machine's own models go with those of any profile. A discovery
    /// that is under way still answers who asked, and is not kept.
    fn forget(&self, harness: &str, kind: Option<&str>, profile: &str) -> HashSet<String> {
        let mut known = self.0.lock();
        let forgotten = |key: &CatalogKey| {
            let of = &key.scope;
            of.harness == harness
                && kind.is_none_or(|kind| of.kind == kind)
                && (profile.is_empty() || of.profile == profile || of.profile.is_empty())
        };
        let keys: HashSet<CatalogKey> = (known.stored.keys())
            .chain(known.asked.keys())
            .filter(|key| forgotten(key))
            .cloned()
            .collect();
        for key in &keys {
            known.stored.remove(key);
            known.asked.remove(key);
        }
        keys.into_iter().map(|key| key.scope.kind).collect()
    }
}
