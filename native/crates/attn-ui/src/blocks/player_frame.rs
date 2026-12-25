use rune::{El, col, el, row};

use super::{Inline, Refusal, Stack};
use crate::Tokens;
use crate::system::{Button, Look, Radius, Size, Space, Type, door, words};

/// How wide the controls stand over a picture that fills the window.
const OVER: f32 = 640.0;

/// How tall the hint of a key stands, its cap beside its words.
const HINT: f32 = 15.0;

/// How wide the picture stands to its height before the recording says so.
const USUAL_SIZE: (u32, u32) = (16, 9);

/// The parts around a player's picture: its controls, on one line over the hints of its keys,
/// and what it says while there is no picture. The controls stand as tall under the picture as
/// over it, so a picture that starts, pauses or fills the window never moves them.
pub struct PlayerFrame;

impl PlayerFrame {
    /// The room of the picture, as large as fits in the shape of a recording of `size`.
    pub fn picture(key: impl Into<String>, size: Option<(u32, u32)>) -> El {
        let (width, height) = match size {
            None | Some((0, _) | (_, 0)) => USUAL_SIZE,
            Some(size) => size,
        };
        el().key(key.into())
            .aspect_fit(width as f32 / height as f32)
    }

    /// Turns while the recording loads or waits for more of itself.
    pub fn spinner(key: impl Into<String>, t: &Tokens) -> El {
        rune_kit::Spinner::new()
            .size(14.0)
            .build(crate::kit(t))
            .key(key.into())
    }

    /// What stands in the picture's room while the recording loads, `spinner` the key of the spinner.
    pub fn loading(spinner: impl Into<String>, t: &Tokens) -> El {
        let said = words("Loading the video…", Type::Body, t.text_secondary);
        let spinner = PlayerFrame::spinner(spinner, t);
        PlayerFrame::said(Inline::joined().child(spinner).child(said), t)
    }

    /// What stands in the picture's room when the recording cannot play, with `again` to try again.
    pub fn failed(key: impl Into<String>, why: &str, again: El, t: &Tokens) -> El {
        let said = format!("Could not play this video: {why}");
        let refusal = Refusal::new(key.into(), said).retry(again).build(t);
        PlayerFrame::said(Stack::tight().max_w(360.0).child(refusal), t)
    }

    /// What stands where attn plays no video: why, and `open` to play it elsewhere.
    pub fn elsewhere(said: impl Into<String>, open: Option<El>, t: &Tokens) -> El {
        Stack::loose()
            .items_center()
            .child(words(said.into(), Type::Body, t.text_secondary))
            .children(open)
    }

    /// A button in the picture's room.
    pub fn button<S: 'static>(
        key: impl Into<String>,
        label: &'static str,
        press: impl Fn(&mut S, &mut rune::Tx) + 'static,
        t: &Tokens,
    ) -> El {
        Button::new(label)
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(press)
            .build(t)
            .key(key.into())
            .into()
    }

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
