use attn_protocol::SessionDelegationRole;

use crate::daemon::Daemon;

/// The roles of delegated sessions.
impl Daemon {
    pub async fn session_delegation_role(&self, session: &str) -> Option<SessionDelegationRole> {
        let mut roles = self
            .store
            .session_delegation_roles()
            .await
            .unwrap_or_default();
        roles.remove(session)
    }
}
