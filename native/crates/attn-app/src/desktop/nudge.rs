//! The nudge: a tile moves a few points toward an edge and back, for a move with nowhere to go.

use rune::{Curve, Easing, El, Tx};

use super::Desk;
use super::layout::Toward;
use crate::State;

/// The Arrange demo's nudge: 6pt out over the first 40% of 0.32s, then back.
const NUDGE_PX: f32 = 6.0;
const OUT_SECONDS: f64 = 0.128;
const BACK_SECONDS: f64 = 0.192;

/// The nudged tile and how far it sits off its place.
pub(super) type Shown = (String, [f32; 2]);

/// A tile's nudge: out toward its edge until `back_at`, then back until `ends_at`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Nudge {
    leaf: String,
    toward: Toward,
    out: bool,
    back_at: f64,
    ends_at: f64,
}

/// Nudges `leaf` toward an edge and back.
pub(crate) fn nudge(state: &mut State, leaf: &str, toward: Toward, tx: &mut Tx) {
    let back_at = tx.clock() + OUT_SECONDS;
    state.window.desk.nudge = Some(Nudge {
        leaf: leaf.to_owned(),
        toward,
        out: true,
        back_at,
        ends_at: back_at + BACK_SECONDS,
    });
    tx.wake_at(back_at);
}

pub(super) fn expire(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let desk = &mut state.window.desk;
    match &mut desk.nudge {
        Some(nudge) if now >= nudge.ends_at => {
            desk.nudge = None;
            true
        }
        Some(nudge) if nudge.out && now >= nudge.back_at => {
            nudge.out = false;
            tx.wake_at(nudge.ends_at);
            true
        }
        _ => false,
    }
}

/// The nudged tile and how far it sits off its place; none while motion is reduced.
pub(super) fn shown(desk: &Desk, reduced: bool) -> Option<Shown> {
    let nudge = desk.nudge.as_ref().filter(|_| !reduced)?;
    let out = if nudge.out { NUDGE_PX } else { 0.0 };
    let offset = match nudge.toward {
        Toward::Up => [0.0, -out],
        Toward::Down => [0.0, out],
        Toward::Left => [-out, 0.0],
        Toward::Right => [out, 0.0],
    };
    Some((nudge.leaf.clone(), offset))
}

/// `tile` moved as its nudge says, gliding out and back.
pub(super) fn apply(tile: El, shown: Option<&Shown>, leaf: &str) -> El {
    match shown {
        Some((nudged, [x, y])) if nudged == leaf => {
            tile.offset(*x, *y).offset_motion(Curve::Tween {
                duration: OUT_SECONDS as f32,
                easing: Easing::EASE,
            })
        }
        _ => tile,
    }
}
