use attn_foundation::command::{HandlerError, Refusal};
use attn_protocol::{Session, session_id};
use attn_rt::golang::quote;
use attn_store::StoreError;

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
            let (id, label) = (
                session_id::short(session.id.as_str()),
                quote(&session.label),
            );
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
