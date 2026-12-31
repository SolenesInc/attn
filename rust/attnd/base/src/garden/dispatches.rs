use std::collections::HashMap;

use attn_documents::bot::Bot;
use attn_foundation::who::{Actor, Party};
use attn_garden::garden::Execution;
use attn_protocol::SessionID;
use attn_store::RoutineChat;

use attnd_macros::methods;
use attnd_state::garden::dispatches::Dispatches;

/// The seed that a session was sent to and still works at, or the empty string.
pub fn active_crown(dispatch: &Execution) -> &str {
    match dispatch.superseded_by.as_str().trim() {
        "" => dispatch.crown.trim(),
        _ => "",
    }
}

/// The bots, found by a chat that starts workers for them: their own, or one of a routine of theirs.
#[derive(Default)]
pub struct BotChats {
    bots: HashMap<String, Bot>,
    chats: HashMap<SessionID, String>,
}

impl BotChats {
    pub fn new(bots: Vec<Bot>, routines: Vec<RoutineChat>) -> BotChats {
        let of_routines = routines.into_iter().map(|chat| (chat.session, chat.bot));
        let own = bots
            .iter()
            .map(|bot| (SessionID::new(&bot.session_id), bot.id.clone()));
        BotChats {
            chats: of_routines.chain(own).collect(),
            bots: bots.into_iter().map(|bot| (bot.id.clone(), bot)).collect(),
        }
    }

    pub fn bot_of(&self, chat: &str) -> Option<&Bot> {
        self.bots.get(self.chats.get(chat)?)
    }

    pub fn has_own_chat(&self, session: &str) -> bool {
        self.bots.values().any(|bot| bot.session_id == *session)
    }
}

#[methods]
impl Dispatches {
    /// Who delegated to the session or started it.
    pub fn parent(&self, session: &str) -> Option<Actor> {
        let delegated = self.records.dispatchers.get(session).cloned();
        delegated.or_else(|| {
            let parent = self.started_by.get(session)?;
            Some(Party::session(parent.as_str()).actor())
        })
    }

    fn above(&self, session: &str) -> Option<SessionID> {
        let party = self.parent(session)?.party()?;
        party.as_session().map(SessionID::new)
    }

    /// The sessions above a session, with the one that sent or started it first.
    pub fn chain(&self, session: &str) -> Vec<SessionID> {
        let mut chain: Vec<SessionID> = Vec::new();
        let mut next = self.above(session);
        while let Some(above) = next {
            if above.as_str() == session || chain.contains(&above) {
                break;
            }
            next = self.above(above.as_str());
            chain.push(above);
        }
        chain
    }

    /// The bot whose worker the session is: the nearest one with a chat above it in its delegation chain.
    pub fn bot_of_worker<'a>(
        &self,
        session: &str,
        profile: &str,
        bots: &'a BotChats,
    ) -> Option<&'a Bot> {
        if bots.bot_of(session).is_some() {
            return None;
        }
        let chain = self.chain(session);
        let nearest = chain.iter().find_map(|above| bots.bot_of(above.as_str()));
        nearest.filter(|bot| bot.profile_id == profile)
    }

    /// Whether `above`, a bot or an agent, started the session, itself or through others.
    pub fn started(&self, above: &str, session: &str, profile: &str, bots: &BotChats) -> bool {
        let bot = self.bot_of_worker(session, profile, bots);
        bot.is_some_and(|bot| bot.id == above)
            || self
                .chain(session)
                .iter()
                .any(|sender| sender.as_str() == above)
    }

    /// The nearest chat of a bot or of its routine above the worker.
    pub fn chat_above(&self, worker: &str, bots: &BotChats) -> Option<SessionID> {
        let mut chain = self.chain(worker).into_iter();
        chain.find(|above| bots.bot_of(above.as_str()).is_some())
    }

    /// The first session of the delegation chain that a session is in, which is itself when nobody sent it.
    pub fn root(&self, session: &str) -> SessionID {
        let last = self.chain(session).pop();
        last.unwrap_or_else(|| SessionID::new(session))
    }
}
