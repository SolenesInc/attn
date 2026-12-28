use std::time::Duration;

use rune::{KeyPlatform, Tx};

use super::parts;
use super::videos::{self, videos};
use crate::State;
use crate::visibility::SurfaceVisibility;

pub(crate) fn on_a_mac() -> bool {
    attn_ui::platform() == KeyPlatform::Mac
}

/// Why attn plays no videos here, while it plays none.
pub(super) fn why_not() -> Option<&'static str> {
    (!on_a_mac()).then_some("attn plays video on the Mac")
}

pub(crate) fn follow(state: &mut State, now: f64, vis: &SurfaceVisibility, tx: &mut Tx) -> bool {
    parts::say_why_not(state);
    let shown = match on_a_mac() {
        true => parts::shown(state, vis),
        false => Vec::new(),
    };
    videos::take_up(state, &shown);
    parts::carry_out(state, tx);
    if shown.is_empty() && videos(state).is_empty() {
        return false;
    }
    if let Some(next) = videos::follow(state, &shown, now, tx) {
        tx.wake_after(Duration::from_secs_f64(next));
    }
    parts::give(state, &shown)
}
