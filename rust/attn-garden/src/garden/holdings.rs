use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::who::{MemberKey, Party};

use super::{Seed, Seeds, by_id, closed, parent_of};

/// The open seeds that a crew member tends, the latest change first.
pub fn held(seeds: &[Arc<Seed>], member: &MemberKey) -> Seeds {
    let tender = Some(Party::member(member.clone()));
    let open = seeds
        .iter()
        .filter(|seed| !closed(&seed.status) && seed.tender == tender);
    let mut held: Seeds = open.cloned().collect();
    held.sort_by(|a, b| {
        let latest = b.state_changed_at.cmp(&a.state_changed_at);
        latest.then_with(|| a.id.cmp(&b.id))
    });
    held
}

pub fn plots_of(seeds: &[Arc<Seed>], held: &[Arc<Seed>]) -> Seeds {
    let index = by_id(seeds);
    let mut seen = HashSet::new();
    let plots = held.iter().filter_map(|seed| {
        let plot = index.get(parent_of(seed)?)?;
        seen.insert(&plot.id).then(|| Arc::clone(plot))
    });
    plots.collect()
}
