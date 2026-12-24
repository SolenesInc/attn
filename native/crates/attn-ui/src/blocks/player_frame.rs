use rune::{El, col, el, row};

use crate::Tokens;
use crate::system::{Radius, Space, door};

/// How wide the controls stand over a picture that fills the window.
const OVER: f32 = 640.0;

/// How tall the hint of a key stands, its cap beside its words.
const HINT: f32 = 15.0;

/// The parts around a player's picture: its controls, on one line over the hints of its keys,
/// and what it says while there is no picture. The controls stand as tall under the picture as
/// over it, so a picture that starts, pauses or fills the window never moves them.
pub struct PlayerFrame;

impl PlayerFrame {
    /// What acts on the recording, on one line: play, the position and the time.
    pub fn line(parts: impl IntoIterator<Item = El>) -> El {
        door::gap(row().items_center(), Space::S8)
            .w_full()
            .min_w(0.0)
            .children(parts)
    }

    /// The hints of the player's keys, on one line: a narrow player leaves out the last ones whole.
    pub fn hints(key: impl Into<String>, hints: impl IntoIterator<Item = El>) -> El {
        let line = row()
            .key(key.into())
            .w_full()
            .h(HINT)
            .flex_wrap()
            .items_center();
        door::inset(
            door::clip(door::gaps(line, Space::S12, Space::S12)),
            Space::S6,
            Space::S0,
        )
        .children(hints)
    }

    /// The dot that marks where the recording is on its position line.
    pub fn thumb(t: &Tokens) -> El {
        door::corner(el(), Radius::Round).fill(t.text_primary)
    }

    /// The controls under the picture.
    pub fn under(key: impl Into<String>, line: El, hints: El, t: &Tokens) -> El {
        controls(key, line, hints).w_full().fill(t.bg_panel)
    }

    /// The controls over the foot of a picture that fills the window.
    pub fn over(key: impl Into<String>, line: El, hints: El, t: &Tokens) -> El {
        let card = controls(key, line, hints)
            .w(OVER)
            .max_w_frac(1.0)
            .fill(t.bg_elevated)
            .border(1.0, t.border);
        row()
            .pin(Some(0.0), None, Some(0.0), Some(Space::S24.pt()))
            .justify_center()
            .child(door::corner(card, Radius::Card))
    }

    /// What the player says where its picture goes: that it is loading, or why it can't play.
    pub fn said(said: El, t: &Tokens) -> El {
        door::inset(
            col().w_full().h_full().center().fill(t.bg_app),
            Space::S24,
            Space::S0,
        )
        .child(col().max_w_frac(1.0).child(said))
    }
}

fn controls(key: impl Into<String>, line: El, hints: El) -> El {
    door::gap(
        door::inset(col().key(key.into()), Space::S12, Space::S8),
        Space::S8,
    )
    .child(line)
    .child(hints)
}
