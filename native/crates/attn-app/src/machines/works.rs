//! Which agents work together, and the ink each work has in the river.

use std::collections::{HashMap, HashSet};

use attn_client::Facts;

/// A river tells five works apart; the agents of any other are drawn alike.
pub(crate) const INKS: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) root: String,
    pub(crate) name: String,
}

/// A work that used fewer cores than this over the last hour gives its ink to one that used more:
/// on two machines an idle agent measured 0.008 at most, and one that builds 0.5 and more.
const QUIET: f32 = 0.05;

/// The agents that one agent delegated to, and those they delegated to in turn, are one work. The
/// works that used most take an ink each and keep it, so a color stays whose it was.
#[derive(Default)]
pub(crate) struct Works {
    inked: [Option<Work>; INKS],
    roots: HashMap<String, String>,
}

struct Chain<'a> {
    above: HashMap<&'a str, &'a str>,
    names: HashMap<&'a str, String>,
}

impl<'a> Chain<'a> {
    fn of(facts: &'a Facts) -> Chain<'a> {
        let mut chain = Chain {
            above: HashMap::new(),
            names: HashMap::new(),
        };
        for closed in (facts.sessions.iter()).flat_map(|s| s.closed_dispatchers.iter().flatten()) {
            let id = closed.entry.id.as_str();
            chain.names.insert(id, closed.entry.label.clone());
            if let Some(above) = closed
                .dispatcher_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
            {
                chain.above.insert(id, above);
            }
        }
        for session in facts.sessions.iter() {
            let name = crate::sidebar::model::display_name(session, &facts.harnesses);
            chain.names.insert(session.id.as_str(), name);
            if let Some(above) = session
                .dispatcher_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
            {
                chain.above.insert(session.id.as_str(), above);
            }
        }
        chain
    }

    fn root(&self, id: &'a str) -> &'a str {
        let mut passed = HashSet::from([id]);
        let mut at = id;
        while let Some(above) = self.above.get(at) {
            if !self.names.contains_key(above) || !passed.insert(above) {
                break;
            }
            at = above;
        }
        at
    }
}

impl Works {
    /// Reads the works from the home's agents, keeping what is known of each closed agent that
    /// `recorded` still names.
    pub(crate) fn follow(&mut self, facts: &Facts, recorded: &HashMap<&str, f32>) {
        let chain = Chain::of(facts);
        self.roots
            .retain(|id, _| recorded.contains_key(id.as_str()));
        for session in facts.sessions.iter() {
            let root = chain.root(session.id.as_str()).to_owned();
            self.roots.insert(session.id.as_str().to_owned(), root);
        }
        let mut agents: HashMap<&str, usize> = HashMap::new();
        let mut used: HashMap<&str, f32> = HashMap::new();
        for (id, root) in &self.roots {
            *agents.entry(root).or_default() += 1;
            if let Some(cores) = recorded.get(id.as_str()) {
                *used.entry(root).or_default() += cores;
            }
        }
        let inked_root = |root: &str| (self.inked.iter().flatten()).any(|work| work.root == root);
        let mut waiting: Vec<(f32, &str)> = (used.iter())
            .filter(|(root, _)| agents[*root] > 1 && !inked_root(root))
            .map(|(root, cores)| (*cores, *root))
            .collect();
        waiting.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
        let busy = waiting.iter().filter(|(cores, _)| *cores >= QUIET).count();
        for inked in &mut self.inked {
            inked.take_if(|work| !used.contains_key(work.root.as_str()));
            if let Some(work) = inked
                && let Some(name) = chain.names.get(work.root.as_str())
            {
                work.name.clone_from(name);
            }
        }
        let free = self.inked.iter().filter(|inked| inked.is_none()).count();
        let quiet = |work: &Work| used[work.root.as_str()] < QUIET;
        (self.inked.iter_mut())
            .filter(|inked| inked.as_ref().is_some_and(quiet))
            .take(busy.saturating_sub(free))
            .for_each(|inked| *inked = None);
        let mut waiting = waiting.into_iter().map(|(_, root)| Work {
            root: root.to_owned(),
            name: (chain.names.get(root).cloned()).unwrap_or_else(|| "A closed agent".to_owned()),
        });
        let given: Vec<Option<Work>> = (self.inked.iter())
            .map(|inked| inked.clone().or_else(|| waiting.next()))
            .collect();
        self.inked.clone_from_slice(&given);
    }

    fn ink_of(&self, root: &str) -> Option<usize> {
        self.inked
            .iter()
            .position(|work| work.as_ref().is_some_and(|work| work.root == root))
    }

    /// The first agent of the work that agent `session` is part of.
    pub(crate) fn root_of(&self, session: &str) -> Option<&str> {
        self.roots.get(session).map(String::as_str)
    }

    /// The ink of the work that agent `session` is part of, unless it is one of the others.
    pub(crate) fn of(&self, session: &str) -> Option<usize> {
        self.ink_of(self.root_of(session)?)
    }

    pub(crate) fn inked(&self) -> impl Iterator<Item = (usize, &Work)> {
        self.inked
            .iter()
            .enumerate()
            .filter_map(|(ink, work)| Some((ink, work.as_ref()?)))
    }
}
