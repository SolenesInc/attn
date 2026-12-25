use attn_foundation::command::{Caller, HandlerError};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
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
    /// Closes the surfaces that the session showed. None is shown yet.
    pub async fn close_session_surfaces(&self, _: &str) {}
}

impl Daemon {
    /// Go's callerPath, which also resolves a path from the folder of the caller. The caller is not asked for it yet, so only
    /// absolute paths are taken.
    pub async fn caller_path(
        &self,
        _ctx: &CancelCtx,
        _caller: &Caller,
        argument: &str,
        path: String,
    ) -> Result<String, HandlerError> {
        let absolute = filepath::is_abs(&path) || path == "~" || path.starts_with("~/");
        match path.is_empty() || absolute {
            true => Ok(path),
            false => Err(format!(
                "{{{argument}}} {path} cannot be resolved from your folder yet; pass an absolute path"
            ).into()),
        }
    }
}
