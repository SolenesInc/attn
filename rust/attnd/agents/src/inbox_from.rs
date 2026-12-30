//! What a ring is about, for the chat that shows it.

use attn_garden::inbox::{Item, Message, NOTICE, SEED_UPDATE};
use attn_protocol::ChatFrom;
use attn_store::InboxDelivery;

use crate::prelude::*;
use attnd_base::agents::inbox_from::ASK_COMMAND_SOURCE;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const KIND_SESSION: &str = "session";

const KIND_SEED: &str = "seed";

const KIND_ASK: &str = "ask";

const ASK_WITHDRAWN_SOURCE: &str = "ask-withdrawn";

const ASK_DEFAULT_KEY: &str = "ask-default/";

const PULL_REQUEST_WATCH_HINT: &str = "pull request update";

#[methods]
impl Daemon {
    /// The newest thing that a recipient has not read.
    pub async fn ring_from(&self, untyped: &[&InboxDelivery]) -> Option<ChatFrom> {
        let newest = untyped.last()?;
        let item = &newest.item.item;
        if let Some(peer) = &newest.peer {
            return Some(self.peer_as_from(peer).await);
        }
        if item.kind == SEED_UPDATE {
            return Some(self.seed_as_from(&item.source).await);
        }
        if let Some(ask) = ask_of_notice(item) {
            return Some(self.ask_as_from(ask).await);
        }
        let seed = item.to.as_tender_of()?;
        let about_seed =
            item.kind == NOTICE && item.hint != PULL_REQUEST_WATCH_HINT && item.notice.is_none();
        match about_seed {
            true => Some(self.seed_as_from(seed).await),
            false => None,
        }
    }

    pub async fn peer_as_from(&self, message: &Message) -> ChatFrom {
        let name = self.peer_sender_name(message.sender.as_ref()).await;
        let sender = message.sender.as_ref().and_then(|sender| sender.party());
        let sender = sender.as_ref();
        let session = match sender.and_then(|sender| sender.as_member()) {
            Some(member) => match self.crew_session_bound_to(member.as_str()).await {
                Ok(session) => session,
                Err(err) => {
                    self.logf(&format!("inbox: the session of {name}: {err}"));
                    None
                }
            },
            None => sender
                .and_then(|sender| sender.as_session())
                .map(Into::into),
        };
        ChatFrom {
            kind: KIND_SESSION.into(),
            name,
            id: session.clone(),
            session,
        }
    }

    pub async fn seed_as_from(&self, id: &str) -> ChatFrom {
        let seed = self.read_seed(id).await.ok();
        named(KIND_SEED, id, seed.map(|(seed, _)| seed.title))
    }

    async fn ask_as_from(&self, id: &str) -> ChatFrom {
        let ask = self
            .store
            .across_profiles("reads the ask subject to label an inbox notification")
            .get_ask(id)
            .await
            .ok();
        named(KIND_ASK, id, ask.map(|ask| ask.subject))
    }
}

fn named(kind: &str, id: &str, name: Option<String>) -> ChatFrom {
    ChatFrom {
        kind: kind.into(),
        id: Some(id.into()),
        name: name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.into()),
        session: None,
    }
}

fn ask_of_notice(item: &Item) -> Option<&str> {
    if let Some(id) = item.source.strip_prefix(ASK_COMMAND_SOURCE) {
        return Some(id);
    }
    if item.source == ASK_WITHDRAWN_SOURCE {
        return Some(&item.key);
    }
    item.key.strip_prefix(ASK_DEFAULT_KEY)
}
