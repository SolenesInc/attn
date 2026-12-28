use rune::{Color, El, row};

use super::{Radius, Space, Type, door, words};
use crate::Tokens;
use crate::colors::{first_that_reads, rgb};

const SIDE: f32 = 18.0;

/// What waits for the person at the end of a row: `said` on `fill`, in a circle that widens for a
/// longer number. White where white reads on the fill, else the theme's dark ink. A screen reader
/// skips it: the row says it.
pub fn round_mark(said: impl Into<String>, fill: Color, t: &Tokens) -> El {
    let ink = first_that_reads(fill, [rgb([255; 3]), t.on_accent, t.shadow]);
    let mark = row()
        .min_w(SIDE)
        .h(SIDE)
        .justify_center()
        .items_center()
        .fill(fill)
        .a11y_hidden()
        .child(words(said.into(), Type::Control, ink).single_line());
    door::corner(door::sides(mark, Space::S4, Space::S4), Radius::Round)
}
