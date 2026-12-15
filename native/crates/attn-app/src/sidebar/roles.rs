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

/// The sections the user folded, kept across restarts in the app's own preferences.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Folded(u8);

impl Folded {
    pub fn read() -> Folded {
        let stored = crate::frame::pref_string(FOLDED_PREF).unwrap_or_default();
        Folded(
            Section::ALL
                .iter()
                .enumerate()
                .filter(|(_, section)| stored.split(',').any(|key| key == section.key()))
                .fold(0, |bits, (at, _)| bits | 1 << at),
        )
    }

    pub fn has(self, section: Section) -> bool {
        self.0 & bit(section) != 0
    }

    pub fn toggle(section: Section) {
        let folded = Folded(Folded::read().0 ^ bit(section));
        let kept: Vec<&str> = Section::ALL
            .into_iter()
            .filter(|s| folded.has(*s))
            .map(Section::key)
            .collect();
        crate::frame::set_pref_string(FOLDED_PREF, &kept.join(","));
    }
}

/// The section the user narrowed the whole queue sidebar to, kept across restarts in the app's own
/// preferences.
pub fn chosen() -> Option<Section> {
    let stored = crate::frame::pref_string(CHOSEN_PREF)?;
    Section::ALL.into_iter().find(|s| s.key() == stored)
}

/// Narrows the queue sidebar to `section`, or back to every agent when `section` is already the
/// one chosen or is `None`.
pub fn choose(section: Option<Section>) {
    let next = section.filter(|s| chosen() != Some(*s));
    crate::frame::set_pref_string(CHOSEN_PREF, next.map_or("", Section::key));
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
