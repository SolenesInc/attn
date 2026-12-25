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

    /// The monitor of the conversation that a terminal's input goes to, or else that of the session.
    pub async fn monitor_in_terminal(&self, terminal: &str, session: &str) -> Option<Arc<Monitor>> {
        let registry = self.monitors.registry();
        let mut terminal = terminal.to_string();
        if let Some(caller) = parse_server_caller(&terminal)
            && !caller.scope.is_empty()
        {
            let monitor = registry.conversation(&caller.scope, &caller.conversation);
            if monitor.is_some() {
                return monitor;
            }
            let shown = self
                .resolve_caller(&terminal)
                .await
                .map(|caller| caller.view);
            terminal = shown.filter(|view| !view.is_empty()).unwrap_or(terminal);
        }
        registry.input(&terminal, self.monitors.of(session)).await
    }

    /// Keeps a state that no monitor took, for `attn state explain`, which is not converted.
    pub async fn record_unwatched_state(&self, _: &str, _: &Change) {}

    /// Keeps what a source said of a session's state, for `attn state explain`, which is not converted.
    pub fn trace_state_evidence(&self, _: &str, _: Origin, _: &str) {}

    /// Counts a call of a model for the analytics, which are not converted.
    pub async fn model_called(&self, _: &str, _: SystemTime, _: ModelCall) {}

    /// The harness that answers a task of attn's own.
    pub async fn headless(
        &self,
        task: &str,
        _id: &str,
        _session: &str,
    ) -> Result<Arc<dyn OneShot>, Error> {
        Err(format!("{task} is not converted: {COMMANDS_INSTEAD}").into())
    }
}
