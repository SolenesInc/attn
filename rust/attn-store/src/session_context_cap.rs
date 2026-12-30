use attn_rt::bus::Event;
use rusqlite::params;

use crate::files::Files;
use crate::store::Store;

impl Store {
    /// 0 takes the cap away. False for a session that is not open.
    pub(crate) async fn set_session_context_window_cap(
        &self,
        id: &str,
        cap: i64,
        facts: Vec<Event>,
    ) -> bool {
        let failed = format!("SetSessionContextWindowCap: failed for session {id}");
        let id = id.to_string();
        let set = move |files: &mut Files| {
            let query =
                "UPDATE sessions SET context_window_cap = ? WHERE id = ? AND closed_at = ''";
            Ok(files.exec_with_facts_if_changed(query, params![cap.max(0), id], &facts)? == 1)
        };
        self.0.or_log(failed, self.0.locked(set).await)
    }
}
