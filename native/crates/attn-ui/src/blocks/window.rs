use rune::{El, col, el};

use super::Inline;
use crate::Tokens;
use crate::system::{Radius, Space, door};

/// The band across a window's top that the window drags by: its parts on one joined line over
/// the panel's ground, with a rule under it.
pub struct WindowBar;

impl WindowBar {
    /// How tall the bar is.
    pub const HEIGHT: f32 = 40.0;

    /// The bar. Its first part starts `leading` in from its left edge and its
    /// last part ends `trailing` in from its right edge, past the window's own controls where
    /// the window shows them, and [`WindowBar::inset`] in where it shows none.
    pub fn across(leading: Option<f32>, trailing: Option<f32>, t: &Tokens) -> El {
        Self::unruled(leading, trailing, t).border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle)
    }

    /// [`WindowBar::across`] with no rule under it, over island tiles that stand apart from it
    /// on the same ground.
    pub fn unruled(leading: Option<f32>, trailing: Option<f32>, t: &Tokens) -> El {
        let bar = Inline::joined()
            .w_full()
            .h(Self::HEIGHT)
            .items_center()
            .fill(t.bg_panel);
        let edge = |past_controls: Option<f32>| past_controls.unwrap_or(INSET.pt());
        door::inset_end(door::inset_start(bar, edge(leading)), edge(trailing))
    }

    /// A short upright line between groups of a bar's parts.
    pub fn rule(t: &Tokens) -> El {
        el().w(1.0).h(RULE).fill(t.border).a11y_hidden()
    }

    /// Where a bar's first part starts when the window shows no controls of its own, and where
    /// its last part ends.
    pub fn inset() -> f32 {
        INSET.pt()
    }
}

const INSET: Space = Space::S8;
const RULE: f32 = 14.0;

/// Where a short word about the whole window stands: at the window's foot, set in from its
/// edges.
#[derive(Clone, Copy)]
pub enum Foot {
    /// At its centre, such as the keys a sequence waits for.
    Centre,
    /// At its end, such as a notice that says what an action did.
    End,
}

/// `surface` keyed `key` at the window's foot, over everything else, where `foot` says.
pub fn at_foot(key: impl Into<String>, surface: El, foot: Foot) -> El {
    let column = col().w_full().h_full().justify_end();
    let column = match foot {
        Foot::Centre => column.items_center(),
        Foot::End => column.items_end(),
    };
    el().key(key.into())
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .child(door::inset(column, Space::S16, Space::S16).child(surface))
}

/// A ring around the part of the window that something points at, such as a callout's
/// target, standing just outside `rect`, the part's rectangle in the window.
pub fn pointing_ring(key: impl Into<String>, rect: [f32; 4], t: &Tokens) -> El {
    let ring = el()
        .key(key.into())
        .absolute(rect[0] - RING_OUTSET, rect[1] - RING_OUTSET)
        .size(rect[2] + RING_OUTSET * 2.0, rect[3] + RING_OUTSET * 2.0)
        .border(2.0, t.accent)
        .a11y_hidden()
        .inert();
    door::corner(ring, Radius::Card)
}

/// How far a pointing ring stands outside what it points at.
const RING_OUTSET: f32 = 3.0;
