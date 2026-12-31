use std::collections::{BTreeMap, BTreeSet, HashSet};

use attn_client::TileKey;
use attn_protocol::{GardenSearchMessage, GardenSearchResultMessage, Seed};
use attn_tile::{Data, SeedFilter, SeedsAsk};
use rune::Tx;

use crate::State;
use crate::requests::Answer;

/// What the app knows of an ask that a screen made with `read.seeds`.
#[derive(Default)]
struct Asked {
    /// The request that waits for its answer.
    request: Option<String>,
    /// The garden's revision when the app last asked.
    garden_at: Option<u64>,
    seeds: Vec<Data>,
    total: i64,
    error: Option<String>,
    answered: bool,
}

#[derive(Default)]
pub(super) struct FoundSeeds {
    asked: BTreeMap<SeedsAsk, Asked>,
    pub(super) moved: bool,
}

impl FoundSeeds {
    /// Each answer, by the key of its ask.
    pub(super) fn slice(&self) -> BTreeMap<String, Data> {
        (self.asked.iter())
            .filter(|(_, asked)| asked.answered)
            .map(|(ask, asked)| {
                let fields = [
                    ("seeds", Some(Data::List(asked.seeds.clone()))),
                    ("total", Some(Data::Integer(asked.total))),
                    ("error", asked.error.as_deref().map(Data::from)),
                ];
                let fields = (fields.into_iter())
                    .filter_map(|(name, value)| Some((name.to_owned(), value?)))
                    .collect();
                (ask.key(), Data::Map(fields))
            })
            .collect()
    }

    /// Lets each ask be made again on a new connection.
    pub(super) fn reconnected(&mut self) {
        for asked in self.asked.values_mut() {
            asked.request = None;
            asked.garden_at = None;
        }
    }

    fn answered(&mut self, ask: &SeedsAsk, request: &str, answer: Answer) {
        let Some(asked) = self.asked.get_mut(ask) else {
            return;
        };
        if asked.request.as_deref() != Some(request) {
            return;
        }
        asked.request = None;
        asked.answered = true;
        self.moved = true;
        let reply = answer.parse::<GardenSearchResultMessage>();
        let failed = |why: Option<String>| {
            Some(why.unwrap_or_else(|| "Could not search the garden".to_owned()))
        };
        match reply {
            Some(reply) if reply.success => {
                let seeds = reply.hits.iter().map(|hit| Data::Map(fields_of(&hit.seed)));
                asked.seeds = seeds.collect();
                asked.total = reply.total;
                asked.error = None;
            }
            reply => asked.error = failed(reply.and_then(|reply| reply.error)),
        }
    }
}

/// A seed as a module reads it, without its answers and its result.
pub(super) fn fields_of(seed: &Seed) -> BTreeMap<String, Data> {
    let text = |value: &Option<String>| value.as_deref().map(Data::from);
    let plot = crate::garden::model::parent_of(seed);
    let is_closed = ["harvested", "withered"].contains(&&*seed.status);
    let fields = [
        ("id", Some(Data::from(seed.id.as_str()))),
        ("title", Some(Data::from(seed.title.as_str()))),
        ("step_slug", Some(Data::from(seed.step_slug.as_str()))),
        ("status", Some(Data::from(seed.status.as_str()))),
        ("bed_id", text(&seed.bed_id)),
        ("pulse", text(&seed.pulse)),
        (
            "part_of",
            Some(plot).filter(|id| !id.is_empty()).map(Data::from),
        ),
        (
            "agent",
            seed.last_execution_id
                .as_ref()
                .map(|id| Data::from(id.as_str())),
        ),
        ("reason", text(&seed.reason)),
        ("created_at", Some(Data::from(seed.created_at.as_str()))),
        (
            "closed_at",
            is_closed.then(|| Data::from(seed.state_changed_at.as_str())),
        ),
    ];
    (fields.into_iter())
        .filter_map(|(name, value)| Some((name.to_owned(), value?)))
        .collect()
}

/// Asks the home for the seeds that the screens in `seen` read, once for each ask and again once the garden has
/// changed since. An ask waits for its answer before it is made again.
pub(crate) fn ask_seeds(state: &mut State, seen: &HashSet<TileKey>, tx: &mut Tx) {
    let wanted = state.scripts.seeds_wanted();
    if wanted.is_empty() && state.modules.found_seeds.asked.is_empty() {
        return;
    }
    let mut keep = BTreeSet::new();
    let mut looked_at = BTreeSet::new();
    for (screen, wanted) in wanted {
        if seen.contains(&screen) {
            looked_at.extend(wanted.asked.iter().cloned());
        }
        keep.extend(wanted.asked);
        keep.extend(wanted.given);
    }
    let garden_at = Some(state.facts.garden.revision);
    let found = &mut state.modules.found_seeds;
    let before = found.asked.len();
    found.asked.retain(|ask, _| keep.contains(ask));
    found.moved |= found.asked.len() != before;
    for ask in looked_at {
        let asked = state
            .modules
            .found_seeds
            .asked
            .entry(ask.clone())
            .or_default();
        if asked.request.is_some() || asked.garden_at == garden_at {
            continue;
        }
        let request = state.next_request_id();
        if let Some(asked) = state.modules.found_seeds.asked.get_mut(&ask) {
            asked.garden_at = garden_at;
            asked.request = Some(request.clone());
        }
        let words = ask.search.split(' ').filter(|word| !word.is_empty());
        let terms: Vec<String> = words.map(str::to_owned).collect();
        let is = match ask.closed {
            Some(true) => "closed",
            Some(false) => "open",
            None => "any",
        };
        let (bed_id, no_bed) = SeedFilter::split(ask.bed.as_ref());
        let (plot_id, no_plot) = SeedFilter::split(ask.plot.as_ref());
        let (tender_id, no_tender) = SeedFilter::split(ask.tender.as_ref());
        let command = GardenSearchMessage {
            request_id: request.clone(),
            terms: (!terms.is_empty()).then_some(terms),
            is: Some(vec![is.to_owned()]),
            worker_of: ask.worker_of.clone(),
            ids: ask.ids.clone(),
            bed_id,
            no_bed,
            plot_id,
            no_plot,
            tender_id,
            no_tender,
            after: ask.after.clone(),
            limit: Some(ask.first),
            ..GardenSearchMessage::new()
        };
        state.ask_as(
            request.clone(),
            &command,
            move |state, answer, _| {
                (state.modules.found_seeds).answered(&ask, &request, answer);
            },
            tx,
        );
    }
}
