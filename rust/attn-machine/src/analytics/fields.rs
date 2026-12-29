use super::redact::Field::{Actor, Id, Safe};
use super::redact::Fields;

/// The fields of each bus event's payload. A field that is not named ships its length only.
pub fn bus_fields(event: &str) -> &'static Fields {
    match event {
        "garden.seed.file.changed" => &[("caused_by_session_id", Id)],
        "garden.seed.body.edited" => &[("caused_by_session_id", Id)],
        "garden.seed.edge.linked" => &[
            ("edge_kind", Safe),
            ("caused_by_session_id", Id),
            ("target_seed_id", Id),
        ],
        "garden.seed.edge.unlinked" => &[
            ("edge_kind", Safe),
            ("caused_by_session_id", Id),
            ("target_seed_id", Id),
        ],
        "garden.seed.harvest_when.cleared" => {
            &[("caused_by_session_id", Id), ("pull_request_id", Id)]
        }
        "garden.seed.harvest_when.configured" => {
            &[("caused_by_session_id", Id), ("pull_request_id", Id)]
        }
        "garden.seed.harvested" => &[("caused_by_session_id", Id)],
        "garden.seed.note.added" => &[("caused_by_session_id", Id), ("note_id", Id)],
        "garden.seed.parked" => &[("caused_by_session_id", Id)],
        "garden.seed.planted" => &[("caused_by_session_id", Id)],
        "garden.seed.replanted" => &[("caused_by_session_id", Id)],
        "garden.seed.tended" => &[
            ("caused_by_session_id", Id),
            ("directly_notified_session_id", Id),
        ],
        "garden.seed.unblocked" => &[("caused_by_session_id", Id), ("blocker_seed_id", Id)],
        "garden.seed.withered" => &[("caused_by_session_id", Id)],
        "garden.seed.work.ready" => &[("caused_by_session_id", Id), ("automation_run_id", Id)],
        "git.operation.started" => &[("kind", Safe), ("status", Safe), ("id", Id)],
        "git.operation.finished" => &[
            ("kind", Safe),
            ("status", Safe),
            ("failure", Safe),
            ("id", Id),
        ],
        "profile.arrangement.changed" => &[
            ("from_desktop_id", Id),
            ("from_leaf_id", Id),
            ("to_desktop_id", Id),
            ("to_leaf_id", Id),
        ],
        "quick_capture.read" => &[("profile_id", Id)],
        "ratelimit.hit" => &[("reset_at", Safe)],
        "seed_authorization.typed" => &[("profile_id", Id)],
        "session.background.launch" => &[
            ("event", Safe),
            ("kind", Safe),
            ("session_id", Id),
            ("profile_id", Id),
            ("desktop_id", Id),
        ],
        "session.pull_request.changed" => &[("pr_id", Id)],
        "session.closed" => &[
            ("agent", Safe),
            ("state", Safe),
            ("usage.models.model", Safe),
            ("usage.models.purpose", Safe),
            ("usage.models.unpriced_reason", Safe),
            ("id", Id),
            ("profile_id", Id),
            ("workspace_id", Id),
            ("closed_by", Actor),
        ],
        "session.pty.exited" => &[("signal", Safe), ("terminal", Id)],
        "session.respawned" => &[("terminal", Id)],
        "session.state.changed" => &[("settled_by", Safe)],
        "session.unregistered" => &[
            ("agent", Safe),
            ("state", Safe),
            ("state_reason", Safe),
            ("terminal_exit.signal", Safe),
            ("automation.trigger_type", Safe),
            ("pull_requests.state", Safe),
            ("pull_requests.ci_status", Safe),
            ("pull_requests.review_status", Safe),
            ("pull_requests.mergeable_state", Safe),
            ("pull_requests.readiness_state", Safe),
            ("pull_requests.readiness_reason", Safe),
            ("pull_requests.watch_mode", Safe),
            ("pull_requests.watch_health", Safe),
            ("usage.models.model", Safe),
            ("usage.models.purpose", Safe),
            ("usage.models.unpriced_reason", Safe),
            ("id", Id),
            ("profile_id", Id),
            ("workspace_id", Id),
            ("parent_session_id", Id),
            ("dispatcher_session_id", Id),
            ("succeeds", Id),
            ("seed_id", Id),
            ("automation.run_id", Id),
        ],
        "worktree.state.changed" => &[
            ("origin", Safe),
            ("merged_signal", Safe),
            ("sweep_status", Safe),
        ],
        "worktree.swept" => &[("action", Safe)],
        _ => &[],
    }
}

pub fn app_fields(event: &str) -> &'static Fields {
    match event {
        "shortcut" => &[("id", Safe)],
        "palette_command" => &[("id", Safe)],
        "settings_section" => &[("section", Safe)],
        "queue_advance" => &[("reason", Safe), ("to", Safe)],
        _ => &[],
    }
}

pub fn sample_fields(sample: &str) -> &'static Fields {
    match sample {
        "daemon_start" => &[
            ("previous_end", Safe),
            ("stop_reason", Safe),
            ("previous_run", Id),
        ],
        "bot_memory_change" => &[("what", Safe), ("by", Safe)],
        "bot_memory_read" => &[("what", Safe)],
        "process" => &[("processes.role", Safe), ("processes.shell", Safe)],
        _ => &[],
    }
}

pub const RUN_FIELDS: &Fields = &[
    ("started_by", Safe),
    ("ended", Safe),
    ("usage", Safe),
    ("turn_after_stop", Safe),
    ("verdict", Safe),
    ("failure", Safe),
    ("fallback", Safe),
    ("checkpoint", Safe),
    ("decider", Safe),
    ("label", Safe),
    ("follow_up", Safe),
    ("usd_source", Safe),
    ("task", Safe),
    ("harness", Safe),
    ("model", Safe),
    ("outcome", Safe),
    ("payer", Safe),
    ("sender", Id),
    ("purpose", Id),
    ("notice_kind", Safe),
    ("notice_checkpoint", Safe),
    ("notice_verdict_at", Safe),
    ("notice_about", Id),
    ("session.harness", Safe),
    ("session.model", Safe),
    ("session.model_requested", Safe),
    ("session.launch", Safe),
];

pub const CLI_FIELDS: &Fields = &[
    ("error_kind", Safe),
    ("refusal", Safe),
    ("caller", Safe),
    ("harness", Safe),
];
