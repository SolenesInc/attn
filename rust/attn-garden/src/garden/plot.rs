use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::{
    REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE, STATUS_GROWING, STATUS_HARVESTED,
    STATUS_PARKED, STATUS_WITHERED,
};
use attn_rt::gojson::{from_json, is_default, to_json};
use attn_rt::golang::quote;

use super::edges::blocked_ids;
use super::{
    Check, CheckTally, Refusable, Seed, Seeds, closed, parent_of, refuse, step_slug,
    validate_check_definitions, validate_plant, within,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub total: usize,
    pub done: usize,
    pub withered: usize,
    pub growing: usize,
    pub parked: usize,
    pub ready: usize,
    pub blocked: usize,
    pub checks: CheckTally,
}

/// The seeds of a profile with their plots looked up once.
#[derive(Debug, Clone, Default)]
pub struct PlotTree {
    seeds: Seeds,
    by_id: HashMap<String, usize>,
    children: HashMap<String, Vec<usize>>,
    blocked: HashSet<String>,
    open_below: HashSet<String>,
}

impl PlotTree {
    pub fn new(seeds: &[Arc<Seed>]) -> PlotTree {
        let mut tree = PlotTree {
            seeds: seeds.to_vec(),
            blocked: blocked_ids(seeds).into_iter().map(String::from).collect(),
            ..PlotTree::default()
        };
        for (at, seed) in seeds.iter().enumerate() {
            tree.by_id.insert(seed.id.clone(), at);
            if let Some(parent) = parent_of(seed) {
                tree.children.entry(parent.into()).or_default().push(at);
            }
        }
        for seed in seeds.iter().filter(|seed| !closed(&seed.status)) {
            let mut below = seed;
            while let Some(parent) = parent_of(below) {
                let Some(at) = tree.by_id.get(parent) else {
                    break;
                };
                if !tree.open_below.insert(parent.into()) {
                    break;
                }
                below = &seeds[*at];
            }
        }
        tree
    }

    pub fn seed(&self, id: &str) -> Option<&Arc<Seed>> {
        self.by_id.get(id).map(|at| &self.seeds[*at])
    }

    pub fn children(&self, plot_id: &str) -> impl DoubleEndedIterator<Item = &Arc<Seed>> {
        let children = self.children.get(plot_id).into_iter().flatten();
        children.map(|at| &self.seeds[*at])
    }

    pub(super) fn leaf(&self, id: &str) -> bool {
        !self.children.contains_key(id)
    }

    pub(super) fn descendants(&self, crown_id: &str) -> Vec<&Arc<Seed>> {
        let mut seen = HashSet::from([crown_id]);
        let mut below: Vec<&Arc<Seed>> = Vec::new();
        let mut next = vec![crown_id];
        while let Some(id) = next.pop() {
            for at in self.children.get(id).into_iter().flatten() {
                let child = &self.seeds[*at];
                if seen.insert(&child.id) {
                    below.push(child);
                    next.push(&child.id);
                }
            }
        }
        below
    }

    pub fn is_hidden_closed(&self, seed: &Seed) -> bool {
        closed(&seed.status) && !self.open_below.contains(&seed.id)
    }

    /// The crown and every seed below it, in the garden's order.
    pub fn in_plot(&self, crown_id: &str) -> Vec<&Arc<Seed>> {
        let below = self.descendants(crown_id);
        let mut inside: HashSet<&str> = below.iter().map(|seed| &seed.id[..]).collect();
        inside.insert(crown_id);
        let seeds = self.seeds.iter();
        seeds.filter(|seed| inside.contains(&seed.id[..])).collect()
    }

    pub fn progress(&self, crown_id: &str, ready: &HashSet<String>) -> Progress {
        let mut progress = Progress::default();
        for seed in self.descendants(crown_id) {
            progress.total += 1;
            match &seed.status[..] {
                STATUS_HARVESTED => progress.done += 1,
                STATUS_WITHERED => progress.withered += 1,
                STATUS_GROWING => progress.growing += 1,
                STATUS_PARKED => progress.parked += 1,
                _ => {}
            }
            if ready.contains(&seed.id) {
                progress.ready += 1;
            }
            if !closed(&seed.status) && self.blocked.contains(&seed.id) {
                progress.blocked += 1;
            }
        }
        if progress.total > 0 {
            progress.checks = self.check_tally(crown_id);
        }
        progress
    }
}

pub const DEFAULT_STALE_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub fn stale(
    seeds: &[Arc<Seed>],
    last_moved: &HashMap<String, SystemTime>,
    window: Duration,
    now: SystemTime,
) -> Seeds {
    let stale = seeds.iter().filter(|seed| {
        let moved = last_moved.get(&seed.id);
        let still = moved.and_then(|moved| now.duration_since(*moved).ok());
        !closed(&seed.status) && still.is_some_and(|still| still >= window)
    });
    stale.cloned().collect()
}

from_json! {
    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct PlotChildSpec {
        pub title: String,
        #[serde(skip_serializing_if = "is_default")]
        pub body: String,
        #[serde(skip_serializing_if = "is_default")]
        pub checks: Vec<Check>,
        /// The titles or step slugs of the siblings that this child waits for.
        #[serde(skip_serializing_if = "is_default")]
        pub after: Vec<String>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct PlotSpec {
        pub title: String,
        #[serde(skip_serializing_if = "is_default")]
        pub body: String,
        #[serde(skip_serializing_if = "is_default")]
        pub checks: Vec<Check>,
        #[serde(skip_serializing_if = "is_default")]
        pub part_of: String,
        #[serde(skip_serializing_if = "is_default")]
        pub discovered_from: String,
        #[serde(skip_serializing_if = "is_default")]
        pub bed: String,
        pub children: Vec<PlotChildSpec>,
    }
}
to_json!(PlotChildSpec, PlotSpec);

pub fn validate_plot_spec(spec: &PlotSpec) -> Refusable<()> {
    validate_plant(&spec.title, &spec.body).map_err(|err| within("crown", err))?;
    validate_plot_checks(spec)?;
    if spec.children.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a plot is a crown with children and this payload has none; to plant one seed use `{attn seed plant}`",
        );
    }
    let slugs: Vec<String> = spec
        .children
        .iter()
        .map(|child| step_slug(&child.title))
        .collect();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (at, (child, slug)) in spec.children.iter().zip(&slugs).enumerate() {
        validate_plant(&child.title, &child.body)
            .map_err(|err| within(&format!("child {}", at + 1), err))?;
        if let Some(before) = index.insert(slug, at) {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "children {} and {} both derive the step slug {}; after addresses siblings by slug, so retitle one",
                    before + 1,
                    at + 1,
                    quote(slug)
                ),
            );
        }
    }
    let mut after = Vec::with_capacity(spec.children.len());
    for (at, child) in spec.children.iter().enumerate() {
        let mut waits = Vec::with_capacity(child.after.len());
        for sibling in &child.after {
            let Some(found) = index.get(&step_slug(sibling)[..]) else {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "child {} waits for {}, which is no sibling's title or step slug; the slugs here are {}",
                        at + 1,
                        quote(sibling),
                        slugs.join(", ")
                    ),
                );
            };
            waits.push(*found);
        }
        after.push(waits);
    }
    if let Some((from, to)) = after_cycle(&after) {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} and {} wait for each other through after, so neither child would ever be ready; sequence one way only",
                quote(&slugs[from]),
                quote(&slugs[to])
            ),
        );
    }
    Ok(())
}

fn validate_plot_checks(spec: &PlotSpec) -> Refusable<()> {
    let mut used_by: HashMap<&str, String> = HashMap::new();
    let children = spec.children.iter().enumerate();
    let children = children.map(|(at, child)| (format!("child {}", at + 1), &child.checks));
    for (place, checks) in [("the crown".into(), &spec.checks)]
        .into_iter()
        .chain(children)
    {
        let named = place.trim_start_matches("the ");
        validate_check_definitions(checks).map_err(|err| within(named, err))?;
        for check in checks {
            if let Some(owner) = used_by.insert(&check.id, place.clone()) {
                return refuse(
                    REFUSAL_CONFLICT,
                    format!(
                        "{place} and {owner} both define {}; one id names one statement in a plot tree",
                        check.id
                    ),
                );
            }
        }
    }
    Ok(())
}

/// The two ends of the first wait that closes a circle.
fn after_cycle(after: &[Vec<usize>]) -> Option<(usize, usize)> {
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        Never,
        OnTheWay,
        Done,
    }
    let mut seen = vec![Seen::Never; after.len()];
    for start in 0..after.len() {
        if seen[start] != Seen::Never {
            continue;
        }
        seen[start] = Seen::OnTheWay;
        let mut way = vec![(start, after[start].iter())];
        while let Some((at, untried)) = way.last_mut() {
            let Some(next) = untried.next() else {
                seen[*at] = Seen::Done;
                way.pop();
                continue;
            };
            match seen[*next] {
                Seen::OnTheWay => return Some((*at, *next)),
                Seen::Done => {}
                Seen::Never => {
                    seen[*next] = Seen::OnTheWay;
                    way.push((*next, after[*next].iter()));
                }
            }
        }
    }
    None
}

pub fn open_children(seeds: &[Arc<Seed>], plot_id: &str) -> Seeds {
    let open = seeds
        .iter()
        .filter(|seed| parent_of(seed) == Some(plot_id) && !closed(&seed.status));
    open.cloned().collect()
}

/// Stands behind the refusal of a plot that closes before its children.
#[derive(Debug, Clone)]
pub struct OpenChildrenError {
    pub plot_id: String,
    pub children: Seeds,
}

impl fmt::Display for OpenChildrenError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{} has open child seeds", self.plot_id)
    }
}

impl std::error::Error for OpenChildrenError {}

pub fn check_plot_close(seed: &Seed, open_children: &[Arc<Seed>]) -> Refusable<()> {
    if open_children.is_empty() {
        return Ok(());
    }
    let children = open_children.iter();
    let children: Vec<String> = children
        .map(|child| format!("{} {}", child.id, child.status))
        .collect();
    let refused = RefusedError::new(
        REFUSAL_WRONG_STATE,
        format!(
            "{id} has {} open child seeds ({}); a plot closes after them: `{{attn seed replant {id}}}` hands it back if your part is done, or close or move those seeds first",
            children.len(),
            children.join(", "),
            id = seed.id
        ),
    );
    Err(refused.because(OpenChildrenError {
        plot_id: seed.id.clone(),
        children: open_children.to_vec(),
    }))
}
