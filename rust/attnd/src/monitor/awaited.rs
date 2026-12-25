use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::harness::{ModelCall, OneShot, parse_server_caller};
use attn_machine::jobs::Job;
use attn_session_monitor::{Change, Monitor, Origin};

use crate::daemon::{COMMANDS_INSTEAD, Daemon};

pub const SESSION_ACTIVITY_KIND: &str = "session_activity";
pub const SESSION_TITLE_KIND: &str = "session_title";

impl Daemon {
    /// The profile of the monitored session that a job is about, when the store no longer has the session. No agent is
    /// monitored yet, and no job is about a shell.
    pub fn monitor_profile_owner(&self, _: &Job, _: &str) -> Option<String> {
        None
    }

    /// Keeps a state that no monitor took, for `attn state explain`, which is not converted.
    pub async fn record_unwatched_state(&self, _: &str, _: &Change) {}

    /// Counts a call of a model for the analytics, which are not converted.
    pub async fn model_called(&self, _: &str, _: SystemTime, _: ModelCall) {}
}
