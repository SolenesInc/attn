use attn_foundation::command::HandlerError;
use attn_garden::crew;
use attn_protocol::{SessionID, session_id};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Resumes a closed session, and puts the member that it was of back into it first. Refused while that member is in
    /// another session.
    pub async fn resume_as_member<T>(
        &self,
        session: &SessionID,
        resume: impl Future<Output = Result<T, HandlerError>> + Send,
    ) -> Result<T, HandlerError> {
        let short = session_id::short(session.as_str());
        let key = self
            .store
            .session_member_key(session)
            .await
            .map_err(|err| {
                attnd_base::crew::failed(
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
            return Err(attnd_base::crew::retired_member_error(member).into());
        }
        let live_in = self.crew_live_session(member).await?.ok();
        if let Some(live_in) = &live_in
            && live_in != session
        {
            let name = &member.name;
            let live_in = session_id::short(live_in.as_str());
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
                    self.release_crew_binding_if_session(session.as_str()).await;
                }
                Err(err)
            }
        }
    }
}
