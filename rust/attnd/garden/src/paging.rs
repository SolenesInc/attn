use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_garden::garden::{PlotTree, Seed, Seeds, parent_of};
use attn_protocol::go_values::{
    EDGE_PART_OF, MAX_GARDEN_LOOKUP_IDS, STATUS_HARVESTED, STATUS_WITHERED,
};
use attn_protocol::{
    GardenBedClosedTally, GardenClosedCounts, GardenClosedTally, GardenSeedsPageMessage,
    GardenSeedsPageResultMessage, ResolvedSlug,
};
use attn_rt::docstore::DocError;
use attn_rt::golang;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result};
use attnd_base::garden::read::{GardenRead, SeedsFound};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::seeds::{GardenSeeds, Stamp};

const DEFAULT_PAGE: i64 = 50;

const MAX_PAGE: i64 = 200;

const MAX_PARENT_HOPS: usize = 32;

pub fn root_of<'a>(seed: &'a Seed, plots: &'a PlotTree) -> &'a Seed {
    let mut root = seed;
    for _ in 0..MAX_PARENT_HOPS {
        let Some(parent) = parent_of(root).and_then(|id| plots.seed(id)) else {
            break;
        };
        root = parent;
    }
    root
}

/// The plots that a seed is in, the root first.
pub fn ancestors_of(seed: &Seed, plots: &PlotTree) -> Seeds {
    let mut chain: Seeds = Vec::new();
    let mut seen = HashSet::from([&seed.id[..]]);
    let mut parent = parent_of(seed);
    for _ in 0..MAX_PARENT_HOPS {
        let above = parent.filter(|id| !seen.contains(id));
        let Some(above) = above.and_then(|id| plots.seed(id)) else {
            break;
        };
        seen.insert(&above.id);
        chain.push(Arc::clone(above));
        parent = parent_of(above);
    }
    chain.reverse();
    chain
}

/// The seeds that an edge other than a plot's joins to a seed: first those that it names, then those that name it.
pub fn related_of(seed: &Seed, seeds: &[Arc<Seed>], plots: &PlotTree) -> Seeds {
    let mut seen = HashSet::from([&seed.id[..]]);
    let mut related = Vec::new();
    let named = seed.edges.iter().filter(|edge| edge.kind != EDGE_PART_OF);
    let named = named.filter_map(|edge| plots.seed(&edge.to));
    let naming = seeds.iter().filter(|other| {
        let mut edges = other.edges.iter();
        edges.any(|edge| edge.kind != EDGE_PART_OF && edge.to == seed.id)
    });
    for other in named.chain(naming) {
        if seen.insert(&other.id) {
            related.push(Arc::clone(other));
        }
    }
    related
}

fn count_closed(tally: &mut GardenClosedTally, status: &str) {
    match status {
        STATUS_HARVESTED => tally.harvested += 1,
        STATUS_WITHERED => tally.withered += 1,
        _ => {}
    }
}

pub fn state_changed(seed: &Seed, stamp: Stamp) -> SystemTime {
    let said = golang::parse_rfc3339(seed.state_changed_at.trim());
    said.unwrap_or(match stamp.updated_at == golang::zero_time() {
        true => stamp.created_at,
        false => stamp.updated_at,
    })
}

/// A place in a list that has the newest first.
type Cursor = (SystemTime, String);

fn write_cursor(at: SystemTime, id: &str) -> String {
    format!("{}|{id}", golang::rfc3339_nano(at))
}

fn read_cursor(text: &str) -> Option<Cursor> {
    let (at, id) = text.split_once('|').filter(|(_, id)| !id.is_empty())?;
    Some((golang::parse_rfc3339(at)?, id.into()))
}

/// How many seeds one answer holds, of the seeds asked for.
pub fn page_size(asked: Option<i64>) -> Result<usize> {
    match asked.unwrap_or_default() {
        limit if limit < 0 => Err(Error::Other(format!("limit {limit} cannot be negative"))),
        0 => Ok(DEFAULT_PAGE as usize),
        limit => Ok(limit.min(MAX_PAGE) as usize),
    }
}

#[methods]
impl GardenRead {
    /// Whether no plot that is planted here holds a seed.
    fn is_top(&self, seed: &Seed) -> bool {
        parent_of(seed).is_none_or(|parent| self.plots().seed(parent).is_none())
    }

    pub fn closed_counts(&self) -> GardenClosedCounts {
        let mut counts = GardenClosedCounts::default();
        let mut by_bed: BTreeMap<String, GardenClosedTally> = BTreeMap::new();
        for seed in self.seeds() {
            if !self.is_top(seed) || !self.plots().is_hidden_closed(seed) {
                continue;
            }
            if seed.automation_id > 0 {
                count_closed(&mut counts.automations, &seed.status);
                continue;
            }
            count_closed(&mut counts.all, &seed.status);
            let bed = self.root_bed(seed);
            let tally = match bed.is_empty() {
                true => &mut counts.unassigned,
                false => by_bed.entry(bed).or_default(),
            };
            count_closed(tally, &seed.status);
        }
        let by_bed = by_bed
            .into_iter()
            .map(|(bed_id, tally)| GardenBedClosedTally {
                bed_id,
                harvested: tally.harvested,
                withered: tally.withered,
            });
        counts.by_bed = by_bed.collect();
        counts
    }

    pub fn is_in_bed_scope(&self, seed: &Seed, scope: &str) -> bool {
        let root = root_of(seed, self.plots());
        let automated = root.automation_id > 0;
        match scope {
            "" => true,
            "automations" => automated,
            "all" => !automated,
            "unassigned" => !automated && self.root_bed(root).is_empty(),
            bed => !automated && self.root_bed(root) == bed,
        }
    }

    fn has_tender(&self, seed: &Seed, wanted: &str) -> bool {
        seed.tender.as_ref().is_some_and(|tender| {
            let view = self.parties.view(tender);
            view.r#ref.as_str() == wanted || view.session_id.is_some_and(|id| id.as_str() == wanted)
        })
    }
}

#[methods]
impl Daemon {
    pub async fn garden_seeds_page(
        self: &Arc<Self>,
        profile: &str,
        msg: &GardenSeedsPageMessage,
    ) -> Result<GardenSeedsPageResultMessage> {
        let said = |field: &Option<String>| field.as_deref().unwrap_or_default().trim().to_string();
        let status = said(&msg.status);
        let closed_only = match &status[..] {
            "" | "closed" => true,
            "all" => false,
            status => {
                return Err(Error::Other(format!(
                    "invalid status {}: want closed or all",
                    quote(status)
                )));
            }
        };
        let limit = page_size(msg.limit)?;
        let before =
            match &said(&msg.before)[..] {
                "" => None,
                before => Some(read_cursor(before).ok_or_else(|| {
                    Error::Other(format!("invalid before cursor {}", quote(before)))
                })?),
            };
        let mut reply = GardenSeedsPageResultMessage::default();
        if profile.is_empty() {
            return Ok(reply);
        }
        let read = match self.read_garden(profile).await {
            Err(err) if err.is_undeclared() => return Ok(reply),
            read => read?,
        };
        let (plot, scope) = (said(&msg.plot_id), said(&msg.bed));
        let (planter, tender) = (said(&msg.planter), said(&msg.tender));
        let query = to_lower(&said(&msg.query));
        let by_somebody = !planter.is_empty() || !tender.is_empty();
        let mut seeds: Seeds = match (by_somebody, &plot[..]) {
            (true, _) => read.seeds().clone(),
            (false, "") => {
                let top = read.seeds().iter().filter(|seed| read.is_top(seed));
                top.cloned().collect()
            }
            (false, plot) => read.plots().children(plot).cloned().collect(),
        };
        let scoped = plot.is_empty() && !by_somebody;
        seeds.retain(|seed| {
            let planted_by = || seed.planter.as_ref().map(ToString::to_string);
            let holds = |text: &str| to_lower(text).contains(&query);
            (!closed_only || read.plots().is_hidden_closed(seed))
                && (planter.is_empty() || planted_by().unwrap_or_default() == planter)
                && (tender.is_empty() || read.has_tender(seed, &tender))
                && (!scoped || read.is_in_bed_scope(seed, &scope))
                && (query.is_empty() || holds(&seed.title) || holds(&seed.id))
        });
        let count = |status: &str| seeds.iter().filter(|seed| seed.status == status).count() as i64;
        reply.harvested = count(STATUS_HARVESTED);
        reply.withered = count(STATUS_WITHERED);
        reply.total = seeds.len() as i64;

        let keyed = seeds.into_iter().map(|seed| {
            let stamp = read.stamp(&seed.id);
            let at = match closed_only {
                true => state_changed(&seed, stamp),
                false => stamp.created_at,
            };
            (at, seed)
        });
        let mut keyed: Vec<(SystemTime, Arc<Seed>)> = keyed.collect();
        if closed_only {
            keyed.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| y.id.cmp(&x.id)));
        }
        let start = before.map_or(0, |(cursor, cursor_id)| {
            keyed.partition_point(|(at, seed)| (*at, &seed.id) >= (cursor, &cursor_id))
        });
        let end = (start + limit).min(keyed.len());
        let page = &keyed[start..end];
        if let Some((at, last)) = page.last().filter(|_| end < keyed.len()) {
            reply.next_before = Some(write_cursor(*at, &last.id));
        }
        let page: Seeds = page.iter().map(|(_, seed)| Arc::clone(seed)).collect();
        reply.seeds = self.seeds_without_bodies(&read, &page).await;
        Ok(reply)
    }

    /// The seeds of a profile that ids and slugs name. A slug that several share names the newest.
    pub async fn look_up_seeds(
        &self,
        profile: &str,
        ids: &[String],
        slugs: &[String],
    ) -> Result<SeedsFound> {
        let asked = (ids.len() + slugs.len()) as i64;
        if profile.is_empty() || asked == 0 {
            return Ok(Default::default());
        }
        if asked > MAX_GARDEN_LOOKUP_IDS {
            return Err(Error::Other(format!(
                "asked for {asked} seeds; lookup accepts at most {MAX_GARDEN_LOOKUP_IDS}"
            )));
        }
        let all = match self.remembered_garden_seeds().await {
            Err(DocError::Undeclared { .. }) => return Ok(Default::default()),
            all => all?,
        };
        let mut named: Vec<String> = ids.iter().map(|id| id.trim().to_string()).collect();
        let by_slug = namesakes(&all, profile, slugs);
        named.extend(by_slug.values().map(|held| held.newest.to_owned()));
        let mut seen = HashSet::new();
        named.retain(|id| {
            let seed = all.plots.seed(id);
            seed.is_some_and(|seed| seed.profile_id == profile) && seen.insert(id.clone())
        });
        if named.is_empty() {
            return Ok(Default::default());
        }
        let read = match self.read_garden(profile).await {
            Err(err) if err.is_undeclared() => return Ok(Default::default()),
            read => read?,
        };
        let seeds = named.iter().filter_map(|id| read.plots().seed(id));
        let seeds = seeds.cloned().collect();
        let alone = by_slug.iter().filter(|(_, held)| !held.is_shared);
        let resolved_slugs = alone.map(|(slug, held)| ResolvedSlug {
            slug: (*slug).into(),
            seed_id: held.newest.into(),
        });
        Ok(SeedsFound {
            resolved_slugs: resolved_slugs.collect(),
            read,
            seeds,
        })
    }
}

/// The seeds of a profile that have one slug.
struct Namesakes<'a> {
    newest: &'a str,
    created_at: SystemTime,
    is_shared: bool,
}

fn namesakes<'a>(
    all: &'a GardenSeeds,
    profile: &str,
    slugs: &[String],
) -> BTreeMap<&'a str, Namesakes<'a>> {
    let wanted: HashSet<&str> = slugs.iter().map(|slug| slug.trim()).collect();
    let mut by_slug: BTreeMap<&str, Namesakes> = BTreeMap::new();
    let named = all.seeds.iter().filter(|seed| {
        seed.profile_id == profile
            && !seed.step_slug.is_empty()
            && wanted.contains(&seed.step_slug[..])
    });
    for seed in named {
        let created_at = all.stamps[&seed.id].created_at;
        let held = by_slug.entry(&seed.step_slug);
        let held = held.and_modify(|held| held.is_shared = true);
        let held = held.or_insert(Namesakes {
            newest: &seed.id,
            created_at,
            is_shared: false,
        });
        if created_at > held.created_at {
            (held.newest, held.created_at) = (&seed.id, created_at);
        }
    }
    by_slug
}
