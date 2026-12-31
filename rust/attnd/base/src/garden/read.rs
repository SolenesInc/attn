use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_garden::garden::{PlotTree, Seeds};
use attn_protocol::{ResolvedSlug, SeedPlotProgress};
use attn_rt::golang;
use attn_store::WatchedPullRequest;

use crate::garden::checks::tally_wire;
use crate::garden::parties::Parties;
use attnd_state::garden::seeds::{GardenBeds, GardenSeeds, Stamp};

/// The garden of a profile and the agents it names, as they were at one read.
#[derive(Default)]
pub struct GardenRead {
    pub garden: Arc<GardenSeeds>,
    pub parties: Parties,
    pub beds: Arc<GardenBeds>,
    pub ready: HashSet<String>,
    pub watches: HashMap<String, Vec<WatchedPullRequest>>,
}

/// The seeds that a lookup found, with the garden that they are in.
#[derive(Default)]
pub struct SeedsFound {
    pub read: GardenRead,
    pub seeds: Seeds,
    /// The slugs asked for that one seed of the profile has alone.
    pub resolved_slugs: Vec<ResolvedSlug>,
}

impl GardenRead {
    pub fn seeds(&self) -> &Seeds {
        &self.garden.seeds
    }

    pub fn plots(&self) -> &PlotTree {
        &self.garden.plots
    }

    pub fn stamp(&self, id: &str) -> Stamp {
        let never = Stamp {
            rev: 0,
            created_at: golang::zero_time(),
            updated_at: golang::zero_time(),
        };
        self.garden.stamps.get(id).copied().unwrap_or(never)
    }

    pub fn progress(&self, id: &str) -> Option<SeedPlotProgress> {
        let progress = self.plots().progress(id, &self.ready);
        (progress.total > 0).then(|| SeedPlotProgress {
            blocked: progress.blocked as i64,
            checks: tally_wire(progress.checks),
            done: progress.done as i64,
            growing: progress.growing as i64,
            parked: progress.parked as i64,
            ready: progress.ready as i64,
            total: progress.total as i64,
            withered: progress.withered as i64,
        })
    }
}
