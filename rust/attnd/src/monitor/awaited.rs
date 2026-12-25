use attn_machine::jobs::Job;

use crate::daemon::Daemon;

pub const SESSION_ACTIVITY_KIND: &str = "session_activity";
pub const SESSION_TITLE_KIND: &str = "session_title";

impl Daemon {
    /// The profile of the monitored session that a job is about, when the store no longer has the session. No agent is
    /// monitored yet, and no job is about a shell.
    pub fn monitor_profile_owner(&self, _: &Job, _: &str) -> Option<String> {
        None
    }
}
