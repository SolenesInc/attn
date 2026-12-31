//! The pause points of this crate, with the names that internal/pausepoint gives them in the Go tests.

pub const SESSION_INPUT_PLACING: &str = "session-input-placing";
pub const SESSION_INPUT_PASTE_GAP: &str = "session-input-paste-gap";
pub const SESSION_INPUT_HANDED: &str = "session-input-handed";
pub const SESSION_INPUT_DELIVERING: &str = "session-input-delivering";
pub const SESSION_INPUT_LANE_CONTENDED: &str = "session-input-lane-contended";
pub const SESSION_SNOOZE_ARRIVED: &str = "session-snooze-arrived";
pub const SESSION_SNOOZE_DECIDED: &str = "session-snooze-decided";
pub const CONVERSATION_CANDIDATE_TURN: &str = "conversation-candidate-turn";
pub const MONITOR_RUNTIME_SAVED: &str = "monitor-runtime-saved";
pub const MONITOR_WORKING_PUBLISHING: &str = "monitor-working-publishing";
pub const CONVERSATION_INPUT_LOOKUP: &str = "conversation-input-lookup";
pub const TRANSCRIPT_USAGE_READ: &str = "transcript-usage-read";
pub const TRANSCRIPT_USAGE_DRAINING: &str = "transcript-usage-draining";
pub const CONVERSATION_APPLY_AWAITED: &str = "conversation-apply-awaited";
pub const CONVERSATION_SETTLED: &str = "conversation-settled";
pub const INPUT_PLACEMENT_AWAITED: &str = "input-placement-awaited";
pub const CLASSIFIER_VERDICT_REACHED: &str = "classifier-verdict-reached";
pub const CLASSIFIER_VERDICT_APPLIED: &str = "classifier-verdict-applied";
pub const CHAT_SWITCH_AWAITS_INPUT: &str = "chat-switch-awaits-input";
pub const LAUNCH_CLOSE_WAITING: &str = "launch-close-waiting";
