//! What waits in the queue as a tree: each agent under the one that started it, with the agents
//! above it open in view.

use std::collections::{HashMap, HashSet};

use attn_client::Facts;
use attn_protocol::SessionDelegationRole;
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

#[derive(Clone, Copy)]
pub(crate) enum Member<'b, 'a> {
    Waits(Place<'b, 'a>),
    /// An agent that waits for nothing and has one below it that does.
    Above(Link<'a>),
}

/// An agent above those that wait, as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Above {
    pub id: String,
    pub name: String,
    pub said: String,
    pub mark: Option<Mark>,
}

impl Above {
    pub(crate) fn of(link: Link<'_>, from: Option<&str>, facts: &Facts, now_ms: i64) -> Above {
        let role = link.role();
        let said = [
            role.map(|role| role.name.clone()),
            Some(state_said(link, facts, now_ms).to_owned()),
            from.map(from_said),
        ];
        Above {
            id: link.id().to_owned(),
            name: name_of(link, facts),
            said: said.into_iter().flatten().collect::<Vec<_>>().join(" · "),
            mark: role.map(|role| Mark::of(Some(role))),
        }
    }
}

fn from_said(from: &str) -> String {
    format!("from {from}")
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

/// The line under a waiting agent's name: its role, and who started its branch.
pub(crate) fn role_said(role: Option<&SessionDelegationRole>, from: Option<&str>) -> String {
    let said = [role.map(|role| role.name.clone()), from.map(from_said)];
    said.into_iter().flatten().collect::<Vec<_>>().join(" · ")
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

    fn rows(&self) -> Vec<(&'a str, usize)> {
        let mut pending: Vec<(&str, usize)> = self.roots.iter().rev().map(|id| (*id, 0)).collect();
        let mut rows = Vec::new();
        while let Some((id, level)) = pending.pop() {
            rows.push((id, level));
            let children = self.children.get(id).into_iter().flatten().rev();
            pending.extend(children.map(|child| (*child, level + 1)));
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

/// `places` as a tree. Branches, and the agents under one agent, stand in the order of `places`.
pub(crate) fn tree<'b, 'a>(places: &[Place<'b, 'a>], facts: &'a Facts) -> Vec<Branch<'b, 'a>> {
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
    let rows = grown.rows();
    let fits = levels();
    let depths: Vec<usize> = rows.iter().map(|(_, level)| (*level).min(fits)).collect();
    (rows.iter().enumerate())
        .filter_map(|(i, (id, level))| {
            let member = match waits.get(id) {
                Some(place) => Member::Waits(*place),
                None => Member::Above(*links.get(id)?),
            };
            Some(Branch {
                member,
                level: *level,
                depth: depths[i],
                lines: TreeLines::among(&depths, i),
                from: grown.from.get(id).cloned(),
                below: grown.below.get(id).cloned().unwrap_or_default(),
            })
        })
        .collect()
}

/// The mark as a script names it, an agent's own icon for one with no role.
pub(crate) fn mark_named(mark: Option<&Mark>) -> (&'static str, String) {
    mark.map_or_else(|| ("icon", "agent".to_owned()), Mark::named)
}

/// The mark, or an agent's own icon for one with no role.
pub(crate) fn mark_or_agent(mark: Option<&Mark>) -> attn_ui::Glyph {
    mark.map_or_else(|| (&attn_ui::icon::AGENT).into(), Mark::glyph)
}
