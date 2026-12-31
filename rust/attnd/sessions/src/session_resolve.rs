use attn_protocol::session_id;
use attn_rt::golang::text::equal_fold;

use attnd_base::sessions::session_resolve::{NotOneSession, SessionMatch};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// As `resolve_session`, and an open session's label names it too.
    pub async fn resolve_target_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession> {
        match self.resolve_session(named, profile).await {
            Err(NotOneSession::NotFound) => self.live_session_named(named, profile).await,
            found => found,
        }
    }

    /// As `resolve_target_session`, of the open sessions alone.
    pub async fn resolve_live_target_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession> {
        match self.resolve_live_session(named.trim(), profile).await {
            Err(NotOneSession::NotFound) => self.live_session_named(named, profile).await,
            found => found,
        }
    }

    pub async fn live_session_named(
        &self,
        name: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NotOneSession::NotFound);
        }
        let mut named = match profile {
            "" => {
                self.store
                    .across_profiles("resolve live session by name across profiles when unscoped")
                    .sessions("")
                    .await
            }
            profile => self.store.for_profile(profile).sessions("").await,
        };
        named.retain(|session| equal_fold(session.label.trim(), name));
        named.sort_by(|a, b| a.id.cmp(&b.id));
        match named.as_slice() {
            [] => Err(NotOneSession::NotFound),
            [only] => Ok(SessionMatch {
                id: only.id.as_str().to_owned(),
                profile: only.profile_id.to_string(),
            }),
            _ => Err(NotOneSession::SeveralNamed(named)),
        }
    }

    /// The session that a full id or enough of one names, of the profile when one is given.
    pub async fn resolve_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession> {
        let named = named.trim();
        if named.is_empty() {
            return Err(NotOneSession::NotFound);
        }
        let open = match profile {
            "" => {
                self.store
                    .across_profiles("resolve open session id across profiles when unscoped")
                    .session(named)
                    .await
            }
            profile => self.store.for_profile(profile).session(named).await,
        };
        if let Some(open) = open {
            return Ok(SessionMatch {
                id: open.id.into_inner(),
                profile: open.profile_id.into_inner(),
            });
        }
        let closed = match profile {
            "" => {
                self.store
                    .across_profiles("resolve closed session id across profiles when unscoped")
                    .session_ledger_entry(named)
                    .await
            }
            profile => {
                self.store
                    .for_profile(profile)
                    .session_ledger_entry(named)
                    .await
            }
        };
        if let Some(closed) = closed {
            return Ok(SessionMatch {
                id: closed.id.into_inner(),
                profile: closed.profile_id.into_inner(),
            });
        }
        match self.resolve_live_session(named, profile).await {
            Err(NotOneSession::NotFound) => {}
            found => return found,
        }
        let mut closed = match profile {
            "" => {
                self.store
                    .across_profiles("resolve closed session prefix across profiles when unscoped")
                    .closed_sessions_named(named, "", 2)
                    .await?
            }
            profile => {
                self.store
                    .for_profile(profile)
                    .closed_sessions_named(named, 2)
                    .await?
            }
        };
        match (closed.pop(), closed.is_empty()) {
            (None, _) => Err(NotOneSession::NotFound),
            (Some(only), true) => Ok(SessionMatch {
                id: only.id.into_inner(),
                profile: only.profile_id.into_inner(),
            }),
            (Some(_), false) => Err(NotOneSession::Ambiguous),
        }
    }

    pub async fn resolve_live_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession> {
        let named = named.strip_prefix("session:").unwrap_or(named);
        if named.is_empty() {
            return Err(NotOneSession::NotFound);
        }
        let mut open = match profile {
            "" => {
                self.store
                    .across_profiles("resolve live session id across profiles when unscoped")
                    .sessions("")
                    .await
            }
            profile => self.store.for_profile(profile).sessions("").await,
        };
        if !open.iter().any(|session| session.id.as_str() == named) {
            open.retain(|session| session_id::names(named, session.id.as_str()));
        } else {
            open.retain(|session| session.id.as_str() == named);
        }
        match (open.pop(), open.is_empty()) {
            (None, _) => Err(NotOneSession::NotFound),
            (Some(only), true) => Ok(SessionMatch {
                id: only.id.into_inner(),
                profile: only.profile_id.into_inner(),
            }),
            (Some(_), false) => Err(NotOneSession::Ambiguous),
        }
    }
}
