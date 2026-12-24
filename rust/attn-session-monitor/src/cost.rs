use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use attn_transcript::sessioncost::{Checkpoint, LEGACY_SOURCE, LedgerKey, Observation, Source};

use crate::registry::{Locked, Monitor, State};
use crate::view::View;

/// A session's costs by their source. A change copies only the sources it touches, as Go's does.
pub(crate) type Costs = Arc<BTreeMap<String, Arc<Source>>>;

/// The source that counts an observation, and whether the observation can still change.
#[derive(Clone, Debug, Default)]
pub(crate) struct CostOwner {
    source: String,
    finalized: bool,
}

#[derive(Clone, Default)]
pub(crate) struct SavedCost {
    pub initialized: bool,
    pub sources: Costs,
}

/// A session's costs for the saver.
#[derive(Clone)]
pub struct CostSave {
    initialized: bool,
    sources: Costs,
    /// More changed than what a source counted, so the save must not be lost.
    pub durable: bool,
}

impl CostSave {
    pub fn checkpoint(&self) -> Checkpoint {
        let sources = self.sources.iter();
        Checkpoint {
            initialized: self.initialized,
            sources: sources
                .map(|(id, source)| (id.clone(), (**source).clone()))
                .collect(),
        }
    }
}

impl SavedCost {
    /// What to save of these costs, when they changed since the saved ones.
    pub fn save_after(&self, saved: &SavedCost) -> Option<CostSave> {
        let new = |(id, source): (&String, &Arc<Source>)| {
            !saved
                .sources
                .get(id)
                .is_some_and(|prior| Arc::ptr_eq(prior, source))
        };
        let outer =
            self.initialized != saved.initialized || self.sources.len() != saved.sources.len();
        if !outer && !self.sources.iter().any(new) {
            return None;
        }
        let flags = |source: &Source| {
            (
                source.root,
                source.initialized,
                source.usage_unavailable,
                source.measurement_incomplete,
            )
        };
        let reflagged = |(id, source): (&String, &Arc<Source>)| {
            saved.sources.get(id).map(|prior| flags(prior)) != Some(flags(source))
        };
        Some(CostSave {
            initialized: self.initialized,
            sources: self.sources.clone(),
            durable: outer || self.sources.iter().any(reflagged),
        })
    }
}

impl State {
    fn set_costs(&mut self, costs: Costs) {
        self.cost_initialized = true;
        self.cost = costs;
        self.update_cost_totals();
    }

    fn update_cost_totals(&mut self) {
        let sources = self.cost.iter();
        let bare = |source: &Source| Source {
            root: source.root,
            initialized: source.initialized,
            usage_unavailable: source.usage_unavailable,
            measurement_incomplete: source.measurement_incomplete,
            ledger: source.ledger.clone(),
            ..Source::default()
        };
        let bare = Checkpoint {
            initialized: self.cost_initialized,
            sources: sources
                .map(|(id, source)| (id.clone(), bare(source)))
                .collect(),
        };
        self.cost_totals = Arc::new(bare.source_totals());
    }
}

/// The source for a change, which copies it from the costs that others still hold.
fn edit<'a>(sources: &'a mut BTreeMap<String, Arc<Source>>, id: &str) -> &'a mut Source {
    Arc::make_mut(sources.entry(id.into()).or_default())
}

fn trimmed(mut observation: Observation) -> Observation {
    let key = LedgerKey::new(&observation.model, &observation.purpose);
    observation.observation_id = observation.observation_id.trim().into();
    observation.model = key.model;
    observation.purpose = key.purpose;
    observation
}

fn ledger_key(observation: &Observation) -> LedgerKey {
    LedgerKey {
        fast_mode: observation.fast_mode,
        ..LedgerKey::for_request(&observation.model, &observation.purpose, &observation.usage)
    }
}

fn add_observed_usage(source: &mut Source, observation: &Observation) {
    let sum = source.ledger.entry(ledger_key(observation)).or_default();
    *sum = sum.add(&observation.usage);
}

impl Locked<'_> {
    pub(crate) fn load_cost(&mut self, cost: Checkpoint) {
        let mut owners = std::collections::HashMap::new();
        for (id, source) in &cost.sources {
            let owner = |finalized| CostOwner {
                source: id.clone(),
                finalized,
            };
            let observed = source.observations.keys();
            owners.extend(observed.map(|observed| (observed.clone(), owner(false))));
            let finalized = source.finalized.iter();
            owners.extend(finalized.map(|observed| (observed.clone(), owner(true))));
        }
        let sources = cost.sources.into_iter();
        self.cost_owners = owners;
        self.cost_initialized = cost.initialized;
        self.cost = Arc::new(sources.map(|(id, source)| (id, Arc::new(source))).collect());
        self.update_cost_totals();
    }
}

/// What a reader of usage starts from: whether the costs were read before, and each source as it was then.
pub(crate) struct CostState {
    pub initialized: bool,
    pub sources: Costs,
}

impl Monitor {
    pub(crate) fn cost_state(self: &Arc<Self>) -> CostState {
        let locked = self.lock();
        CostState {
            initialized: locked.cost_initialized,
            sources: locked.cost.clone(),
        }
    }

    pub(crate) fn initialize_cost_sources(
        self: &Arc<Self>,
        cursors: BTreeMap<String, String>,
        consume_legacy: bool,
    ) -> bool {
        let mut locked = self.lock();
        let mut changed = !locked.cost_initialized;
        let mut sources = locked.cost.clone();
        for (id, cursor) in cursors {
            if sources.get(&id).is_some_and(|source| source.initialized) {
                continue;
            }
            let source = edit(Arc::make_mut(&mut sources), &id);
            source.cursor = cursor;
            source.initialized = true;
            changed = true;
        }
        let legacy = sources.get(LEGACY_SOURCE);
        if consume_legacy && legacy.is_some_and(|legacy| !legacy.cursor.is_empty()) {
            edit(Arc::make_mut(&mut sources), LEGACY_SOURCE)
                .cursor
                .clear();
            changed = true;
        }
        if changed {
            locked.set_costs(sources);
        }
        changed
    }

    pub(crate) fn apply_cost_observations(
        self: &Arc<Self>,
        source_id: &str,
        root: bool,
        cursor: String,
        observations: Vec<Observation>,
    ) -> bool {
        let mut locked = self.lock();
        let state = &mut *locked;
        let mut costs = state.cost.clone();
        let sources = Arc::make_mut(&mut costs);
        let observed = edit(sources, source_id);
        let mut changed = !state.cost_initialized
            || !observed.initialized
            || observed.cursor != cursor
            || observed.root != root;
        observed.cursor = cursor;
        observed.initialized = true;
        observed.root = root;
        for observation in observations.into_iter().map(trimmed) {
            let id = &observation.observation_id;
            if id.is_empty() || observation.model.is_empty() || !observation.usage.has_usage() {
                continue;
            }
            if observation.is_final {
                add_observed_usage(edit(sources, source_id), &observation);
                changed = true;
                continue;
            }
            let owner = state
                .cost_owners
                .entry(id.clone())
                .or_insert_with(|| CostOwner {
                    source: source_id.into(),
                    finalized: false,
                });
            if owner.finalized {
                continue;
            }
            let counted = sources.get(&owner.source);
            let prior = counted
                .and_then(|source| source.observations.get(id))
                .cloned();
            if prior.as_ref() == Some(&observation) {
                continue;
            }
            let source = edit(sources, &owner.source);
            if let Some(prior) = prior {
                let sum = source.ledger.entry(ledger_key(&prior)).or_default();
                *sum = sum.subtract(&prior.usage);
            }
            add_observed_usage(source, &observation);
            source.observations.insert(id.clone(), observation);
            changed = true;
        }
        if changed {
            locked.set_costs(costs);
        }
        changed
    }

    pub(crate) fn mark_cost_source(
        self: &Arc<Self>,
        source_id: &str,
        incomplete: bool,
        unavailable: bool,
        cursor: Option<String>,
    ) -> bool {
        let mut locked = self.lock();
        let prior = locked.cost.get(source_id);
        let mut source = prior.map(|prior| (**prior).clone()).unwrap_or_default();
        source.measurement_incomplete |= incomplete;
        source.usage_unavailable |= unavailable;
        source.initialized |= unavailable || cursor.is_some();
        let initializes = unavailable || cursor.is_some();
        if let Some(cursor) = cursor {
            source.cursor = cursor;
        }
        if locked.cost_initialized && prior.is_some_and(|prior| **prior == source) {
            return false;
        }
        Arc::make_mut(&mut locked.cost).insert(source_id.into(), Arc::new(source));
        locked.cost_initialized |= initializes;
        locked.update_cost_totals();
        true
    }

    pub(crate) async fn publish_cost(self: &Arc<Self>) -> bool {
        let view = self.lock().view();
        self.publish(view).await
    }

    pub async fn start_cost(self: &Arc<Self>) {
        if self.initialize_cost_sources(BTreeMap::new(), false) {
            self.publish_cost().await;
        }
    }

    fn replace_cost_source(
        self: &Arc<Self>,
        source_id: &str,
        root: bool,
        observations: Vec<Observation>,
    ) -> bool {
        let mut next = Source {
            root,
            initialized: true,
            ..Source::default()
        };
        for observation in observations.into_iter().map(trimmed) {
            if observation.model.is_empty() || !observation.usage.has_usage() {
                continue;
            }
            let key = LedgerKey {
                fast_mode: observation.fast_mode,
                ..LedgerKey::new(&observation.model, &observation.purpose)
            };
            let sum = next.ledger.entry(key).or_default();
            *sum = sum.add(&observation.usage);
        }
        let mut locked = self.lock();
        let same = |prior: &Arc<Source>| {
            next == Source {
                cursor: String::new(),
                ..(**prior).clone()
            }
        };
        if locked.cost_initialized && locked.cost.get(source_id).is_some_and(same) {
            return false;
        }
        let mut costs = locked.cost.clone();
        Arc::make_mut(&mut costs).insert(source_id.into(), Arc::new(next));
        locked
            .cost_owners
            .retain(|_, owner| owner.source != source_id);
        locked.set_costs(costs);
        true
    }

    pub async fn report_server_usage(
        self: &Arc<Self>,
        source: &str,
        root: bool,
        observations: Vec<Observation>,
    ) {
        if self.replace_cost_source(source, root, observations) {
            self.publish_cost().await;
        }
    }
}

// Spaces one session's session.cost.changed facts. A working agent's usage grows about every 8 s (p50 on the production
// bus, 2026-11-01); replaying that bus's 24 h to 2026-11-29 through a 30 s window cut its cost facts from 19,976 to
// 7,320 and its busiest hour from 2,493 to 949.
pub const COST_FACT_WINDOW: Duration = Duration::from_secs(30);

pub const COST_FACT_TIMER: &str = "session-cost-fact";

/// How a session's costs differ between two views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CostChange {
    pub changed: bool,
    pub durable: bool,
    pub usage_changed: bool,
}

pub fn cost_change(previous: &View, view: &View) -> CostChange {
    let outer = previous.cost_initialized != view.cost_initialized
        || previous.cost.len() != view.cost.len();
    let mut change = CostChange {
        changed: outer,
        durable: outer,
        usage_changed: false,
    };
    for (id, prior) in previous.cost.iter() {
        if !view.cost.contains_key(id) {
            change.usage_changed |=
                !prior.ledger.is_empty() || prior.usage_unavailable || prior.measurement_incomplete;
        }
    }
    for (id, source) in view.cost.iter() {
        let known = previous.cost.get(id);
        let prior = known.cloned().unwrap_or_default();
        let measured = prior.usage_unavailable != source.usage_unavailable
            || prior.measurement_incomplete != source.measurement_incomplete;
        let flags = known.is_none()
            || prior.root != source.root
            || prior.initialized != source.initialized
            || measured;
        let ledger = prior.ledger != source.ledger;
        change.changed |= flags || ledger;
        change.durable |= flags;
        change.usage_changed |= measured || ledger;
    }
    change
}
