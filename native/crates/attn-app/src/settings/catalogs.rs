use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResultMessage, HarnessModel, HarnessModelsMessage,
    HarnessModelsResultMessage, TierDefaults,
};
use rune::Tx;

use crate::State;
use crate::requests::Answer;

pub(crate) const TIER_OVERRIDES: &str = "model_tier_overrides";

#[derive(Clone, Debug, Default)]
pub(crate) struct Catalog {
    pub(crate) models: Vec<HarnessModel>,
    pub(crate) tier_defaults: TierDefaults,
}

impl Catalog {
    pub(crate) fn tier_default(&self, tier: &str) -> Option<&str> {
        match tier {
            "light" => self.tier_defaults.light.as_deref(),
            "standard" => self.tier_defaults.standard.as_deref(),
            "deep" => self.tier_defaults.deep.as_deref(),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct Entry {
    pub(crate) catalog: Option<Catalog>,
    pub(crate) error: Option<String>,
    pub(crate) loading: bool,
    executable: String,
    generation: u64,
    epoch: u64,
}

#[derive(Default)]
pub(crate) struct Catalogs {
    entries: HashMap<(String, String, &'static str, bool), Entry>,
    generation: u64,
    pub(crate) revision: u64,
    overrides: Option<String>,
    profile: String,
    models_changed: Arc<BTreeMap<(String, String), u64>>,
    epoch: u64,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Discovered<'a> {
    pub(crate) catalog: Option<&'a Catalog>,
    pub(crate) loading: bool,
    pub(crate) error: Option<&'a str>,
}

fn executable(state: &State, host: &str, harness: &str, kind: &str) -> String {
    if !host.is_empty() {
        return String::new();
    }
    state
        .facts
        .settings
        .get(&format!("{harness}_{kind}_executable"))
        .cloned()
        .unwrap_or_default()
}

fn kind_of(state: &State, harness: &str) -> &'static str {
    crate::harness::catalog::by_id(&state.facts.harnesses, harness).map_or(
        crate::harness::catalog::TERMINAL_KIND,
        crate::harness::catalog::new_session_kind,
    )
}

pub(crate) fn at<'a>(
    state: &'a State,
    host: &str,
    machine: bool,
    harness: &str,
    kind: &'static str,
    discovery: bool,
) -> Discovered<'a> {
    if !discovery {
        return Discovered::default();
    }
    let exec = executable(state, host, harness, kind);
    match state.window.settings.catalogs.entries.get(&(
        host.to_owned(),
        harness.to_owned(),
        kind,
        machine,
    )) {
        Some(entry) if entry.executable == exec => Discovered {
            catalog: entry.catalog.as_ref(),
            loading: entry.loading,
            error: entry.error.as_deref(),
        },
        _ => Discovered::default(),
    }
}

pub(super) fn follow(state: &mut State) {
    let overrides = state.facts.settings.get(TIER_OVERRIDES).cloned();
    let profile = &state.facts.profiles.selected;
    let catalogs = &mut state.window.settings.catalogs;
    if catalogs.overrides != overrides {
        catalogs.overrides = overrides;
        catalogs.generation += 1;
        catalogs.revision += 1;
    }
    if catalogs.profile != *profile {
        catalogs.profile.clone_from(profile);
        catalogs.entries.clear();
        catalogs.revision += 1;
        state.window.settings.stale = true;
    }
    if catalogs.models_changed != state.facts.harness_models_changed {
        let mut removed = false;
        for ((harness, kind), count) in state.facts.harness_models_changed.iter() {
            if catalogs
                .models_changed
                .get(&(harness.clone(), kind.clone()))
                != Some(count)
            {
                let before = catalogs.entries.len();
                catalogs.entries.retain(|(host, h, k, _), entry| {
                    !(host.is_empty() && h == harness && *k == kind.as_str() && !entry.loading)
                });
                if catalogs.entries.len() != before {
                    removed = true;
                }
            }
        }
        catalogs.models_changed = state.facts.harness_models_changed.clone();
        if removed {
            catalogs.revision += 1;
            state.window.settings.stale = true;
        }
    }
}

pub(super) fn rediscover(state: &mut State) {
    state.window.settings.catalogs.generation += 1;
    state.window.settings.catalogs.revision += 1;
}

pub(super) fn disconnected(state: &mut State) {
    let catalogs = &mut state.window.settings.catalogs;
    if !catalogs.entries.is_empty() {
        catalogs.entries.clear();
        catalogs.revision += 1;
        state.window.settings.stale = true;
    }
}

pub(crate) fn discover(
    state: &mut State,
    machine: bool,
    harness: &str,
    refresh: bool,
    tx: &mut Tx,
) -> bool {
    let kind = kind_of(state, harness);
    discover_at(state, "", machine, harness, kind, refresh, tx)
}

pub(crate) fn discover_at(
    state: &mut State,
    host: &str,
    machine: bool,
    harness: &str,
    kind: &'static str,
    refresh: bool,
    tx: &mut Tx,
) -> bool {
    if state.facts.connection != attn_client::Connection::Connected || harness.is_empty() {
        return false;
    }
    let exec = executable(state, host, harness, kind);
    let key = (host.to_owned(), harness.to_owned(), kind, machine);
    let catalogs = &mut state.window.settings.catalogs;
    let generation = catalogs.generation;
    let existing = catalogs.entries.get(&key);
    if let Some(entry) = existing
        && entry.generation == generation
        && entry.executable == exec
        && (entry.loading || (!refresh && (entry.catalog.is_some() || entry.error.is_some())))
    {
        return false;
    }
    let kept = existing
        .filter(|entry| entry.executable == exec)
        .and_then(|entry| entry.catalog.clone());
    if refresh {
        catalogs
            .entries
            .remove(&(host.to_owned(), harness.to_owned(), kind, !machine));
    }
    catalogs.epoch += 1;
    let epoch = catalogs.epoch;
    catalogs.entries.insert(
        key.clone(),
        Entry {
            catalog: kept,
            error: None,
            loading: true,
            executable: exec,
            generation,
            epoch,
        },
    );
    let settle = move |state: &mut State, found: Result<Catalog, String>, tx: &mut Tx| {
        let catalogs = &mut state.window.settings.catalogs;
        let current = catalogs.generation;
        let Some(entry) = catalogs.entries.get_mut(&key).filter(|e| e.epoch == epoch) else {
            return;
        };
        entry.loading = false;
        if entry.generation != current {
            return;
        }
        match found {
            Ok(catalog) => {
                entry.catalog = Some(catalog);
                entry.error = None;
            }
            Err(why) => {
                entry.catalog = None;
                entry.error = Some(why);
            }
        }
        catalogs.revision += 1;
        crate::chief::setup::on_catalog_settled(state, tx);
    };
    let id = harness.to_owned();
    if host.is_empty() {
        state.ask(
            |request_id| HarnessModelsMessage {
                request_id,
                harness: id,
                kind: kind.to_owned(),
                refresh: refresh.then_some(true),
                machine_models: machine.then_some(true),
                ..HarnessModelsMessage::new()
            },
            move |state, answer, tx: &mut Tx| settle(state, home_catalog(answer), tx),
            tx,
        );
    } else {
        let host = host.to_owned();
        state.ask(
            |request_id| AgentCatalogMessage {
                host,
                models_for: Some(id),
                models_kind: Some(kind.to_owned()),
                refresh_models: refresh.then_some(true),
                request_id: Some(request_id),
                machine_models: machine.then_some(true),
                ..AgentCatalogMessage::new()
            },
            move |state, answer, tx: &mut Tx| settle(state, machine_catalog(answer), tx),
            tx,
        );
    }
    true
}

fn home_catalog(answer: Answer) -> Result<Catalog, String> {
    let result = answer
        .outcome()?
        .parse::<HarnessModelsResultMessage>()
        .ok_or_else(|| "Discovering models failed".to_owned())?;
    Ok(Catalog {
        models: result.models,
        tier_defaults: result.tier_defaults,
    })
}

fn machine_catalog(answer: Answer) -> Result<Catalog, String> {
    let result = answer
        .outcome()?
        .parse::<AgentCatalogResultMessage>()
        .ok_or_else(|| "Discovering models failed".to_owned())?;
    let models = result
        .catalog
        .and_then(|c| c.models)
        .ok_or_else(|| "Discovering models failed".to_owned())?;
    Ok(Catalog {
        models,
        ..Catalog::default()
    })
}

pub(crate) fn asked(state: &State, machine: bool, harness: &str, kind: &'static str) -> bool {
    state.window.settings.catalogs.entries.contains_key(&(
        String::new(),
        harness.to_owned(),
        kind,
        machine,
    ))
}
