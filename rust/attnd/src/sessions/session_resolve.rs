use attn_foundation::command::{HandlerError, Refusal};
use attn_protocol::{Session, session_id};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use attn_store::StoreError;

use crate::daemon::Daemon;

/// The one session that a name means, open or closed.
#[derive(Debug)]
pub struct SessionMatch {
    pub id: String,
    pub profile: String,
}

#[derive(Debug)]
pub enum NotOneSession {
    NotFound,
    Ambiguous,
    /// Every session whose label the name is, in the order of their ids.
    SeveralNamed(Vec<Session>),
    Failed(StoreError),
}

impl From<StoreError> for NotOneSession {
    fn from(err: StoreError) -> NotOneSession {
        NotOneSession::Failed(err)
    }
}

impl NotOneSession {
    /// What a caller reads who named a session. `unknown` says that no session goes by the name.
    pub fn refusal(self, named: &str, unknown: Refusal) -> HandlerError {
        let message = match self {
            NotOneSession::NotFound => return unknown.into(),
            NotOneSession::Failed(err) => return err.into(),
            NotOneSession::SeveralNamed(sessions) => several_named(named, &sessions),
            NotOneSession::Ambiguous => format!(
                "{} matches more than one session; give more of the full id",
                quote(named)
            ),
        };
        let ambiguous = Refusal {
            code: "ambiguous_session".into(),
            message,
            ..Refusal::default()
        };
        ambiguous.into()
    }
}

/// Says which sessions a name could mean, for a refusal.
pub fn several_named(name: &str, sessions: &[Session]) -> String {
    let candidates: Vec<String> = sessions
        .iter()
        .map(|session| {
            let (id, label) = (session_id::short(&session.id), quote(&session.label));
            format!("{id} {label} ({}, {})", session.agent, session.state)
        })
        .collect();
    format!(
        "{} names {} live sessions: {}; pass the id of the one you mean",
        quote(name.trim()),
        sessions.len(),
        candidates.join(", ")
    )
}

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
            "" => self.store.sessions("").await,
            profile => self.store.sessions_of_profile(profile, "").await,
        };
        named.retain(|session| equal_fold(session.label.trim(), name));
        named.sort_by(|a, b| a.id.cmp(&b.id));
        match named.as_slice() {
            [] => Err(NotOneSession::NotFound),
            [only] => Ok(SessionMatch {
                id: only.id.clone(),
                profile: only.profile_id.clone(),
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
        let in_scope = |of: &str| profile.is_empty() || of == profile;
        if let Some(open) = self.store.session(named).await
            && in_scope(&open.profile_id)
        {
            return Ok(SessionMatch {
                id: open.id,
                profile: open.profile_id,
            });
        }
        if let Some(closed) = self.store.session_ledger_entry(named).await
            && in_scope(&closed.profile_id)
        {
            return Ok(SessionMatch {
                id: closed.id,
                profile: closed.profile_id,
            });
        }
        match self.resolve_live_session(named, profile).await {
            Err(NotOneSession::NotFound) => {}
            found => return found,
        }
        let mut closed = self.store.closed_sessions_named(named, profile, 2).await?;
        match (closed.pop(), closed.is_empty()) {
            (None, _) => Err(NotOneSession::NotFound),
            (Some(only), true) => Ok(SessionMatch {
                id: only.id,
                profile: only.profile_id,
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
        let mut open = self.store.sessions("").await;
        open.retain(|session| profile.is_empty() || session.profile_id == profile);
        if !open.iter().any(|session| session.id == named) {
            open.retain(|session| session_id::names(named, &session.id));
        } else {
            open.retain(|session| session.id == named);
        }
        match (open.pop(), open.is_empty()) {
            (None, _) => Err(NotOneSession::NotFound),
            (Some(only), true) => Ok(SessionMatch {
                id: only.id,
                profile: only.profile_id,
            }),
            (Some(_), false) => Err(NotOneSession::Ambiguous),
        }
    }
}
