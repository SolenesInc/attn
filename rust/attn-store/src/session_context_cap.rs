use rusqlite::params;

use crate::files::Files;
use crate::sql::Sql;
use crate::store::Store;

impl Store {
    /// 0 takes the cap away. False for a session that is not open.
    pub async fn set_session_context_window_cap(&self, id: &str, cap: i64) -> bool {
        let failed = format!("SetSessionContextWindowCap: failed for session {id}");
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let query =
                "UPDATE sessions SET context_window_cap = ? WHERE id = ? AND closed_at = ''";
            Ok(files.home().exec(query, params![cap.max(0), id])? == 1)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }
}
