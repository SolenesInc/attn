//! An agent's chain: who started it, and who started them, one agent to a line.

use rune::{Color, El, col, row};

use crate::system::{IconSize, ListRow, Space, TreeLines, Type, door, glyph, width_of, words};
use crate::{Glyph, Tokens};

/// The name of an agent at the deepest level, and the state and the role after it.
const NAME_AND_ENDS: f32 = 120.0 + 180.0;

/// The most of a line that its role takes. A longer role ends in an ellipsis.
const ROLE_SHARE: f32 = 0.25;

pub struct ChainLine {
    pub name: String,
    pub mark: Glyph,
    pub ink: Color,
    pub state: Option<String>,
    pub role: Option<String>,
    /// Whether the chain is this agent's.
    pub own: bool,
    pub closed: bool,
}

impl ChainLine {
    fn said(&self) -> String {
        [Some(&self.name), self.role.as_ref(), self.state.as_ref()]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The chain `lines`, from the first agent to the one it is the chain of, in a viewport keyed
/// `key`, `width` wide, that scrolls once it is given less than its height and opens at its end.
pub fn agent_chain(key: &str, lines: Vec<ChainLine>, width: f32, t: &Tokens) -> El {
    let fits = ListRow::levels_within(width - 2.0 * INSET.pt(), NAME_AND_ENDS);
    let depths: Vec<usize> = (0..lines.len()).map(|level| level.min(fits)).collect();
    let roles = (lines.iter().filter_map(|line| line.role.as_deref()))
        .map(|role| width_of(role.to_owned(), Type::Small))
        .fold(0.0, f32::max)
        .min(width * ROLE_SHARE);
    let said = (lines.iter().map(|line| line.name.as_str()))
        .collect::<Vec<_>>()
        .join(", then ");
    let rows = (lines.into_iter().enumerate()).map(|(i, line)| {
        let key = format!("{key}.{i}");
        let (kind, ink) = match (line.own, line.closed) {
            (true, _) => (Type::Name, t.text_primary),
            (false, false) => (Type::Small, t.text_secondary),
            (false, true) => (Type::Small, t.text_tertiary),
        };
        let small = |said: String, ink: Color, part: &str| {
            words(said, Type::Small, ink)
                .key(format!("{key}.{part}"))
                .single_line()
                .truncate()
                .shrink()
        };
        let role_ink = match line.closed {
            true => t.text_tertiary,
            false => t.text_secondary,
        };
        let label = line.said();
        ListRow::new(key.clone(), label)
            .role("listitem")
            .compact()
            .still()
            .depth(depths[i] as u8)
            .tree_lines(TreeLines::among(&depths, i).full_lead())
            .lead(glyph(line.mark, IconSize::Small, line.ink))
            .title_el(
                words(line.name, kind, ink)
                    .key(format!("{key}.name"))
                    .single_line()
                    .truncate()
                    .shrink(),
            )
            .aside(
                door::gap(row().items_center().min_w(0.0), Space::S16)
                    .children(
                        line.state
                            .map(|state| small(state, t.text_tertiary, "state")),
                    )
                    .child(
                        row()
                            .w(roles)
                            .justify_end()
                            .children(line.role.map(|role| small(role, role_ink, "role"))),
                    ),
            )
            .build(t)
            .level(i as u32 + 1)
    });
    col()
        .key(key)
        .role("list")
        .label(format!("Agent chain: {said}"))
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(rune::ScrollSpec { stick_bottom: true })
        .child(door::inset(col().w_full().children(rows), INSET, INSET))
}

/// How tall the chain of `lines` agents lays out.
pub fn agent_chain_height(lines: usize) -> f32 {
    lines as f32 * ListRow::compact_height() + 2.0 * INSET.pt()
}

const INSET: Space = Space::S8;
