use std::collections::BTreeMap;

use attn_protocol::Session;

use super::{actions, queue};
use crate::State;

const FOLDED_PREF: &str = "sidebar.folded_roles";
const CHOSEN_PREF: &str = "sidebar.role_filter";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Crew,
    Orchestrators,
    Builders,
    Pathfinders,
    Prototypers,
    OtherRoles,
    Sessions,
}

impl Section {
    pub const ALL: [Section; 7] = [
        Section::Crew,
        Section::Orchestrators,
        Section::Builders,
        Section::Pathfinders,
        Section::Prototypers,
        Section::OtherRoles,
        Section::Sessions,
    ];

    pub fn of(session: &Session) -> Section {
        let crew = session
            .crew_member
            .as_deref()
            .is_some_and(|m| !m.is_empty());
        if crew || session.chief_of_staff == Some(true) {
            return Section::Crew;
        }
        match session.delegation_role.as_ref() {
            None => Section::Sessions,
            Some(role) => match role.builtin.as_ref() {
                Some(attn_protocol::BuiltinDelegationRole::Orchestrator) => Section::Orchestrators,
                Some(attn_protocol::BuiltinDelegationRole::Builder) => Section::Builders,
                Some(attn_protocol::BuiltinDelegationRole::Pathfinder) => Section::Pathfinders,
                Some(attn_protocol::BuiltinDelegationRole::Prototyper) => Section::Prototypers,
                _ => Section::OtherRoles,
            },
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Section::Crew => "Crew",
            Section::Orchestrators => "Orchestrators",
            Section::Builders => "Builders",
            Section::Pathfinders => "Pathfinders",
            Section::Prototypers => "Prototypers",
            Section::OtherRoles => "Other roles",
            Section::Sessions => "Sessions",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Section::Crew => "crew",
            Section::Orchestrators => "orchestrators",
            Section::Builders => "builders",
            Section::Pathfinders => "pathfinders",
            Section::Prototypers => "prototypers",
            Section::OtherRoles => "other-roles",
            Section::Sessions => "sessions",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sections(u8);

impl Sections {
    fn parse(stored: &str) -> Sections {
        Sections(
            Section::ALL
                .iter()
                .enumerate()
                .filter(|(_, section)| stored.split(',').any(|key| key == section.key()))
                .fold(0, |bits, (at, _)| bits | 1 << at),
        )
    }

    fn encode(self) -> String {
        let kept: Vec<&str> = Section::ALL
            .into_iter()
            .filter(|s| self.has(*s))
            .map(Section::key)
            .collect();
        kept.join(",")
    }

    fn read(pref: &str) -> Sections {
        let stored = crate::frame::pref_string(pref).unwrap_or_default();
        Sections::parse(&stored)
    }

    fn keep(self, pref: &str) {
        crate::frame::set_pref_string(pref, &self.encode());
    }

    pub fn from_iter(sections: impl IntoIterator<Item = Section>) -> Sections {
        Sections(sections.into_iter().fold(0, |bits, s| bits | bit(s)))
    }

    pub fn has(self, section: Section) -> bool {
        self.0 & bit(section) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn toggled(self, section: Section) -> Sections {
        Sections(self.0 ^ bit(section))
    }

    /// Keeps only the sections in `present`, collapsing to All (empty) when only one section is
    /// present or when every present section is chosen.
    pub fn normalized(self, present: Sections) -> Sections {
        if present.0.count_ones() <= 1 {
            return Sections::default();
        }
        let kept = Sections(self.0 & present.0);
        if kept == present {
            Sections::default()
        } else {
            kept
        }
    }
}

pub fn folded() -> Sections {
    Sections::read(FOLDED_PREF)
}

pub fn toggle_folded(section: Section) {
    folded().toggled(section).keep(FOLDED_PREF);
}

enum StoredFilter {
    Empty,
    PerProfile(BTreeMap<String, String>),
    Legacy(Sections),
}

fn read_filter() -> StoredFilter {
    let stored = crate::frame::pref_string(CHOSEN_PREF).unwrap_or_default();
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return StoredFilter::Empty;
    }
    if let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(trimmed) {
        return StoredFilter::PerProfile(map);
    }
    StoredFilter::Legacy(Sections::parse(trimmed))
}

/// The sections the user narrowed `profile`'s queue sidebar to; empty shows every agent. A plain
/// comma-separated preference saved by an older app still reads until updated.
pub fn chosen(profile: &str) -> Sections {
    match read_filter() {
        StoredFilter::Empty => Sections::default(),
        StoredFilter::PerProfile(map) => map
            .get(profile)
            .map(|s| Sections::parse(s))
            .unwrap_or_default(),
        StoredFilter::Legacy(sections) => sections,
    }
}

pub fn choose(profile: &str, sections: Sections) {
    let mut map = match read_filter() {
        StoredFilter::PerProfile(map) => map,
        StoredFilter::Empty | StoredFilter::Legacy(_) => BTreeMap::new(),
    };
    if sections.is_empty() {
        map.remove(profile);
    } else {
        map.insert(profile.to_owned(), sections.encode());
    }
    if map.is_empty() {
        crate::frame::set_pref_string(CHOSEN_PREF, "");
    } else if let Ok(json) = serde_json::to_string(&map) {
        crate::frame::set_pref_string(CHOSEN_PREF, &json);
    }
}

/// Prunes roles that are no longer present in the selected profile's queue so a closed role does
/// not resurrect later, and migrates a legacy global preference to the selected profile.
pub(crate) fn follow(state: &State) {
    if state.facts.connection != attn_client::Connection::Connected
        || state.facts.profiles.selected.is_empty()
        || !actions::queue_flow(state)
    {
        return;
    }
    let profile = &state.facts.profiles.selected;
    let stored = read_filter();
    let (legacy, current) = match &stored {
        StoredFilter::Empty => return,
        StoredFilter::PerProfile(map) => match map.get(profile) {
            Some(s) => (false, Sections::parse(s)),
            None => return,
        },
        StoredFilter::Legacy(sections) => (true, *sections),
    };
    let bands = queue::bands(&state.facts, state.window.now_ms);
    let present = Sections::from_iter(
        bands
            .turns
            .iter()
            .chain(&bands.settled)
            .chain(&bands.snoozed)
            .chain(&bands.crew)
            .map(|row| Section::of(row.session)),
    );
    let normalized = current.normalized(present);
    if legacy || normalized != current {
        choose(profile, normalized);
    }
}

fn bit(section: Section) -> u8 {
    1 << Section::ALL.iter().position(|s| *s == section).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use attn_protocol::SessionDelegationRole;

    fn session(role: Option<(Option<&str>, &str)>) -> Session {
        Session {
            delegation_role: role.map(|(builtin, name)| SessionDelegationRole {
                builtin: builtin.map(attn_protocol::BuiltinDelegationRole::from_wire),
                name: name.into(),
                icon: None,
            }),
            ..Session::default()
        }
    }

    #[test]
    fn an_agent_sorts_by_the_role_it_was_delegated_under() {
        for (role, section) in [
            (None, Section::Sessions),
            (
                Some((Some("orchestrator"), "Orchestrator")),
                Section::Orchestrators,
            ),
            (Some((Some("builder"), "Builder")), Section::Builders),
            (
                Some((Some("pathfinder"), "Pathfinder")),
                Section::Pathfinders,
            ),
            (
                Some((Some("prototyper"), "Prototyper")),
                Section::Prototypers,
            ),
            (Some((Some("reviewer"), "Reviewer")), Section::OtherRoles),
            (Some((None, "Gardener")), Section::OtherRoles),
        ] {
            assert_eq!(Section::of(&session(role)), section);
        }
    }

    #[test]
    fn crew_and_the_chief_sort_before_their_role() {
        let mut crew = session(Some((Some("builder"), "Builder")));
        crew.crew_member = Some("scout".into());
        assert_eq!(Section::of(&crew), Section::Crew);
        let mut chief = session(None);
        chief.chief_of_staff = Some(true);
        assert_eq!(Section::of(&chief), Section::Crew);
    }
}
