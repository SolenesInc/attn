use attn_protocol::SessionDelegationRole;
use attn_term::Sprite;
use attn_ui::Glyph;
use attn_ui::icon::{ROLE_CHAIN, ROLES};
use rune::Icon;

/// The side a member's drawing is rasterized at: `IconSize::Large`, the largest mark drawn; the
/// smaller marks draw from its mips.
const DRAWING_SIDE: f32 = 18.0;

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

    pub(crate) fn is_default(&self) -> bool {
        self.icon.is_none() && self.svg.is_none()
    }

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

pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    ROLES.iter().map(|(name, _)| *name)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mark {
    Chain,
    Crew,
    Icon(&'static str),
    Letter(String),
    Emoji(String),
}

impl Mark {
    pub(crate) fn of_member(icon: Option<&str>) -> Mark {
        match icon.map(str::trim).filter(|i| !i.is_empty()) {
            None => Mark::Crew,
            Some(icon) => match ROLES.iter().find(|(name, _)| *name == icon) {
                Some((name, _)) => Mark::Icon(name),
                None => Mark::Emoji(icon.to_owned()),
            },
        }
    }

    pub(crate) fn of(role: Option<&SessionDelegationRole>) -> Mark {
        let Some(role) = role else { return Mark::Chain };
        let named = role.icon.as_deref().filter(|i| !i.is_empty()).or_else(|| {
            Some(match role.builtin.as_ref()? {
                attn_protocol::BuiltinDelegationRole::Pathfinder => "search",
                attn_protocol::BuiltinDelegationRole::Builder => "code",
                attn_protocol::BuiltinDelegationRole::Reviewer => "list",
                attn_protocol::BuiltinDelegationRole::Orchestrator => "spark",
                attn_protocol::BuiltinDelegationRole::Prototyper => "layers",
                attn_protocol::BuiltinDelegationRole::Unrecognized(_) => return None,
            })
        });
        match named.and_then(|n| ROLES.iter().find(|(name, _)| *name == n)) {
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

    /// The mark as a script names it: `icon` and a name of attn's icons, or `letter` and it.
    pub(crate) fn named(&self) -> (&'static str, String) {
        match self {
            Mark::Chain => ("icon", "role-chain".to_owned()),
            Mark::Crew => ("icon", "crew-sun".to_owned()),
            Mark::Icon(name) => ("icon", format!("role-{name}")),
            Mark::Letter(letter) | Mark::Emoji(letter) => ("letter", letter.clone()),
        }
    }

    fn face(&self) -> Result<&'static Icon, &str> {
        match self {
            Mark::Chain => Ok(&ROLE_CHAIN),
            Mark::Crew => Ok(&attn_ui::icon::CREW_SUN),
            Mark::Icon(name) => Ok(&ROLES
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
