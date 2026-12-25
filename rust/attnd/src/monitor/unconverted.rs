//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &["set_client_presence"],
    socket: &[
        "background_task_started",
        "files_edited",
        "hook_compaction",
        "hook_notification",
        "hook_stop_failure",
        "set_session_resume_id",
        "state",
        "stop",
    ],
    machine: &[
        "chat_link_path",
        "claude_mod_reach",
        "claude_mod_reach_report",
        "compacting_close_begin",
        "compacting_close_check",
        "compacting_close_finish",
        "files_linked",
        "inbox_ring_settle",
        "link_rename",
        "model_call_report",
        "monitor_assistant_window",
        "monitor_command",
        "monitor_last_assistant",
        "monitor_state_trace",
        "monitor_transcript_page",
        "notice_run_report",
        "pull_request_link",
        "session_input_reopened",
        "session_place",
        "session_pull_request_save",
        "transcript_activity",
    ],
    catalog: &["activity", "activity clear", "state explain"],
    steps: &[
        Step::PauseAttentionCheckpoints,
        Step::StartAttentionCheckpoints,
        Step::StartSessionMonitors,
    ],
    jobs: &[
        "model_call_log_prune",
        "session_activity",
        "session_activity_scan",
        "session_title",
    ],
    settings: &[
        &setting::ACTIVITY_CONFIG,
        &setting::ACTIVITY_INTERVALS,
        &setting::ACTIVITY_PRESENCE_IDLE_SECONDS,
        &setting::MODEL_CALLS_AGENT,
        &setting::MODEL_CALLS_MODEL,
        &setting::SESSION_COST_BILLED_AS,
        &setting::SESSION_COST_PRICE,
    ],
    ..Unconverted::NOTHING
};
