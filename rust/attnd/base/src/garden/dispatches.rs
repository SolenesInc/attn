use attn_garden::garden::Execution;
use attn_protocol::SessionID;

use attnd_macros::methods;
use attnd_state::garden::dispatches::Dispatches;

/// The seed that a session was sent to and still works at, or the empty string.
pub fn active_crown(dispatch: &Execution) -> &str {
    match dispatch.superseded_by.trim() {
        "" => dispatch.crown.trim(),
        _ => "",
    }
}

#[methods]
impl Dispatches {
    fn above(&self, session: &str) -> Option<SessionID> {
        let party = self.dispatchers.get(session)?.party()?;
        party.as_session().map(SessionID::from)
    }

    /// The sessions above a delegate, with its own dispatcher first.
    pub fn chain(&self, delegate: &str) -> Vec<SessionID> {
        let mut chain: Vec<SessionID> = Vec::new();
        let mut next = self.above(delegate);
        while let Some(above) = next {
            if above == delegate || chain.contains(&above) {
                break;
            }
            next = self.above(&above);
            chain.push(above);
        }
        chain
    }

    /// The first session of the delegation chain that a session is in, which is itself when nobody sent it.
    pub fn root(&self, session: &str) -> SessionID {
        let last = self.chain(session).pop();
        last.unwrap_or_else(|| session.into())
    }
}
