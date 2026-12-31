use attn_protocol::SessionID;

use crate::error::Result;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    /// The open terminals that run a command for the outpost and have not ended.
    pub async fn unfinished_outpost_terminals(&self, outpost: &str) -> Result<Vec<SessionID>> {
        let outpost = outpost.to_string();
        self.0
            .read(move |files| {
                Ok(files.home().scalar_column(
                    "SELECT s.id
 FROM sessions s LEFT JOIN session_exit_screens e ON e.session_id = s.id
 WHERE s.closed_at = '' AND s.command_terminal = 1 AND e.session_id IS NULL
 AND json_extract(s.launch_intent, '$.command.outpost_id') = ?",
                    [outpost],
                )?)
            })
            .await
    }
}
