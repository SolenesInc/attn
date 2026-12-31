use std::collections::HashMap;
use std::time::SystemTime;

use attn_protocol::SessionID;
use attn_rt::golang;

use crate::error::Result;
use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    pub(crate) async fn record_session_focus(&self, id: &str, at: SystemTime) -> Result<()> {
        let id = id.to_string();
        let record = move |files: &mut Files| {
            files.home().exec(
                "INSERT INTO session_focus(session_id, focused_at) VALUES(?, ?) ON CONFLICT(session_id) DO UPDATE SET focused_at = excluded.focused_at",
                [&id, &golang::rfc3339_nano(at)],
            )?;
            Ok(())
        };
        self.0.locked(record).await
    }

    pub(crate) async fn session_focus_times(&self) -> Result<HashMap<SessionID, String>> {
        let query = "SELECT session_id, focused_at FROM session_focus";
        let read = move |files: &Files| {
            let rows = files
                .home()
                .all(query, [], |row| Ok((row.scalar(0)?, row.get(1)?)));
            Ok(rows?.into_iter().collect())
        };
        self.0.read(read).await
    }
}
