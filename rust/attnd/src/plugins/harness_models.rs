use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::delegationprefs::validate_selection;
use attn_foundation::modeltiers::{self, DEEP, LIGHT, STANDARD};
use attn_foundation::setting;
use attn_harness::harness::{Adapter, Health, Installation, Kind, executable_stamp};
use attn_protocol::{
    DelegationSelection, HarnessModel, HarnessModelsChangedMessage, HarnessModelsMessage,
    HarnessModelsResultMessage, TierDefaults,
};
use attn_rt::receive::From;
use attn_rt::{CancelCtx, files, golang};
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::daemon::{Daemon, STOPPING};

// Go's own limit.
const DISCOVERY_TIMEOUT: Duration = Duration::from_mins(1);

const SUPPORTED: &str = "supported";
const UNSUPPORTED: &str = "unsupported";
const UNKNOWN: &str = "unknown";

#[derive(Clone, Debug, Default)]
pub struct ModelCatalog {
    pub models: Vec<HarnessModel>,
    pub detail: String,
    pub tier_defaults: TierDefaults,
}

/// Whose models of what. The profile is empty for those of the machine.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelScope {
    pub profile: String,
    pub harness: String,
    pub kind: String,
}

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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CatalogKey {
    scope: ModelScope,
    executable: String,
}

/// What a harness answered, a refusal too, and the program that answered.
struct Discovery {
    catalog: Result<ModelCatalog, String>,
    binary: String,
}

type Answered = watch::Receiver<Option<Arc<Discovery>>>;

/// The models each harness listed, and the questions that wait for an answer. Whoever asks while a question waits gets
/// its answer, unless the question was forgotten.
#[derive(Default)]
pub struct ModelCatalogs(Mutex<Known>);

#[derive(Default)]
struct Known {
    stored: HashMap<CatalogKey, Arc<Discovery>>,
    asked: HashMap<CatalogKey, Answered>,
}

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

fn support(said: &str) -> String {
    match said {
        SUPPORTED | UNSUPPORTED => said.into(),
        _ => UNKNOWN.into(),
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
    m.access == UNSUPPORTED
}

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

    pub(crate) async fn tell_models_changed(self: &Arc<Self>, harness: &str, kind: &str) {
        let message = HarnessModelsChangedMessage {
            harness: harness.into(),
            kind: kind.into(),
            ..HarnessModelsChangedMessage::new()
        };
        let key = format!("{}:{harness}:{kind}", message.event);
        let d = Arc::downgrade(self);
        let tell = move || async move {
            let Some(d) = d.upgrade() else { return };
            #[expect(
                clippy::disallowed_methods,
                reason = "a machine's models belong to no profile, so every client gets them"
            )]
            let clients = d.hub.clients();
            for client in clients {
                if !client.machine_link && !client.selected_profile().is_empty() {
                    d.send_to_client(&client, &message);
                }
            }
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
        let named = |name: &'static str| Some(name.to_string()).filter(|name| !name.is_empty());
        for model in &mut catalog.models {
            let key = modeltiers::Key {
                harness: scope.harness.clone(),
                kind: scope.kind.clone(),
                model: model.id.clone(),
            };
            let family = model.family.as_deref().unwrap_or_default();
            let assignment = modeltiers::assign(&overrides, &key, family);
            model.tier = named(assignment.tier);
            model.shipped_tier = named(assignment.shipped);
            model.tier_source = assignment.source.into();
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

    pub async fn resolve_tier_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        harness: &str,
        tier: &str,
        explicit: &str,
        fallback: &str,
    ) -> String {
        if !explicit.trim().is_empty() {
            return explicit.trim().into();
        }
        let scope = ModelScope::terminal(profile, harness);
        let mut models = match self.models_of_harness(ctx, &scope, false).await {
            Ok(catalog) => catalog.models,
            Err(err) => {
                let fallback_named = golang::quote(fallback);
                self.logf(&format!("{harness} {tier} model discovery failed: {err}; using fallback {fallback_named}"));
                return fallback.into();
            }
        };
        models.retain(|m| m.one_shot != UNSUPPORTED);
        let first = modeltiers::first_of(&models, tier);
        first.map_or(fallback.into(), |model| model.id.clone())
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
        let recheck = |m: &HarnessModel| m.one_shot != UNSUPPORTED && signed_out(m);
        match self.harness_model(ctx, &scope, model, recheck).await {
            Ok(Some(m)) if m.one_shot == UNSUPPORTED || signed_out(&m) => Err(format!(
                "{model} cannot answer a background call; choose a model of another provider"
            )),
            _ => Ok(()),
        }
    }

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
            kind: m.kind,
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
