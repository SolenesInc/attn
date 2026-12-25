use rune::{El, col, row};

use crate::system::{Space, door};

/// How far apart the parts of a stack or a line stand, as a surface node's `gap` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apart {
    None,
    Small,
    Normal,
    Large,
}

impl Apart {
    const fn space(self) -> Space {
        match self {
            Apart::None => Space::S0,
            Apart::Small => Space::S4,
            Apart::Normal => Space::S8,
            Apart::Large => Space::S16,
        }
    }
}

/// Things one after another across, for a one-off that fits no block, onto further lines when
/// one runs out.
pub struct Inline;

impl Inline {
    /// Close together: the icons of a picker, a chip and its count.
    pub fn tight() -> El {
        door::gaps(row().flex_wrap().items_center(), Space::S4, Space::S4).max_w_frac(1.0)
    }

    /// Close together on one line that never wraps, its parts giving way as they shrink: a mark
    /// and a name that truncates.
    pub fn joined() -> El {
        door::gap(row().items_center(), Space::S4).min_w(0.0)
    }

    /// The room between the parts of a joined line, which a part that leaves frees with it.
    pub fn joined_gap() -> f32 {
        Space::S4.pt()
    }

    /// Apart: a control and what goes with it, such as a field and its Saved mark.
    pub fn loose() -> El {
        door::gaps(row().flex_wrap().items_center(), Space::S8, Space::S8).max_w_frac(1.0)
    }

    /// Fields that share a line, such as the rates of one price ([`super::Field::el`]): as far
    /// apart across and down as fields one under another, onto further lines when one runs out.
    pub fn fields() -> El {
        door::gaps(row().flex_wrap().items_start(), Space::S16, Space::S16).max_w_frac(1.0)
    }
}

impl Inline {
    /// Apart along their tops, on one line: a mark, words that wrap and take the room left, and
    /// the controls that act on them.
    pub fn top() -> El {
        door::gap(row().w_full().items_start(), Space::S8)
    }

    /// Parts side by side, `apart`, centered across.
    pub fn spaced(apart: Apart) -> El {
        door::gap(row().items_center(), apart.space())
    }
}

/// Things one under another, for a one-off that fits no block.
pub struct Stack;

impl Stack {
    /// Close together: a control and the line under it.
    pub fn tight() -> El {
        door::gap(col(), Space::S4)
    }

    /// Apart: the parts of a one-off panel, such as the route picker's filter, its models and
    /// its effort.
    pub fn loose() -> El {
        door::gap(col(), Space::S8)
    }

    /// Further apart: the parts of a column that each stand on their own, such as diagrams.
    pub fn apart() -> El {
        door::gap(col(), Space::S12)
    }

    /// The room between the parts of [`Self::apart`], for a part that is sized by what is left.
    pub fn apart_gap() -> f32 {
        Space::S12.pt()
    }

    /// One under another, `apart`.
    pub fn spaced(apart: Apart) -> El {
        door::gap(col(), apart.space())
    }

    /// `shown` in the room of the tallest of `others`, which are never seen, so what stands under
    /// a part that changes with the pick stays where it is.
    pub fn steady(shown: El, others: impl IntoIterator<Item = El>) -> El {
        let cell = |part: El| part.w_full().min_w(0.0).grid_cell(0);
        col()
            .w_full()
            .min_w(0.0)
            .equal_columns(1)
            .items_start()
            .children(
                others
                    .into_iter()
                    .map(|other| cell(other).opacity(0.0).inert().a11y_hidden()),
            )
            .child(cell(shown))
    }

    /// The parts of a document one under another, each given as the room it wants above and
    /// below it: two parts stand as far apart as the larger of the room between them wants, and
    /// the first stands at the top.
    pub fn flowing(parts: impl IntoIterator<Item = ((f32, f32), El)>) -> Vec<El> {
        let mut below = None;
        parts
            .into_iter()
            .map(|((above, after), part)| {
                let room = below.map_or(0.0, |b: f32| b.max(above));
                below = Some(after);
                door::room_before(part, room)
            })
            .collect()
    }
}
