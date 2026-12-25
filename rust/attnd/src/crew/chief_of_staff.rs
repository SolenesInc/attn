use std::collections::HashMap;

use attn_protocol::SessionID;

use crate::daemon::Daemon;

impl Daemon {
    /// The session that was the Chief of each profile before Chiefs were members.
    pub(super) async fn legacy_profile_chiefs(&self) -> HashMap<String, String> {
        let chiefs = self.store.profile_chiefs().await;
        chiefs.unwrap_or_else(|err| {
            self.logf(&format!("read profile chiefs: {err}"));
            HashMap::new()
        })
    }

    /// The session that the Chief of each profile is in, by the profile.
    pub async fn profile_chiefs(&self) -> HashMap<String, SessionID> {
        let mut sessions = HashMap::new();
        for member in self.crew_members_to_find_chiefs().await {
            if member.chief && !member.retired && self.crew_binding_live(&member).await {
                sessions.insert(member.profile_id, member.binding_session);
            }
        }
        sessions
    }

    #[expect(dead_code, reason = "no agent asks who the Chief is yet")]
    pub async fn chief_of_profile(&self, profile: &str) -> Option<SessionID> {
        match profile {
            "" => None,
            _ => self.profile_chiefs().await.remove(profile),
        }
    }

    #[expect(dead_code, reason = "no agent asks who the Chief is yet")]
    pub async fn is_chief_of_staff_session(&self, session: &str) -> bool {
        let session = session.trim();
        if session.is_empty() {
            return false;
        }
        match self.store.session_profile_id(session).await {
            Ok(profile) => {
                let chief = self.chief_of_profile(&profile).await;
                chief.is_some_and(|chief| chief == session)
            }
            Err(_) => false,
        }
    }
}
