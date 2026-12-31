use attn_client::Facts;
use attn_protocol::{OutpostInfo, Session};

pub(crate) const SETTING: &str = "delegation.routing";
pub(crate) const HERE: &str = "here";
pub(crate) const AUTO: &str = "auto";
const HOME: &str = "home";

pub(crate) fn shown(facts: &Facts) -> bool {
    !facts.outposts.is_empty()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Choice {
    pub(crate) routing: String,
    pub(crate) detail: String,
    aliases: Vec<String>,
}

impl Choice {
    fn names(&self, routing: &str) -> bool {
        let routing = routing.trim();
        self.routing.eq_ignore_ascii_case(routing)
            || self.aliases.iter().any(|a| a.eq_ignore_ascii_case(routing))
    }
}

pub(crate) fn home_name(facts: &Facts) -> String {
    Some(facts.home_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| HOME.to_owned())
}

/// The names that a routing can have: the home with its groups, and the outposts with theirs.
struct Known<'a> {
    home: String,
    home_groups: &'a [String],
    outposts: &'a [OutpostInfo],
}

fn known(facts: &Facts) -> Known<'_> {
    Known {
        home: home_name(facts),
        home_groups: &facts.home_groups,
        outposts: &facts.outposts,
    }
}

fn groups(known: &Known) -> Vec<(String, Vec<String>)> {
    let machines = std::iter::once((known.home.clone(), known.home_groups)).chain(
        known
            .outposts
            .iter()
            .filter_map(|o| Some((o.name.clone(), o.groups.as_deref()?))),
    );
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for (machine, named) in machines {
        for group in named.iter().map(|g| g.trim()).filter(|g| !g.is_empty()) {
            match groups
                .iter_mut()
                .find(|(g, _)| g.eq_ignore_ascii_case(group))
            {
                Some((_, members)) => members.push(machine.clone()),
                None => groups.push((group.to_owned(), vec![machine.clone()])),
            }
        }
    }
    groups.sort_by_key(|(g, _)| g.to_lowercase());
    groups
}

pub(crate) fn choices(facts: &Facts) -> Vec<Choice> {
    choices_among(&known(facts))
}

fn choices_among(known: &Known) -> Vec<Choice> {
    let mut choices = vec![
        Choice {
            routing: HERE.to_owned(),
            detail: "same machine as the agent".to_owned(),
            aliases: Vec::new(),
        },
        Choice {
            routing: AUTO.to_owned(),
            detail: "least busy machine".to_owned(),
            aliases: Vec::new(),
        },
        Choice {
            routing: known.home.clone(),
            detail: "machine · the home".to_owned(),
            aliases: vec![HOME.to_owned()],
        },
    ];
    choices.extend(known.outposts.iter().map(|o| {
        Choice {
            routing: o.name.clone(),
            detail: if o.reach == attn_protocol::OutpostReach::Reachable {
                "machine"
            } else {
                "unreachable"
            }
            .to_owned(),
            aliases: vec![o.id.clone()],
        }
    }));
    choices.extend(groups(known).into_iter().map(|(group, members)| Choice {
        routing: group,
        detail: format!("group · {}", members.join(", ")),
        aliases: Vec::new(),
    }));
    choices
}

pub(crate) fn choice_of<'a>(choices: &'a [Choice], routing: &str) -> Option<&'a Choice> {
    choices.iter().find(|c| c.names(routing))
}

pub(crate) fn named(facts: &Facts, routing: &str) -> String {
    choice_of(&choices(facts), routing).map_or_else(|| routing.to_owned(), |c| c.routing.clone())
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

pub(crate) fn stays(routing: &str, session: &Session, facts: &Facts) -> bool {
    let own = session.host.as_deref().filter(|h| !h.is_empty());
    same(routing, HERE) || same(routing, &named(facts, own.unwrap_or(HOME)))
}

pub(crate) fn global(facts: &Facts) -> String {
    facts
        .settings
        .get(SETTING)
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .unwrap_or(HERE)
        .to_owned()
}

/// The routings in force that name nothing once the outpost is removed. An agent on the outpost has none: it closes.
pub(crate) fn lost_without(facts: &Facts, outpost: &str) -> Vec<String> {
    let left = facts.outposts.iter().filter(|o| o.id != outpost);
    let left: Vec<OutpostInfo> = left.cloned().collect();
    let after = Known {
        outposts: &left,
        ..known(facts)
    };
    lost(facts, &after, |s| s.host.as_deref() != Some(outpost))
}

/// The routings in force that name nothing once the machine has only these groups. `outpost` is none for the home.
pub(crate) fn lost_by_groups(
    facts: &Facts,
    outpost: Option<&str>,
    groups: &[String],
) -> Vec<String> {
    let mut outposts = facts.outposts.to_vec();
    for changed in outposts
        .iter_mut()
        .filter(|o| Some(o.id.as_str()) == outpost)
    {
        changed.groups = Some(groups.to_vec());
    }
    let after = Known {
        home_groups: if outpost.is_none() {
            groups
        } else {
            &facts.home_groups
        },
        outposts: &outposts,
        ..known(facts)
    };
    lost(facts, &after, |_| true)
}

fn lost(facts: &Facts, after: &Known, stays: impl Fn(&Session) -> bool) -> Vec<String> {
    let global = global(facts);
    let agents = facts
        .sessions
        .iter()
        .filter(|s| s.agent != "shell" && stays(s));
    let agents = agents.filter_map(|s| Some(s.delegates_to.as_ref()?.routing.as_str()));
    let after = choices_among(after);
    let gone: Vec<&str> = agents
        .chain([global.as_str()])
        .filter(|routing| choice_of(&after, routing).is_none())
        .collect();
    let named = choices(facts).into_iter();
    named
        .filter(|choice| gone.iter().any(|routing| choice.names(routing)))
        .map(|choice| choice.routing)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    Own,
    Inherited(String),
    Global,
}

impl Source {
    pub(crate) fn said(&self) -> String {
        match self {
            Source::Own => "set on this agent".to_owned(),
            Source::Inherited(from) => format!("inherited from {from}"),
            Source::Global => "the global choice".to_owned(),
        }
    }
}

pub(crate) fn effective(session: &Session, facts: &Facts) -> (String, Source) {
    match &session.delegates_to {
        Some(to) if to.set_on == session.id => (named(facts, &to.routing), Source::Own),
        Some(to) => (
            named(facts, &to.routing),
            Source::Inherited(agent_name(&to.set_on, session, facts)),
        ),
        None => (named(facts, &global(facts)), Source::Global),
    }
}

pub(crate) fn without_own(session: &Session, facts: &Facts) -> (String, Source) {
    let own = session
        .delegates_to
        .as_ref()
        .is_some_and(|to| to.set_on == session.id);
    if !own {
        return effective(session, facts);
    }
    session
        .dispatcher_session_id
        .as_ref()
        .and_then(|id| facts.sessions.iter().find(|s| &s.id == id))
        .and_then(|above| {
            let to = above.delegates_to.as_ref()?;
            let from = agent_name(&to.set_on, above, facts);
            Some((named(facts, &to.routing), Source::Inherited(from)))
        })
        .unwrap_or_else(|| (named(facts, &global(facts)), Source::Global))
}

fn display_name(session: &Session, facts: &Facts) -> String {
    crate::sidebar::display_name(session, &facts.harnesses)
}

fn agent_name(id: &attn_protocol::SessionID, session: &Session, facts: &Facts) -> String {
    if let Some(live) = facts.sessions.iter().find(|s| &s.id == id) {
        return display_name(live, facts);
    }
    session
        .closed_dispatchers
        .iter()
        .flatten()
        .find(|c| &c.entry.id == id)
        .map(|c| c.entry.label.clone())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| "an agent above it".to_owned())
}
