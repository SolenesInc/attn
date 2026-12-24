use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_protocol::go_values::{
    EDGE_BLOCKS, EDGE_DISCOVERED_FROM, EDGE_PART_OF, EDGE_RELATES_TO, EDGE_SOWN_FROM,
    LINKABLE_KINDS, REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND,
    REFUSAL_WRONG_STATE, STATUS_PARKED,
};
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use super::check::{check_id_numbered, highest_check_number};
use super::{Edge, PlotTree, Refusable, Seed, Seeds, closed, refuse};

pub fn parse_edge_kind(raw: &str) -> Refusable<&'static str> {
    let kind = to_lower(raw);
    let kind = kind.trim();
    if let Some(known) = LINKABLE_KINDS.iter().find(|known| **known == kind) {
        return Ok(known);
    }
    let kinds = LINKABLE_KINDS.join(" and ");
    if [EDGE_SOWN_FROM, EDGE_RELATES_TO].contains(&kind) {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is a real edge kind but nothing links one yet; the kinds you can link are {kinds}",
                quote(kind)
            ),
        );
    }
    refuse(
        REFUSAL_INVALID_INPUT,
        format!(
            "{} is not how two seeds relate; the kinds are {kinds}",
            quote(raw)
        ),
    )
}

/// The seed with its new edge, or None when it already has that edge.
pub fn link(
    seeds: &[Arc<Seed>],
    from_id: &str,
    kind: &str,
    to_id: &str,
) -> Refusable<Option<Seed>> {
    let (from, to) = link_ends(seeds, from_id, kind, to_id)?;
    let edge = Edge {
        kind: kind.into(),
        to: to.id.clone(),
    };
    if from.edges.contains(&edge) {
        return Ok(None);
    }
    if kind == EDGE_PART_OF {
        may_join(seeds, from, to)?;
    }
    if [EDGE_BLOCKS, EDGE_PART_OF].contains(&kind)
        && let Some(path) = reaches(seeds, &to.id, kind, &from.id)
    {
        return refuse_cycle(&from.id, kind, &to.id, &path);
    }
    let mut next = from.clone();
    next.edges.push(edge);
    Ok(Some(next))
}

fn may_join(seeds: &[Arc<Seed>], from: &Seed, to: &Seed) -> Refusable<()> {
    if let Some(parent) = parent_of(from) {
        return refuse(
            REFUSAL_WRONG_STATE,
            format!(
                "{from} is already part of {parent}, and a seed sits in one plot: `{{attn seed unlink {from} part-of {parent}}}` first, then link it to {to}",
                from = from.id,
                to = to.id
            ),
        );
    }
    let tree = PlotTree::new(seeds);
    let moving = || tree.checks_under(&from.id);
    let Some((check, owner)) = tree.used_check_id(&to.id, moving()) else {
        return Ok(());
    };
    let there = highest_check_number(tree.checks_under(tree.root(&to.id)));
    let joined = there.max(highest_check_number(moving())) + 1;
    refuse(
        REFUSAL_CONFLICT,
        format!(
            "{} and {} would both be in one plot tree with check {check}, which {owner} already uses; one id names one statement in a plot tree, so they cannot share a plot. The next free id across both is {}",
            from.id,
            to.id,
            check_id_numbered(joined)
        ),
    )
}

pub fn unlink(seeds: &[Arc<Seed>], from_id: &str, kind: &str, to_id: &str) -> Refusable<Seed> {
    let (from, to) = link_ends(seeds, from_id, kind, to_id)?;
    let mut edges = from.edges.iter();
    let Some(at) = edges.position(|edge| edge.kind == kind && edge.to == to.id) else {
        return refuse(
            REFUSAL_NOT_FOUND,
            format!(
                "{} does not {kind} {}{}",
                from.id,
                to.id,
                edge_inventory(from)
            ),
        );
    };
    let mut next = from.clone();
    next.edges.remove(at);
    Ok(next)
}

fn link_ends<'a>(
    seeds: &'a [Arc<Seed>],
    from_id: &str,
    kind: &str,
    to_id: &str,
) -> Refusable<(&'a Seed, &'a Seed)> {
    let planted = |id: &str| match find(seeds, id) {
        Some(seed) => Ok(seed),
        None => refuse_unplanted(id),
    };
    let (from, to) = (planted(from_id)?, planted(to_id)?);
    if from.id == to.id {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!("{} cannot {kind} itself", from.id),
        );
    }
    Ok((from, to))
}

pub(super) fn refuse_unplanted<T>(id: &str) -> Refusable<T> {
    refuse(
        REFUSAL_NOT_FOUND,
        format!("no seed {id} is planted here; `{{attn seed ls}}` lists the garden"),
    )
}

fn edge_inventory(seed: &Seed) -> String {
    if seed.edges.is_empty() {
        return "; it has no edges at all".into();
    }
    let edges = seed.edges.iter();
    let edges: Vec<String> = edges
        .map(|edge| format!("{} {}", edge.kind, edge.to))
        .collect();
    format!("; it is linked {}", edges.join(", "))
}

fn refuse_cycle<T>(from: &str, kind: &str, to: &str, path: &[&str]) -> Refusable<T> {
    let chain = [&[to], path].concat().join(" → ");
    let next = path[0];
    let text = match kind {
        EDGE_PART_OF => format!(
            "{to} is already inside {from} ({chain}), so making {from} part of {to} would put the plot inside itself.\nUnlink an edge in that chain first: {{attn seed unlink {to} part-of {next}}}"
        ),
        _ => format!(
            "{to} already blocks {from} ({chain}), so {from} blocking {to} would deadlock them — neither would ever be ready.\nUnlink an edge in that chain first: {{attn seed unlink {to} blocks {next}}}"
        ),
    };
    refuse(REFUSAL_WRONG_STATE, text)
}

/// The seeds on the first way found from the start to the target, without the start.
fn reaches<'a>(
    seeds: &'a [Arc<Seed>],
    start: &'a str,
    kind: &str,
    target: &str,
) -> Option<Vec<&'a str>> {
    let index = by_id(seeds);
    let edges = |id: &str| index.get(id).map_or(&[][..], |seed| &seed.edges).iter();
    let mut visited = HashSet::from([start]);
    let mut way = vec![(start, edges(start))];
    while let Some((_, untried)) = way.last_mut() {
        let Some(edge) = untried.next() else {
            way.pop();
            continue;
        };
        if edge.kind != kind {
            continue;
        }
        if edge.to == target {
            let passed = way.iter().skip(1).map(|(id, _)| *id);
            return Some(passed.chain([&edge.to[..]]).collect());
        }
        if visited.insert(&edge.to) {
            way.push((&edge.to, edges(&edge.to)));
        }
    }
    None
}

pub fn ready(seeds: &[Arc<Seed>], claim_holds: impl Fn(&Seed) -> bool) -> Seeds {
    let graph = Readiness::of(seeds);
    let ready = seeds
        .iter()
        .filter(|seed| graph.open(seed) && !claim_holds(seed));
    ready.cloned().collect()
}

/// The seeds that became ready because this one closed.
pub fn unblocks(seeds: &[Arc<Seed>], closed_id: &str) -> Seeds {
    let Some(done) = find(seeds, closed_id).filter(|seed| closed(&seed.status)) else {
        return Seeds::new();
    };
    let blocks = done.edges.iter().filter(|edge| edge.kind == EDGE_BLOCKS);
    let freed: HashSet<&str> = blocks.map(|edge| &edge.to[..]).collect();
    let graph = Readiness::of(seeds);
    let ready = seeds
        .iter()
        .filter(|seed| freed.contains(&seed.id[..]) && graph.open(seed));
    ready.cloned().collect()
}

struct Readiness<'a> {
    index: HashMap<&'a str, &'a Arc<Seed>>,
    blocked: HashSet<&'a str>,
    parents: HashSet<&'a str>,
}

impl<'a> Readiness<'a> {
    fn of(seeds: &'a [Arc<Seed>]) -> Readiness<'a> {
        Readiness {
            index: by_id(seeds),
            blocked: blocked_ids(seeds),
            parents: seeds.iter().filter_map(|seed| parent_of(seed)).collect(),
        }
    }

    fn open(&self, seed: &Seed) -> bool {
        !closed(&seed.status)
            && seed.status != STATUS_PARKED
            && !self.parents.contains(&seed.id[..])
            && !self.blocked.contains(&seed.id[..])
            && !seed.gate
            && !self.under_template(seed)
    }

    fn under_template(&self, seed: &Seed) -> bool {
        let mut seed = seed;
        let mut seen = HashSet::new();
        loop {
            if seed.template {
                return true;
            }
            let parent = parent_of(seed).filter(|parent| seen.insert(*parent));
            match parent.and_then(|parent| self.index.get(parent)) {
                Some(parent) => seed = parent,
                None => return false,
            }
        }
    }
}

pub fn blockers(seeds: &[Arc<Seed>], id: &str) -> Vec<String> {
    let open = seeds.iter().filter(|seed| !closed(&seed.status));
    let blocking = open.flat_map(|seed| {
        let edges = seed.edges.iter();
        let blocks = edges.filter(|edge| edge.kind == EDGE_BLOCKS && edge.to == id);
        blocks.map(|_| seed.id.clone())
    });
    blocking.collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub label: String,
    pub seed: String,
}

fn inbound_label(kind: &str) -> String {
    match kind {
        EDGE_BLOCKS => "blocked-by".into(),
        EDGE_PART_OF => "has-part".into(),
        EDGE_DISCOVERED_FROM => "discovered".into(),
        kind => format!("inbound {kind}"),
    }
}

pub fn relations(seeds: &[Arc<Seed>], id: &str) -> Vec<Relation> {
    let outbound = find(seeds, id).into_iter().flat_map(|seed| &seed.edges);
    let outbound = outbound.map(|edge| Relation {
        label: edge.kind.clone(),
        seed: edge.to.clone(),
    });
    let others = seeds.iter().filter(|seed| seed.id != id);
    let inbound = others.flat_map(|seed| {
        let edges = seed.edges.iter().filter(|edge| edge.to == id);
        edges.map(|edge| Relation {
            label: inbound_label(&edge.kind),
            seed: seed.id.clone(),
        })
    });
    outbound.chain(inbound).collect()
}

/// The plots above the selected seeds.
pub fn plot_headers(seeds: &[Arc<Seed>], selected: &HashSet<String>) -> Seeds {
    let index = by_id(seeds);
    let mut headers = HashSet::new();
    for id in selected {
        let mut seed = index.get(&id[..]);
        while let Some(parent) = seed.and_then(|seed| index.get(parent_of(seed)?)) {
            if !headers.insert(&parent.id[..]) {
                break;
            }
            seed = Some(parent);
        }
    }
    let above = seeds.iter().filter(|seed| headers.contains(&seed.id[..]));
    above.cloned().collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeNode {
    pub id: String,
    pub parent: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub index: usize,
    pub depth: usize,
}

/// The nodes in the order of an outline. Those that only reach each other come after the rest.
pub fn tree(nodes: &[TreeNode]) -> Vec<TreeRow> {
    let named = nodes.iter().enumerate();
    let index: HashMap<&str, usize> = named.map(|(at, node)| (&node.id[..], at)).collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for (at, node) in nodes.iter().enumerate() {
        let parent = index
            .get(&node.parent[..])
            .filter(|_| !node.parent.is_empty());
        match parent {
            Some(parent) => children[*parent].push(at),
            None => roots.push(at),
        }
    }
    let mut rows = Vec::with_capacity(nodes.len());
    let mut placed = vec![false; nodes.len()];
    for root in roots.into_iter().chain(0..nodes.len()) {
        let mut next = vec![(root, 0)];
        while let Some((at, depth)) = next.pop() {
            if std::mem::replace(&mut placed[at], true) {
                continue;
            }
            rows.push(TreeRow { index: at, depth });
            next.extend(children[at].iter().rev().map(|child| (*child, depth + 1)));
        }
    }
    rows
}

pub fn parent_of(seed: &Seed) -> Option<&str> {
    let mut edges = seed.edges.iter();
    let plot = edges.find(|edge| edge.kind == EDGE_PART_OF);
    plot.map(|edge| &edge.to[..])
}

pub(super) fn blocked_ids(seeds: &[Arc<Seed>]) -> HashSet<&str> {
    let open = seeds.iter().filter(|seed| !closed(&seed.status));
    let edges = open.flat_map(|seed| &seed.edges);
    let blocks = edges.filter(|edge| edge.kind == EDGE_BLOCKS);
    blocks.map(|edge| &edge.to[..]).collect()
}

pub(super) fn by_id(seeds: &[Arc<Seed>]) -> HashMap<&str, &Arc<Seed>> {
    seeds.iter().map(|seed| (&seed.id[..], seed)).collect()
}

fn find<'a>(seeds: &'a [Arc<Seed>], id: &str) -> Option<&'a Seed> {
    let mut seeds = seeds.iter();
    seeds.find(|seed| seed.id == id).map(|seed| &**seed)
}
