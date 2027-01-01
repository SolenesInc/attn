use std::collections::HashMap;

use attn_protocol::SessionID;
use rusqlite::params;

use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    /// "" takes the limit of its own away. False for a session that is not open.
    pub(crate) async fn set_session_memory_limit(&self, id: &str, limit: &str) -> bool {
        let failed = format!("SetSessionMemoryLimit: failed for session {id}");
        let (id, limit) = (id.to_string(), limit.to_string());
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET memory_limit = ? WHERE id = ? AND closed_at = ''";
            Ok(files.home().exec(query, params![limit, id])? == 1)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }

    /// The open sessions with a memory limit of their own, copies included.
    pub async fn session_memory_limits(&self) -> HashMap<SessionID, String> {
        let read = |files: &Files| {
            let query =
                "SELECT id, memory_limit FROM sessions WHERE memory_limit != '' AND closed_at = ''";
            let mut found = HashMap::new();
            for conn in files.all() {
                found.extend(conn.all(query, [], |row| Ok((row.scalar(0)?, row.get(1)?)))?);
            }
            Ok(found)
        };
        self.0
            .or_log("SessionMemoryLimits: failed", self.0.read(read).await)
    }

    pub async fn set_opened_by_agent(&self, terminal: &str, agent: &SessionID) {
        let failed = format!("SetOpenedByAgent: failed for session {terminal}");
        let (id, agent) = (terminal.to_string(), agent.clone());
        let set = move |files: &mut Files| {
            let query = "UPDATE sessions SET opened_by_agent = ? WHERE id = ?";
            files.home().exec(query, params![agent.as_str(), id])?;
            Ok(())
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }

    /// The agent that opened each open terminal, itself or from another terminal of its own. Terminals of the user are not there.
    pub async fn terminals_of_agents(&self) -> HashMap<SessionID, SessionID> {
        let read = |files: &Files| {
            let query = "SELECT id, opened_by_agent FROM sessions WHERE opened_by_agent != '' AND closed_at = ''";
            let mut found = HashMap::new();
            for conn in files.all() {
                found.extend(conn.all(query, [], |row| Ok((row.scalar(0)?, row.scalar(1)?)))?);
            }
            Ok(found)
        };
        self.0
            .or_log("TerminalsOfAgents: failed", self.0.read(read).await)
    }
}
