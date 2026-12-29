use rune::{Color, El, row};

use super::{Radius, Space, Type, door, words};
use crate::Tokens;
use crate::colors::{first_that_reads, rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkSize {
    /// 13: over the corner of a small picture.
    Small,
    /// 18: at the end of a row, or over the corner of a larger picture.
    Regular,
}

impl MarkSize {
    pub fn side(self) -> f32 {
        match self {
            MarkSize::Small => 13.0,
            MarkSize::Regular => 18.0,
        }
    }
}

/// The words of a [`MarkSize::Small`], as large as its circle holds.
const SMALL_WORDS: f32 = 9.5;

/// What waits for the person at the end of a row or on a picture: `said` on `fill`, in a circle
/// that widens for a longer number. White where white reads on the fill, else the theme's dark ink.
/// A screen reader skips it: what it stands on says it.
pub fn round_mark(said: impl Into<String>, size: MarkSize, fill: Color, t: &Tokens) -> El {
    circle(said, size, fill, t).a11y_hidden()
}

/// [`round_mark`] that a screen reader can hear, once it has a label.
pub(super) fn circle(said: impl Into<String>, size: MarkSize, fill: Color, t: &Tokens) -> El {
    let ink = first_that_reads(fill, [rgb([255; 3]), t.on_accent, t.shadow]);
    let said = words(said.into(), Type::Control, ink).single_line();
    let side = size.side();
    let (inset, said) = match size {
        MarkSize::Small => (Space::S2, door::control_words_at(said, SMALL_WORDS)),
        MarkSize::Regular => (Space::S4, said),
    };
    let mark = row()
        .min_w(side)
        .h(side)
        .justify_center()
        .items_center()
        .fill(fill)
        .child(said);
    door::corner(door::sides(mark, inset, inset), Radius::Round)
}
