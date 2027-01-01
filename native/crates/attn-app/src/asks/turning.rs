//! How the body of an agent's tile turns from one thing on its track to another: what it showed
//! fades out, what it shows next fades in, and neither travels.

use rune::{Curve, Easing, El, Transition, Tx, col};

use crate::State;
use crate::visibility::SurfaceVisibility;

const FADES_OUT: Curve = Curve::tween(0.09, Easing::EASE_IN);
const FADES_IN: Curve = Curve::tween(0.18, Easing::EASE_OUT);
const FADES_IN_AFTER: f32 = 0.08;
const TURNED_AFTER: f64 = 0.27;

/// The terminal in tile `leaf`, which stays drawn `until` the ask that took its place is up.
pub(crate) struct FadingTerminal {
    pub(crate) leaf: String,
    until: f64,
}

/// The body of `leaf`'s tile, turned to `ask` or to its agent, also while something covers it.
pub(crate) fn page(body: El, leaf: &str, ask: Option<&str>) -> El {
    let shows = ask.unwrap_or("agent");
    let page = col()
        .key(format!("tile.{leaf}.page.{shows}"))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .min_h(0.0)
        .transition(Transition::opacity())
        .transition_motion(FADES_IN, FADES_OUT)
        .enter_delay(FADES_IN_AFTER)
        .child(body.transition(Transition::none()));
    col()
        .key(format!("tile.{leaf}.pages"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .clip_x()
        .clip_y()
        .child_exit(Transition::opacity())
        .child_exit_motion(FADES_OUT)
        .child(page)
}

/// Plays this change of what a tile shows, whoever made it, and brings what it moves, such as the
/// headline's buttons, to rest without passing its place.
pub(super) fn plays(tx: &mut Tx) {
    tx.animated();
    rests_in_place(tx);
}

pub(super) fn rests_in_place(tx: &mut Tx) {
    tx.motion_curve(FADES_IN);
}

/// Keeps the terminal drawn that an ask has just taken the place of, if it `was_drawn` until now.
pub(crate) fn keep_terminal(
    state: &mut State,
    vis: &SurfaceVisibility,
    was_drawn: impl Fn(&str) -> bool,
    tx: &mut Tx,
) {
    let fading = &mut state.window.ephemeral.fading_terminal;
    fading.take_if(|fading| vis.ask_leaf.as_ref() != Some(&fading.leaf));
    if let Some(leaf) = vis.ask_leaf.as_ref().filter(|leaf| was_drawn(leaf)) {
        let until = tx.clock() + TURNED_AFTER;
        tx.wake_at(until);
        *fading = Some(FadingTerminal {
            leaf: leaf.clone(),
            until,
        });
    }
}

/// Lets the terminal go once it has faded out.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) {
    let fading = &mut state.window.ephemeral.fading_terminal;
    if fading.take_if(|fading| now >= fading.until).is_some() {
        crate::follow_terminals(state, tx);
    }
}
