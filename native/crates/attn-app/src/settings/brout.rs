//! The brout row under the attention supervisor in Settings → Experimental: whether this machine
//! serves brout's API.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Facts};

use crate::State;

pub(crate) const STATE: &str = "brout.state";

pub(super) fn blocks(state: &State, t: &Tokens) -> Vec<Block> {
    let settings = crate::machine::settings(&state.facts);
    let Some(serving) = settings.get(STATE).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    vec![
        Facts::new("settings.brout")
            .code(
                "settings.brout.state",
                "brout's API on this machine",
                serving.clone(),
            )
            .build(t),
    ]
}
