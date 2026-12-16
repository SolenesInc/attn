use attn_client::Facts;
use attn_protocol::Session;

pub(crate) const SETTING: &str = "delegation.routing";
const FEATURE: &str = "delegation_routing_enabled";
const RESOLVER: &str = "repository_resolver_enabled";
pub(crate) const HERE: &str = "here";
const AUTO: &str = "auto";
const HOME: &str = "home";

pub(crate) fn shown(facts: &Facts) -> bool {
    crate::setting::on(&facts.settings, FEATURE)
        && crate::setting::on(&facts.settings, RESOLVER)
        && !facts.outposts.is_empty()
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

fn home_name(facts: &Facts) -> String {
    Some(facts.home_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| HOME.to_owned())
}

fn groups(facts: &Facts) -> Vec<(String, Vec<String>)> {
    let machines = std::iter::once((home_name(facts), &facts.home_groups)).chain(
        facts
            .outposts
            .iter()
            .filter_map(|o| o.groups.as_ref().map(|g| (o.name.clone(), g))),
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
    let mut choices = vec![
        Choice {
            routing: HERE.to_owned(),
            detail: "the caller's machine".to_owned(),
            aliases: Vec::new(),
        },
        Choice {
            routing: AUTO.to_owned(),
            detail: "every machine".to_owned(),
            aliases: Vec::new(),
        },
        Choice {
            routing: home_name(facts),
            detail: "machine · the home".to_owned(),
            aliases: vec![HOME.to_owned()],
        },
    ];
    choices.extend(facts.outposts.iter().map(|o| {
        Choice {
            routing: o.name.clone(),
            detail: if o.reach == "reachable" {
                "machine"
            } else {
                "unreachable"
            }
            .to_owned(),
            aliases: vec![o.id.clone()],
        }
    }));
    choices.extend(groups(facts).into_iter().map(|(group, members)| Choice {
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

pub(crate) fn global(facts: &Facts) -> String {
    facts
        .settings
        .get(SETTING)
        .map(|r| r.trim())
        .filter(|r| !r.is_empty())
        .unwrap_or(HERE)
        .to_owned()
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
        .as_deref()
        .and_then(|id| facts.sessions.iter().find(|s| s.id == id))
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

fn agent_name(id: &str, session: &Session, facts: &Facts) -> String {
    if let Some(live) = facts.sessions.iter().find(|s| s.id == id) {
        return display_name(live, facts);
    }
    session
        .closed_dispatchers
        .iter()
        .flatten()
        .find(|c| c.entry.id == id)
        .map(|c| c.entry.label.clone())
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| "an agent above it".to_owned())
}

pub(crate) fn elsewhere(facts: &Facts) -> Vec<(String, String)> {
    let global = global(facts);
    let mut routed: Vec<(String, String)> = facts
        .sessions
        .iter()
        .filter_map(|s| {
            let to = s.delegates_to.as_ref().filter(|to| to.set_on == s.id)?;
            let routing = named(facts, &to.routing);
            (!same(&routing, &named(facts, &global))).then(|| (display_name(s, facts), routing))
        })
        .collect();
    routed.sort();
    routed
}
