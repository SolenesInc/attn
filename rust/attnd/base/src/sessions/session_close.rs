use attn_protocol::Session;
use attn_session_monitor::session_lifecycle::SessionLease;
use attn_store::AgentDriverReportCursor;

/// A session whose close is stored, and whose terminals still run.
pub struct SessionTeardown {
    pub id: String,
    pub session: Option<Session>,
    pub terminals: Vec<String>,
    /// The run that its harness is told has ended.
    pub run: AgentDriverReportCursor,
    pub lease: SessionLease,
}

impl SessionTeardown {
    pub fn runs_in(&self, running: &[String]) -> bool {
        let mut terminals = self.terminals.iter();
        terminals.any(|terminal| running.contains(terminal))
    }
}
