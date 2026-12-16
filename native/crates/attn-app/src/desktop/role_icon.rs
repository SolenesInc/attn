use attn_protocol::SessionDelegationRole;
use attn_term::Sprite;
use attn_ui::Glyph;
use rune::Icon;

macro_rules! stroked {
    ($name:literal, $body:literal) => {
        Icon {
            name: $name,
            view: 16.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        }
    };
}

static CHAIN: Icon = stroked!(
    "role-chain",
    r#"<circle cx="4" cy="3" r="2"/><circle cx="4" cy="13" r="2"/><circle cx="12" cy="3" r="2"/><path d="M4 5v6m0-3h4a4 4 0 0 0 4-4"/>"#
);
static ICONS: [(&str, Icon); 9] = [
    (
        "search",
        stroked!(
            "role-search",
            r#"<circle cx="7" cy="7" r="4"/><path d="m10 10 4 4"/>"#
        ),
    ),
    (
        "diamond",
        stroked!("role-diamond", r#"<path d="m8 1 7 7-7 7-7-7Z"/>"#),
    ),
    (
        "code",
        stroked!(
            "role-code",
            r#"<path d="m5 4-4 4 4 4m6-8 4 4-4 4M9 2 7 14"/>"#
        ),
    ),
    (
        "arrow",
        stroked!("role-arrow", r#"<path d="M3 13 13 3M4 3h9v9"/>"#),
    ),
    (
        "list",
        stroked!(
            "role-list",
            r#"<path d="M6 4h8M6 8h8M6 12h8M2 4h1M2 8h1M2 12h1"/>"#
        ),
    ),
    (
        "bug",
        stroked!(
            "role-bug",
            r#"<rect x="4" y="5" width="8" height="9" rx="4"/><path d="m5 2 2 3m4-3-2 3M1 7h3m8 0h3M1 11h3m8 0h3M8 6v7"/>"#
        ),
    ),
    (
        "spark",
        stroked!(
            "role-spark",
            r#"<path d="m8 1 2 5 5 2-5 2-2 5-2-5-5-2 5-2Z"/>"#
        ),
    ),
    (
        "circle",
        stroked!("role-circle", r#"<circle cx="8" cy="8" r="6"/>"#),
    ),
    (
        "layers",
        stroked!(
            "role-layers",
            r#"<path d="M8 2 14 5 8 8 2 5Z M2 8l6 3 6-3M2 11l6 3 6-3"/>"#
        ),
    ),
];

/// The side a member's drawing is rasterized at: `IconSize::Large`, the largest mark drawn; the
/// smaller marks draw from its mips.
const DRAWING_SIDE: f32 = 18.0;

/// A crew member's own mark as the roster holds it: its drawing, else its icon or emoji; neither
/// leaves it the crew sun.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct MemberIcon {
    pub(crate) icon: Option<String>,
    pub(crate) svg: Option<std::sync::Arc<str>>,
}

impl MemberIcon {
    pub(crate) fn of(member: &attn_protocol::CrewMember) -> MemberIcon {
        let given = |v: &Option<String>| v.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
        MemberIcon {
            icon: given(&member.icon),
            svg: given(&member.icon_svg).map(Into::into),
        }
    }

    /// Whether the member shows the crew sun.
    pub(crate) fn is_default(&self) -> bool {
        self.icon.is_none() && self.svg.is_none()
    }

    /// The member's mark: its drawing once the window decodes pictures, else its icon, emoji or
    /// the crew sun.
    pub(crate) fn glyph(&self, pictures: &crate::markdown::images::Pictures) -> Glyph {
        self.svg
            .as_deref()
            .and_then(|svg| pictures.of_svg(svg, DRAWING_SIDE))
            .map_or_else(
                || Mark::of_member(self.icon.as_deref()).glyph(),
                Glyph::Picture,
            )
    }
}

/// The names of the icons a role or crew member can carry, in the order a picker offers them.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    ICONS.iter().map(|(name, _)| *name)
}

/// How a role or crew member draws: the chain's mark for a session without a role, the crew sun
/// for a member with no icon of its own, a named icon, the first letter of a role's name when
/// attn has no icon by that name, or a member's emoji.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mark {
    Chain,
    Crew,
    Icon(&'static str),
    Letter(String),
    Emoji(String),
}

impl Mark {
    /// A crew member's mark from the icon it was given, the crew sun when it has none.
    pub(crate) fn of_member(icon: Option<&str>) -> Mark {
        match icon.map(str::trim).filter(|i| !i.is_empty()) {
            None => Mark::Crew,
            Some(icon) => match ICONS.iter().find(|(name, _)| *name == icon) {
                Some((name, _)) => Mark::Icon(name),
                None => Mark::Emoji(icon.to_owned()),
            },
        }
    }

    pub(crate) fn of(role: Option<&SessionDelegationRole>) -> Mark {
        let Some(role) = role else { return Mark::Chain };
        let named = role.icon.as_deref().filter(|i| !i.is_empty()).or_else(|| {
            Some(match role.builtin.as_deref()? {
                "pathfinder" => "search",
                "builder" => "code",
                "reviewer" => "list",
                "orchestrator" => "spark",
                "prototyper" => "layers",
                _ => return None,
            })
        });
        match named.and_then(|n| ICONS.iter().find(|(name, _)| *name == n)) {
            Some((name, _)) => Mark::Icon(name),
            None => Mark::Letter(
                role.name
                    .trim()
                    .chars()
                    .next()
                    .map_or("○".into(), |c| c.to_uppercase().collect()),
            ),
        }
    }

    /// The icon the mark draws, or the text it draws when it has none.
    fn face(&self) -> Result<&'static Icon, &str> {
        match self {
            Mark::Chain => Ok(&CHAIN),
            Mark::Crew => Ok(&attn_ui::icon::CREW_SUN),
            Mark::Icon(name) => Ok(&ICONS
                .iter()
                .find(|(n, _)| n == name)
                .expect("a known icon")
                .1),
            Mark::Letter(letter) | Mark::Emoji(letter) => Err(letter),
        }
    }

    pub(crate) fn glyph(&self) -> Glyph {
        match self.face() {
            Ok(icon) => Glyph::Icon(icon),
            Err(letter) => Glyph::Text(letter.to_owned()),
        }
    }

    pub(crate) fn sprite(&self) -> Sprite {
        match self.face() {
            Ok(icon) => Sprite::Icon(icon),
            Err(letter) => Sprite::Letter(letter.chars().next().unwrap_or('○')),
        }
    }
}
