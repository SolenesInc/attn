//! The order of the agents and asks that wait for the user, and which of them comes after each.
//!
//! Agents that started one another are a branch. A branch stays together, and who came to one of its agents goes
//! through those that waited there then before anything else.

use std::collections::HashMap;
use std::time::SystemTime;

use attn_protocol::SessionID;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Place {
    Agent(SessionID),
    Ask(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub place: Place,
    pub branch: String,
    /// The open turn and the open asks that it waits with.
    pub with: Vec<String>,
    pub since: SystemTime,
    pub priority: bool,
    pub offline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub place: Place,
    /// Where in the order the place is that comes after this one.
    pub next: Option<usize>,
}

/// The first agent of the branch that an agent is in. `chain` is who started it, the nearest first, and a pinned agent
/// leaves each that it started a branch of its own.
pub fn branch_of(
    agent: &SessionID,
    chain: &[SessionID],
    pinned: impl Fn(&SessionID) -> bool,
) -> SessionID {
    if pinned(agent) {
        return agent.clone();
    }
    let above = chain.iter().take_while(|above| !pinned(above)).last();
    above.unwrap_or(agent).clone()
}

/// Those that waited in a branch when the user came to it.
#[derive(Debug, Clone)]
struct Visit {
    since: SystemTime,
    waited: HashMap<Place, Vec<String>>,
}

impl Visit {
    fn of(branch: &str, waiting: &[Waiting]) -> Option<Visit> {
        let members = || {
            waiting
                .iter()
                .filter(|one| one.branch == branch && !one.offline)
        };
        Some(Visit {
            since: members().map(|one| one.since).min()?,
            waited: members()
                .map(|one| (one.place.clone(), one.with.clone()))
                .collect(),
        })
    }

    fn holds(&self, one: &Waiting) -> bool {
        let waited = self.waited.get(&one.place);
        waited.is_some_and(|with| !one.offline && with.iter().any(|with| one.with.contains(with)))
    }

    fn leave_those_done(&mut self, waiting: &[Waiting]) {
        let held: Vec<Place> = waiting
            .iter()
            .filter(|one| self.holds(one))
            .map(|one| one.place.clone())
            .collect();
        self.waited.retain(|place, _| held.contains(place));
    }
}

/// The queue of one profile, from one look at it to the next.
#[derive(Debug, Default)]
pub struct QueueWalk {
    visit: Option<Visit>,
    seen: Option<Seen>,
}

#[derive(Debug)]
struct Seen {
    waiting: Vec<Waiting>,
    on_screen: Option<SessionID>,
}

impl QueueWalk {
    /// `on_screen` is the agent that the user looks at.
    pub fn order(
        &mut self,
        mut waiting: Vec<Waiting>,
        on_screen: Option<SessionID>,
    ) -> Vec<Placed> {
        waiting.sort_by(|a, b| {
            let key = |one: &Waiting| (one.offline, !one.priority, one.since);
            key(a).cmp(&key(b)).then_with(|| a.place.cmp(&b.place))
        });
        if let Some(visit) = &mut self.visit {
            visit.leave_those_done(&waiting);
        }
        self.visit.take_if(|visit| visit.waited.is_empty());
        if let Some(visit) = self.visit_begun(&waiting, on_screen.as_ref()) {
            self.visit = Some(visit);
        }
        let order = self.grouped(&waiting);
        let placed = order.iter().map(|one| Placed {
            place: one.place.clone(),
            next: self.after(one, &order),
        });
        let placed = placed.collect();
        self.seen = Some(Seen { waiting, on_screen });
        placed
    }

    fn visit_begun(&self, waiting: &[Waiting], on_screen: Option<&SessionID>) -> Option<Visit> {
        let seen = self.seen.as_ref()?;
        let here = Place::Agent(on_screen?.clone());
        let now = waiting.iter().find(|one| one.place == here);
        if seen.on_screen.as_ref() != on_screen {
            let now = now.filter(|one| !one.offline)?;
            let goes_on =
                (self.visit.as_ref()).is_some_and(|visit| now.priority || visit.holds(now));
            return (!goes_on).then(|| Visit::of(&now.branch, waiting))?;
        }
        if now.is_some() || self.visit.is_some() {
            return None;
        }
        let left = seen.waiting.iter().find(|one| one.place == here)?;
        let mut visit = Visit::of(&left.branch, &seen.waiting)?;
        visit.leave_those_done(waiting);
        (!visit.waited.is_empty()).then_some(visit)
    }

    fn visits(&self, one: &Waiting) -> bool {
        self.visit.as_ref().is_some_and(|visit| visit.holds(one))
    }

    /// Those with priority, then the branches by who waited in them first, then those out of reach.
    fn grouped<'a>(&self, waiting: &'a [Waiting]) -> Vec<&'a Waiting> {
        let apart = |one: &&Waiting| one.priority || one.offline;
        let mut groups: Vec<(SystemTime, bool, Vec<&Waiting>)> = Vec::new();
        for one in waiting.iter().filter(|one| !apart(one)) {
            let visited = self.visits(one);
            let group = groups.iter_mut().find(|(_, of_visit, members)| {
                *of_visit == visited && members[0].branch == one.branch
            });
            match (group, &self.visit) {
                (Some((_, _, members)), _) => members.push(one),
                (None, Some(visit)) if visited => groups.push((visit.since, true, vec![one])),
                (None, _) => groups.push((one.since, false, vec![one])),
            }
        }
        groups.sort_by_key(|(since, ..)| *since);
        let first = waiting.iter().filter(|one| one.priority && !one.offline);
        let branches = groups.into_iter().flat_map(|(_, _, members)| members);
        first
            .chain(branches)
            .chain(waiting.iter().filter(|one| one.offline))
            .collect()
    }

    fn after(&self, left: &Waiting, order: &[&Waiting]) -> Option<usize> {
        let goes_on = left.priority || self.visits(left);
        let first = |wanted: &dyn Fn(&Waiting) -> bool| {
            order
                .iter()
                .position(|one| one.place != left.place && !one.offline && wanted(one))
        };
        first(&|one| one.priority)
            .or_else(|| first(&|one| goes_on && self.visits(one)))
            .or_else(|| first(&|one| one.branch == left.branch && !self.visits(left)))
            .or_else(|| first(&|_| true))
    }
}
