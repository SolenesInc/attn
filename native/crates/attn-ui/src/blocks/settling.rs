use std::time::Duration;

use rune::{El, Tween};

use crate::Tokens;

/// The time an agent has left before it settles, as the line under its row draws it: whole when
/// first seen, gone when it fires.
pub struct Countdown {
    pub fires_at: String,
    pub drain: Tween<[f32; 2]>,
}

impl Countdown {
    /// A countdown to `fires_at` that has `left` to run.
    pub fn seen(fires_at: String, left: Duration) -> Countdown {
        Countdown {
            fires_at,
            drain: Tween::linear([0.0, 1.0], [1.0, 1.0], left),
        }
    }
}

/// How the line under a settling agent's row stands.
#[derive(Clone, Copy)]
pub enum SettlingLine<'a> {
    /// Held: whole and quiet.
    Held,
    /// Counting down, drawn from its countdown once the window keeps one.
    Counting(Option<&'a Countdown>),
}

/// How thick the line under a settling row draws.
const LINE: f32 = 2.0;

/// The line along the bottom edge of the row `row_key`, whose agent settles by itself.
pub fn settling_line(row_key: &str, line: SettlingLine<'_>, t: &Tokens) -> El {
    let (label, drain) = match line {
        SettlingLine::Held => ("Settling paused", None),
        SettlingLine::Counting(countdown) => ("Settling", countdown),
    };
    let ink = if drain.is_some() {
        t.accent
    } else {
        t.text_muted
    };
    let shape = rune::Shape::new().view_box(1.0, 1.0).line(
        [0.0, 0.5],
        [1.0, 0.5],
        LINE,
        rune::LineCap::Butt,
        ink,
    );
    let bar = rune::canvas(shape)
        .key(format!("{row_key}.settling"))
        .role("img")
        .label(label)
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(LINE);
    match drain {
        Some(countdown) => bar.live_trim(&countdown.drain),
        None => bar,
    }
}
