use attn_protocol::Session;

const FOLDED_PREF: &str = "sidebar.folded_roles";
const CHOSEN_PREF: &str = "sidebar.role_filter";

/// The sections the agent list sorts agents into, in the order it shows them.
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
            Some(role) => match role.builtin.as_deref() {
                Some("orchestrator") => Section::Orchestrators,
                Some("builder") => Section::Builders,
                Some("pathfinder") => Section::Pathfinders,
                Some("prototyper") => Section::Prototypers,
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

/// A set of sections kept across restarts in one of the app's own preferences, as their keys
/// joined by commas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sections(u8);

impl Sections {
    fn read(pref: &str) -> Sections {
        let stored = crate::frame::pref_string(pref).unwrap_or_default();
        Sections(
            Section::ALL
                .iter()
                .enumerate()
                .filter(|(_, section)| stored.split(',').any(|key| key == section.key()))
                .fold(0, |bits, (at, _)| bits | 1 << at),
        )
    }

    fn keep(self, pref: &str) {
        let kept: Vec<&str> = Section::ALL
            .into_iter()
            .filter(|s| self.has(*s))
            .map(Section::key)
            .collect();
        crate::frame::set_pref_string(pref, &kept.join(","));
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

    pub fn only(self, present: impl Fn(Section) -> bool) -> Sections {
        Sections(
            Section::ALL
                .into_iter()
                .filter(|s| self.has(*s) && present(*s))
                .fold(0, |bits, s| bits | bit(s)),
        )
    }
}

/// The sections the user folded.
pub fn folded() -> Sections {
    Sections::read(FOLDED_PREF)
}

pub fn toggle_folded(section: Section) {
    folded().toggled(section).keep(FOLDED_PREF);
}

/// The sections the user narrowed the whole queue sidebar to; empty shows every agent. The
/// preference once held a single key, which reads as a set of one.
pub fn chosen() -> Sections {
    Sections::read(CHOSEN_PREF)
}

pub fn choose(sections: Sections) {
    sections.keep(CHOSEN_PREF);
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
                builtin: builtin.map(str::to_owned),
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
