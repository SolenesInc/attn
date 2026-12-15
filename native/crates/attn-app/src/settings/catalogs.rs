//! Each harness's model catalog on each machine, discovered once per executable and kept while
//! the daemon's tier overrides stay the same: the pages and the model picker share it. The home
//! is the machine named by the empty host.

use std::collections::HashMap;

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
    /// Rises each time the tier overrides change: every catalog is discovered again.
    generation: u64,
    overrides: Option<String>,
    profile: String,
    epoch: u64,
}

/// What the pages read of a harness's catalog.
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

/// The catalog of `harness` in a session of `kind` on `host` as discovered now: the selected
/// profile's, or the machine's own when `machine`, for a setting every profile shares.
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

/// Starts over when the daemon's tier overrides changed: every catalog is discovered again. Drops
/// every catalog of the profile the app left, and what it still awaits for it, and asks the
/// open page for the new profile's.
pub(super) fn follow(state: &mut State) {
    let overrides = state.facts.settings.get(TIER_OVERRIDES).cloned();
    let profile = &state.facts.profiles.selected;
    let catalogs = &mut state.window.settings.catalogs;
    if catalogs.overrides != overrides {
        catalogs.overrides = overrides;
        catalogs.generation += 1;
    }
    if catalogs.profile != *profile {
        catalogs.profile.clone_from(profile);
        catalogs.entries.clear();
        state.window.settings.stale = true;
    }
}

/// Discovers every catalog again.
pub(super) fn rediscover(state: &mut State) {
    state.window.settings.catalogs.generation += 1;
}

/// Discovers the models of a new session of `harness` on the home unless its catalog for this
/// executable is here or on its way; `refresh` asks the harness again. Whether it asked.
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

/// As `discover`, for `harness` in a session of `kind` on `host`, from the machine's own catalog
/// when `machine`.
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
    let settle = move |state: &mut State, found: Result<Catalog, String>| {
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
            move |state, answer, _: &mut Tx| settle(state, home_catalog(answer)),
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
            move |state, answer, _: &mut Tx| settle(state, machine_catalog(answer)),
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

/// Whether discovery of `harness` has run in this process, so a picker opened over it follows a
/// new executable.
pub(crate) fn asked(state: &State, machine: bool, harness: &str) -> bool {
    state.window.settings.catalogs.entries.contains_key(&(
        String::new(),
        harness.to_owned(),
        kind_of(state, harness),
        machine,
    ))
}
