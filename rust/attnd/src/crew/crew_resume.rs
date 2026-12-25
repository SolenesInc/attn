use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::crew;
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::{SessionID, session_id};
use attn_rt::CancelCtx;

use crate::daemon::Daemon;

impl Daemon {
    /// Brings back the last session of the member when a restart of the machine cut it off. False when there is none, or it
    /// does not come back, and the member then starts a new one.
    #[expect(dead_code, reason = "no mail starts a member yet")]
    pub async fn revive_members_interrupted_session(self: &Arc<Self>, key: &str) -> bool {
        let latest = match self.store.member_latest_session(key).await {
            Ok(latest) => latest,
            Err(err) => {
                self.logf(&format!("crew: reading {key}'s latest session: {err}"));
                return false;
            }
        };
        let Some(session) = self.store.session(&latest).await else {
            return false;
        };
        if session.state != STATE_RECOVERABLE {
            return false;
        }
        self.await_harness(&CancelCtx::background(), &session.agent)
            .await;
        if !self.knows_harness(&session.agent) {
            return false;
        }
        if let Err(err) = self.revive_session(&latest, 80, 24).await {
            self.logf(&format!(
                "crew: reviving {key}'s interrupted session {latest} failed: {err}"
            ));
            return false;
        }
        true
    }

    /// Resumes a closed session, and puts the member that it was of back into it first. Refused while that member is in
    /// another session.
    #[expect(dead_code, reason = "no session is resumed yet")]
    pub async fn resume_as_member<T>(
        &self,
        session: &SessionID,
        resume: impl Future<Output = Result<T, HandlerError>> + Send,
    ) -> Result<T, HandlerError> {
        let short = session_id::short(session);
        let key = self
            .store
            .session_member_key(session)
            .await
            .map_err(|err| {
                super::failed(
                    &format!("read the crew member of session {short}"),
                    err.into(),
                )
            })?;
        if key.is_empty() {
            return resume.await;
        }
        let _starting = self.crew.starts.lock().await;
        let members = self.read_crew_members().await?.members;
        let Some(member) = crew::keyed(&key, &members) else {
            return resume.await;
        };
        if member.retired {
            return Err(super::retired_member_error(member).into());
        }
        let live_in = self.crew_live_session(member).await?.ok();
        if let Some(live_in) = &live_in
            && live_in != session
        {
            let name = &member.name;
            let live_in = session_id::short(live_in);
            return Err(format!("{name} is in session {live_in}; session {short} comes back only while {name} is between sessions").into());
        }
        self.claim_crew_binding(&member.id, session).await?;
        match resume.await {
            Ok(resumed) => {
                self.take_crew_exited_session(&member.id);
                self.record_member_session(&member.id, session).await;
                Ok(resumed)
            }
            Err(err) => {
                if live_in.is_none() {
                    self.release_crew_binding_if_session(session).await;
                }
                Err(err)
            }
        }
    }
}
