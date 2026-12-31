use std::time::SystemTime;

use attn_git::git::BranchInfo;
use attn_harness::runtime::merge_revival_record;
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

pub fn merge_launch(home: Launch, local: Option<Launch>) -> Launch {
    let Some(mut local) = local else {
        return home;
    };
    local.record = merge_revival_record(home.record, local.record);
    local
}

pub fn with_seed(mut launch: Launch, seed: &Session) -> Launch {
    let updated = time_of(&seed.state_updated_at);
    let requested = seed.last_model_request_at.as_deref().and_then(time_of);
    let core = &mut launch.record.core;
    core.branch = branch_from_session(seed);
    core.state.clone_from(&seed.state);
    core.state_since = time_of(&seed.state_since);
    core.state_updated = updated;
    core.last_model_request_at = requested.or(core.last_model_request_at).or(updated);
    core.last_seen = time_of(&seed.last_seen);
    launch
}
