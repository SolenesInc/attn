use attn_harness::runtime::RuntimeCore;
use attn_protocol::Session;
use attn_rt::golang;
use attn_session_monitor::{RESOLVER_OWNED_STATES, View};
use attn_store::apply_turn_stamps;

pub const DEFAULT_AUTO_SETTLE_ARM_SECONDS: i64 = 30;

pub const DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS: i64 = 15;

pub const AUTO_SETTLE_ARM_SECONDS: (i64, i64) = (5, 3600);

pub const AUTO_SETTLE_COUNTDOWN_SECONDS: (i64, i64) = (3, 600);

pub fn auto_settle_seconds(stored: &str, fallback: i64) -> i64 {
    let stored = stored.trim().parse().ok();
    stored.filter(|seconds| *seconds > 0).unwrap_or(fallback)
}

pub fn apply_committed_core(session: &mut Session, core: &RuntimeCore) {
    let stamp = |at| golang::rfc3339_nano(at);
    session.state.clone_from(&core.state);
    session.state_since = core.state_since.map(stamp).unwrap_or_default();
    session.state_updated_at = core.state_updated.map(stamp).unwrap_or_default();
    let owned = RESOLVER_OWNED_STATES.contains(&&*core.state);
    let reason = Some(core.state_reason.clone());
    session.state_reason = reason.filter(|reason| owned && !reason.is_empty());
    session.failure = Some(&core.failure)
        .filter(|kind| !kind.is_empty())
        .map(|kind| attn_protocol::ChatFailureKind::from_wire(kind.clone()));
    session.pick_failure = Some(&core.pick_failure)
        .filter(|kind| !kind.is_empty())
        .map(|kind| attn_protocol::ChatFailureKind::from_wire(kind.clone()));
    apply_turn_stamps(session, &core.turn);
    if let Some(at) = core.last_model_request_at {
        session.last_model_request_at = Some(stamp(at));
    }
    let auto = &core.auto_settle;
    session.auto_settle_dismiss_armed = auto.dismiss_armed.then_some(true);
    session.auto_settle_held = auto.held.then_some(true);
    session.auto_settle_fires_at = auto.fires_at.map(stamp);
}

pub fn apply_committed_view(session: &mut Session, view: &View) {
    apply_committed_core(session, &view.record.core);
}
