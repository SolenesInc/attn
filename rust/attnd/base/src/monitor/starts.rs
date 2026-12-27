use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_protocol::Session;
use attn_rt::golang;
use attn_session_monitor::Launch;

pub fn time_of(text: &str) -> Option<SystemTime> {
    golang::parse_rfc3339(text).filter(|at| *at != golang::zero_time())
}

pub fn branch_from_session(session: &Session) -> BranchInfo {
    let text = |text: &Option<String>| text.clone().unwrap_or_default();
    BranchInfo {
        branch: text(&session.branch),
        is_worktree: session.is_worktree.unwrap_or_default(),
        main_repo: text(&session.main_repo),
        repository: text(&session.repository),
        origin: text(&session.repository_origin),
    }
}

/// What is known of a session, with the state that the seed gives it.
pub fn with_seed(launch: Launch, seed: &Session) -> Launch {
    let updated = time_of(&seed.state_updated_at);
    let requested = seed.last_model_request_at.as_deref().and_then(time_of);
    Launch {
        branch: branch_from_session(seed),
        state: seed.state.clone(),
        state_since: time_of(&seed.state_since),
        state_updated: updated,
        last_model_request_at: requested.or(updated),
        last_seen: time_of(&seed.last_seen),
        ..launch
    }
}
