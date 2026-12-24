use std::collections::HashSet;
use std::sync::Arc;

use super::{PlotTree, Seed, Seeds, closed, parent_of};

/// At most `limit` seeds, except that every open seed and the plots above it are always kept.
pub fn window(seeds: &[Arc<Seed>], limit: usize) -> Seeds {
    if seeds.len() <= limit {
        return seeds.to_vec();
    }
    let index = super::by_id(seeds);
    let open = seeds.iter().filter(|seed| !closed(&seed.status));
    let mut keep = with_plots(open, |id| index.get(id).copied());
    for seed in seeds {
        if keep.len() >= limit {
            break;
        }
        keep.insert(&seed.id);
    }
    kept(seeds, &keep)
}

/// The open and the pinned seeds, with the plots above them.
pub fn live_window(seeds: &[Arc<Seed>], plots: &PlotTree, pinned: &HashSet<String>) -> Seeds {
    let live = seeds
        .iter()
        .filter(|seed| !closed(&seed.status) || pinned.contains(&seed.id));
    kept(seeds, &with_plots(live, |id| plots.seed(id)))
}

fn with_plots<'a>(
    seeds: impl Iterator<Item = &'a Arc<Seed>>,
    plot: impl Fn(&str) -> Option<&'a Arc<Seed>>,
) -> HashSet<&'a str> {
    let mut keep = HashSet::new();
    for seed in seeds {
        let mut next = Some(seed);
        while let Some(seed) = next.filter(|seed| keep.insert(&seed.id[..])) {
            next = parent_of(seed).and_then(&plot);
        }
    }
    keep
}

fn kept(seeds: &[Arc<Seed>], keep: &HashSet<&str>) -> Seeds {
    let kept = seeds.iter().filter(|seed| keep.contains(&seed.id[..]));
    kept.cloned().collect()
}
