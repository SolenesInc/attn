use std::collections::HashMap;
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

type Key = (String, String, &'static str, bool);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Load {
    IfMissing,
    Read,
    Renew,
    Refresh,
}

#[derive(Default)]
struct Entry {
    pub(crate) catalog: Option<Catalog>,
    pub(crate) error: Option<String>,
    loading: bool,
    next: Option<Load>,
    executable: String,
    generation: u64,
    epoch: u64,
}

#[derive(Default)]
pub(crate) struct Catalogs {
    entries: HashMap<Key, Entry>,
    generation: u64,
    pub(crate) revision: u64,
    overrides: Option<String>,
    profile: String,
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

pub(crate) fn follow(state: &mut State, previous: &attn_client::Facts, tx: &mut Tx) {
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
    let facts = state.facts.clone();
    if facts.connection != attn_client::Connection::Connected {
        return;
    }
    let reconnected =
        previous.connection != facts.connection || previous.home_closes != facts.home_closes;
    if !reconnected
        && Arc::ptr_eq(&previous.outposts, &facts.outposts)
        && Arc::ptr_eq(
            &previous.harness_models_changed,
            &facts.harness_models_changed,
        )
    {
        return;
    }
    let changed = |host: &str, agent: &str, kind: &str| {
        reconnected
            || (!host.is_empty()
                && facts
                    .outposts
                    .iter()
                    .any(|o| o.id == host && o.reach == attn_protocol::OutpostReach::Reachable)
                && !previous
                    .outposts
                    .iter()
                    .any(|o| o.id == host && o.reach == attn_protocol::OutpostReach::Reachable))
            || facts.harness_models_changed.iter().any(|(key, count)| {
                key.0 == agent
                    && key.1 == kind
                    && previous.harness_models_changed.get(key) != Some(count)
            })
    };
    reread(state, changed, tx);
}

pub(crate) fn reread(state: &mut State, changed: impl Fn(&str, &str, &str) -> bool, tx: &mut Tx) {
    let keys: Vec<_> = state
        .window
        .settings
        .catalogs
        .entries
        .keys()
        .filter(|(host, agent, kind, _)| changed(host, agent, kind))
        .cloned()
        .collect();
    for key in keys {
        load(state, key, Load::Read, tx);
    }
    crate::accounts::reread(
        state,
        |h| changed(&h.host, &h.agent, crate::harness::catalog::CHAT_KIND),
        tx,
    );
}

pub(super) fn rediscover(state: &mut State) {
    state.window.settings.catalogs.generation += 1;
    state.window.settings.catalogs.revision += 1;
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
    let mode = if refresh {
        Load::Refresh
    } else {
        Load::IfMissing
    };
    load(
        state,
        (host.to_owned(), harness.to_owned(), kind, machine),
        mode,
        tx,
    )
}

pub(super) fn renew(
    state: &mut State,
    host: &str,
    machine: bool,
    harness: &str,
    kind: &'static str,
    tx: &mut Tx,
) {
    load(
        state,
        (host.to_owned(), harness.to_owned(), kind, machine),
        Load::Renew,
        tx,
    );
}

fn load(state: &mut State, key: Key, mode: Load, tx: &mut Tx) -> bool {
    let (host, harness, kind, machine) = &key;
    if state.facts.connection != attn_client::Connection::Connected || harness.is_empty() {
        return false;
    }
    let exec = executable(state, host, harness, kind);
    let catalogs = &mut state.window.settings.catalogs;
    let generation = catalogs.generation;
    let mut existing = catalogs.entries.get_mut(&key);
    if let Some(entry) = existing.as_deref_mut()
        && entry.generation == generation
        && entry.executable == exec
    {
        if mode == Load::IfMissing {
            return false;
        }
        if entry.loading {
            entry.next = Some(entry.next.map_or(mode, |queued| queued.max(mode)));
            return false;
        }
    }
    let kept = existing
        .filter(|entry| entry.executable == exec)
        .and_then(|entry| entry.catalog.take());
    let refresh = mode == Load::Refresh;
    let renew = mode == Load::Renew;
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
            next: None,
            executable: exec,
            generation,
            epoch,
        },
    );
    let (host, harness, kind, machine) = key.clone();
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
        let again = entry.next.take();
        match found {
            Ok(catalog) => {
                entry.catalog = Some(catalog);
                entry.error = None;
            }
            Err(why) => {
                entry.error = Some(why);
            }
        }
        catalogs.revision += 1;
        if let Some(mode) = again {
            load(state, key, mode, tx);
            return;
        }
        super::route::follow_choices(state, tx);
        crate::chat::follow_refusal(state, tx);
        crate::chief::setup::on_catalog_settled(state, tx);
    };
    let id = harness;
    if host.is_empty() {
        state.ask(
            |request_id| HarnessModelsMessage {
                request_id,
                harness: id,
                kind: attn_protocol::SessionKind::from_wire(kind),
                refresh: refresh.then_some(true),
                renew: renew.then_some(true),
                machine_models: machine.then_some(true),
                ..HarnessModelsMessage::new()
            },
            move |state, answer, tx: &mut Tx| settle(state, home_catalog(answer), tx),
            tx,
        );
    } else {
        state.ask(
            |request_id| AgentCatalogMessage {
                host,
                models_for: Some(id),
                models_kind: Some(attn_protocol::SessionKind::from_wire(kind)),
                refresh_models: refresh.then_some(true),
                renew_models: renew.then_some(true),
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
