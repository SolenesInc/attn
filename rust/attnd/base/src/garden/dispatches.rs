use attn_documents::bot::Bot;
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

    /// The bot whose worker the session is: the nearest bot above it in its delegation chain.
    pub fn bot_of_worker<'a>(
        &self,
        session: &str,
        profile: &str,
        bots: &'a [Bot],
    ) -> Option<&'a Bot> {
        let chat_of = |id: &str| bots.iter().find(|bot| bot.session_id == *id);
        if chat_of(session).is_some() {
            return None;
        }
        let nearest = self.chain(session).iter().find_map(|above| chat_of(above));
        nearest.filter(|bot| bot.profile_id == profile)
    }

    /// The first session of the delegation chain that a session is in, which is itself when nobody sent it.
    pub fn root(&self, session: &str) -> SessionID {
        let last = self.chain(session).pop();
        last.unwrap_or_else(|| session.into())
    }
}
