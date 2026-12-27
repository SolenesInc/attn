use std::collections::HashMap;

use attn_protocol::SessionID;
use attn_rt::bus::Event;

use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

/// How each session delegates, where that is not the default. No method here takes the store's lock.
impl Store {
    /// "" goes back to the default.
    pub async fn set_session_routing(
        &self,
        session: &str,
        routing: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let (session, routing) = (session.to_string(), routing.to_string());
        let set = move |files: &Files| {
            if routing.is_empty() {
                let query = "DELETE FROM session_routings WHERE session_id=?";
                return files.exec_with_facts(query, [&session], &facts).map(drop);
            }
            files.exec_with_facts(
                "INSERT INTO session_routings (session_id, routing) VALUES (?, ?) ON CONFLICT(session_id) DO UPDATE SET routing = excluded.routing",
                [&session, &routing],
                &facts,
            )?;
            Ok(())
        };
        self.0.unlocked_write(set).await
    }

    pub async fn session_routings(&self) -> Result<HashMap<SessionID, String>> {
        let query = "SELECT session_id, routing FROM session_routings";
        let read = move |home: &rusqlite::Connection| {
            let rows = home.all(query, [], |row| Ok((row.get(0)?, row.get(1)?)));
            Ok(rows?.into_iter().collect())
        };
        self.0.unlocked_read(read).await
    }
}
