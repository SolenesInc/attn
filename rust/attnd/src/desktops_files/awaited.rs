use std::time::SystemTime;

use attn_protocol::Session;
use attn_store::FileActivity;

use crate::daemon::Daemon;

impl Daemon {
    /// Forgets the cached files when they came from another home. No file is cached yet.
    pub async fn file_cache_belongs_to(&self, _: &str) {}
}

/// Files that agents send.
impl Daemon {
    pub async fn receive_sent_file(&self, _: &str, _: &str, _: Option<SystemTime>) {}

    pub async fn file_activity_profile_id(&self, session: &str) -> String {
        self.session_profile_owner(session).await
    }

    pub async fn sent_file_activity(
        &self,
        session: &str,
        host: &str,
        path: &str,
        at: Option<SystemTime>,
    ) -> FileActivity {
        FileActivity {
            profile_id: self.file_activity_profile_id(session).await,
            host: self.machine_id_of(host).await,
            path: path.into(),
            source: "sent".into(),
            session_id: session.into(),
            at: at.unwrap_or_else(attn_rt::golang::zero_time),
        }
    }
}

impl Daemon {
    /// Removes the pictures that were pasted into a session that closed. None is kept here yet.
    pub async fn forget_session_pictures(&self, _: &Session) {}

    /// Closes the surfaces that the session showed. None is shown yet.
    pub async fn close_session_surfaces(&self, _: &str) {}
}
