//! What waits in the queue as a tree: each agent under the one that started it, with the agents
//! above it that wait for nothing on thin lines.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use attn_client::Facts;
use attn_ui::system::{ListRow, TreeLines};

use super::model::AgentState;
use super::queue::{self, Place};
use crate::desktop::agent_card::{Link, name_of};
use crate::desktop::role_icon::Mark;

/// Beside an agent's name in the sidebar: the first word of the name, which a row keeps, and its
/// age and its role's mark after it.
const NAME_AND_ENDS: f32 = 46.0 + 54.0;

/// One row of the tree.
pub(crate) struct Branch<'b, 'a> {
    pub member: Member<'b, 'a>,
    /// How deep the row stands, from 0.
    pub level: usize,
    /// How deep the row draws: a deeper one stands under the last level whose names still fit.
    pub depth: usize,
    pub lines: TreeLines,
    /// Who started the first agent of a branch, for one that attn pins above the list instead.
    pub from: Option<String>,
    /// The agents that wait below the row.
    pub below: Vec<&'a str>,
}

pub(crate) enum Member<'b, 'a> {
    Waits(Place<'b, 'a>),
    Rests(Resting<'a>),
}

/// A thin line for agents that wait for nothing and have one below them that does. A run is such
/// an agent and each next one while it is the only one below and rests too.
pub(crate) struct Resting<'a> {
    /// The agent the line names: the last of a closed run, or its own in an open one.
    pub agent: Link<'a>,
    /// Every agent of the run, the first one first.
    pub run: Rc<[&'a str]>,
    pub open: bool,
}

impl Resting<'_> {
    /// How many further agents the line stands for.
    pub(crate) fn more(&self) -> usize {
        match self.open {
            true => 0,
            false => self.run.len() - 1,
        }
    }

    /// The name of a run of several, which opens and closes: its first agent.
    pub(crate) fn opens(&self) -> Option<&str> {
        (self.run.len() > 1).then(|| self.run[0])
    }

    /// What the line says at its end.
    pub(crate) fn said(&self, facts: &Facts, now_ms: i64) -> String {
        match self.more() {
            0 => state_said(self.agent, facts, now_ms).to_owned(),
            more => format!("+{more}"),
        }
    }
}

pub(crate) fn state_said(link: Link<'_>, facts: &Facts, now_ms: i64) -> &'static str {
    match link {
        Link::Closed(..) => "closed",
        Link::Dormant(..) => "waiting",
        Link::Live(session) if crate::outpost::offline(session, facts) => "unreachable",
        Link::Live(session) if queue::is_snoozed(session.turn_snoozed_until.as_deref(), now_ms) => {
            "snoozed"
        }
        Link::Live(session) => match super::bots::shown_state(facts, session) {
            AgentState::WaitingInput => "waiting",
            AgentState::PendingApproval => "needs approval",
            state => state.spoken(),
        },
    }
}

fn pinned(link: Link<'_>) -> bool {
    match link {
        Link::Live(session) => {
            session.chief_of_staff == Some(true)
                || (session.crew_member.as_deref()).is_some_and(|member| !member.is_empty())
        }
        Link::Dormant(..) | Link::Closed(..) => false,
    }
}

#[derive(Default)]
struct Grown<'a> {
    roots: Vec<&'a str>,
    children: HashMap<&'a str, Vec<&'a str>>,
    from: HashMap<&'a str, String>,
    below: HashMap<&'a str, Vec<&'a str>>,
    seen: HashSet<&'a str>,
}

impl<'a> Grown<'a> {
    fn grow(&mut self, agent: &'a str, links: &HashMap<&'a str, Link<'a>>, facts: &Facts) {
        let mut at = agent;
        let mut path = HashSet::new();
        loop {
            path.insert(at);
            let link = links.get(at).copied();
            let above = (link.and_then(Link::dispatcher_id))
                .filter(|_| !link.is_some_and(pinned))
                .and_then(|id| links.get(id).copied());
            let parent = above
                .filter(|above| !pinned(*above))
                .map(Link::id)
                .filter(|id| !path.contains(id));
            if self.seen.insert(at) {
                match parent {
                    Some(parent) => self.children.entry(parent).or_default().push(at),
                    None => self.roots.push(at),
                }
                if let (None, Some(above)) = (parent, above.filter(|above| pinned(*above))) {
                    let named = link.and_then(Link::dispatcher).map(|by| by.name.trim());
                    let named = named.filter(|name| !name.is_empty()).map(str::to_owned);
                    (self.from).insert(at, named.unwrap_or_else(|| name_of(above, facts)));
                }
            }
            let Some(parent) = parent else { return };
            self.below.entry(parent).or_default().push(agent);
            at = parent;
        }
    }

    /// The rows of the tree and the level of each: an agent that `waits`, or a run of those that
    /// do not.
    fn rows(&self, waits: impl Fn(&str) -> bool) -> Vec<(Rc<[&'a str]>, usize)> {
        let children = |id: &str| self.children.get(id).map_or(&[][..], Vec::as_slice);
        let mut pending: Vec<(&str, usize)> = self.roots.iter().rev().map(|id| (*id, 0)).collect();
        let mut rows = Vec::new();
        while let Some((id, level)) = pending.pop() {
            let mut run = vec![id];
            let mut last = id;
            while let [only] = children(last)
                && !waits(last)
                && !waits(only)
            {
                run.push(only);
                last = only;
            }
            rows.push((run.into(), level));
            let below = children(last).iter().rev();
            pending.extend(below.map(|child| (*child, level + 1)));
        }
        rows
    }
}

/// The profile's agents that a chain can name, by id.
pub(crate) fn links(facts: &Facts) -> HashMap<&str, Link<'_>> {
    let mine = |link: &Link<'_>| match link {
        Link::Live(session) => session.profile_id.as_str() == facts.profiles.selected,
        Link::Dormant(..) | Link::Closed(..) => true,
    };
    (crate::desktop::chain::links(facts).into_iter())
        .filter(mine)
        .map(|link| (link.id(), link))
        .collect()
}

/// The chain of the agent `id`, from the first agent attn knows of to `id`'s own.
pub(crate) fn chain<'a>(id: &str, links: &HashMap<&'a str, Link<'a>>) -> Vec<Link<'a>> {
    let mut chain: Vec<Link<'a>> = Vec::new();
    let mut next = links.get(id).copied();
    while let Some(link) = next.filter(|link| chain.iter().all(|below| below.id() != link.id())) {
        chain.push(link);
        next = link.dispatcher_id().and_then(|id| links.get(id).copied());
    }
    chain.reverse();
    chain
}

/// How deep a row of the sidebar draws and still shows its agent's name.
pub(crate) fn levels() -> usize {
    ListRow::levels_within(super::width::MIN, NAME_AND_ENDS)
}

/// `places` as a tree. Branches, and the agents under one agent, stand in the order of `places`. A
/// run whose first agent is in `opened` has a line for each of its agents.
pub(crate) fn tree<'b, 'a>(
    places: &[Place<'b, 'a>],
    opened: &BTreeSet<String>,
    facts: &'a Facts,
) -> Vec<Branch<'b, 'a>> {
    let links: HashMap<&str, Link<'a>> = links(facts);
    let mut grown = Grown::default();
    let mut waits: HashMap<&str, Place<'b, 'a>> = HashMap::new();
    for place in places {
        match place {
            Place::Agent(row) => {
                let id = row.session.id.as_str();
                waits.insert(id, *place);
                grown.grow(id, &links, facts);
            }
            Place::Ask(ask) => {
                waits.insert(ask.id.as_str(), *place);
                grown.roots.push(ask.id.as_str());
            }
        }
    }
    let rows = grown.rows(|id| waits.contains_key(id));
    let fits = levels();
    let depths: Vec<usize> = rows.iter().map(|(_, level)| (*level).min(fits)).collect();
    let mut branches = Vec::new();
    for (i, (run, level)) in rows.iter().enumerate() {
        let open = run.len() > 1 && opened.contains(run[0]);
        let shown = match open {
            true => &run[..],
            false => &run[run.len() - 1..],
        };
        for (at, id) in shown.iter().enumerate() {
            let member = match (waits.get(id), links.get(id)) {
                (Some(place), _) => Member::Waits(*place),
                (None, Some(agent)) => Member::Rests(Resting {
                    agent: *agent,
                    run: run.clone(),
                    open,
                }),
                (None, None) => continue,
            };
            branches.push(Branch {
                member,
                level: *level,
                depth: depths[i],
                lines: TreeLines::among(&depths, i).in_run(at, shown.len()),
                from: grown.from.get(id).cloned(),
                below: grown.below.get(id).cloned().unwrap_or_default(),
            });
        }
    }
    branches
}

/// The mark, or an agent's own icon for one with no role.
pub(crate) fn mark_or_agent(mark: Option<&Mark>) -> attn_ui::Glyph {
    mark.map_or_else(|| (&attn_ui::icon::AGENT).into(), Mark::glyph)
}
