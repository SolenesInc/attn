use attn_protocol::Session;
use attn_rt::golang;
use attn_session_monitor::{RESOLVER_OWNED_STATES, View};
use attn_store::apply_turn_stamps;

use crate::monitor::saver::store_turn_stamps;

pub const DEFAULT_AUTO_SETTLE_ARM_SECONDS: i64 = 30;

pub const DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS: i64 = 15;

pub const AUTO_SETTLE_ARM_SECONDS: (i64, i64) = (5, 3600);

pub const AUTO_SETTLE_COUNTDOWN_SECONDS: (i64, i64) = (3, 600);

pub fn auto_settle_seconds(stored: &str, fallback: i64) -> i64 {
    let stored = stored.trim().parse().ok();
    stored.filter(|seconds| *seconds > 0).unwrap_or(fallback)
}

pub fn apply_committed_view(session: &mut Session, view: &View) {
    let stamp = |at| golang::rfc3339_nano(at);
    let state = &view.state;
    session.state.clone_from(&state.state);
    session.state_since = state.since.map(stamp).unwrap_or_default();
    session.state_updated_at = state.updated.map(stamp).unwrap_or_default();
    let owned = RESOLVER_OWNED_STATES.contains(&&*state.state);
    let reason = Some(state.reason.clone());
    session.state_reason = reason.filter(|reason| owned && !reason.is_empty());
    session.failure = Some(state.failure.clone()).filter(|kind| !kind.is_empty());
    session.pick_failure = Some(state.pick_failure.clone()).filter(|kind| !kind.is_empty());
    apply_turn_stamps(session, &store_turn_stamps(view));
    if let Some(at) = view.last_model_request_at {
        session.last_model_request_at = Some(stamp(at));
    }
    let auto = &view.auto_settle;
    session.auto_settle_dismiss_armed = auto.dismiss_armed.then_some(true);
    session.auto_settle_held = auto.held.then_some(true);
    session.auto_settle_fires_at = auto.fires_at.map(stamp);
}
