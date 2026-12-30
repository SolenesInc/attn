//! What a ring types into a session: the user's own words, a colleague's message, or the note that mail waits.

use attn_asks::ask::follow_up_to_bot;
use attn_foundation::command::HandlerError;
use attn_foundation::who::Address;
use attn_garden::inbox::{
    AUTHORIZATION, Item, Message, PEER_MESSAGE, QUICK_CAPTURE, quick_capture_text, users_voice,
};
use attn_harness::harness::Voice;
use attn_protocol::{ChatFrom, PeerTurn, SupervisorNotice};
use attn_session_monitor::Placement;
use attn_store::InboxDelivery;
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const ASK_ANSWERED_KEY: &str = "ask-answered/";

const ASK_FOLLOW_UP_KEY: &str = "ask-follow-up/";

#[derive(Default)]
pub struct InboxPaste {
    pub text: String,
    /// The items whose own text it types.
    pub typed: Vec<String>,
    pub captures: Vec<String>,
    pub authorized_seeds: Vec<String>,
    /// The messages that were meant for a turn that is over.
    pub lapsed_turns: Vec<String>,
    /// Whether it says that mail waits.
    pub notified: bool,
    pub prompt_ready: bool,
    pub user_words: bool,
    pub turn: Option<PeerTurn>,
    pub notice: Option<SupervisorNotice>,
    pub from: Option<ChatFrom>,
    pub ask: String,
    /// What the chat shows, when the agent reads more than the user wrote.
    pub shown: String,
}

impl InboxPaste {
    pub fn voice(&self) -> Voice {
        match self.user_words {
            true => Voice::User,
            false => Voice::Attn,
        }
    }

    pub fn when(&self) -> Placement {
        match self.notified || self.prompt_ready {
            true => Placement::WhenPromptReady,
            false => Placement::WhenWorkingOrPromptReady,
        }
    }
}

/// How a session takes a paste now.
#[derive(Clone, Copy)]
pub struct Taking {
    /// Whether the note that mail waits may be typed.
    pub bell: bool,
    pub working: bool,
    /// Whether the session's agent calls attn's commands as tools.
    pub tools: bool,
}

pub fn inbox_ring_text(tools: bool) -> String {
    let tools = [("agent_tools", &tools.to_string()[..])];
    render_text("session", "inbox-notification", &tools)
}

#[methods]
impl Daemon {
    pub async fn inbox_paste(
        &self,
        addresses: Vec<Address>,
        profile: &str,
        taking: Taking,
    ) -> Result<InboxPaste, HandlerError> {
        let deliveries = self.store.unread_inbox_deliveries(addresses).await?;
        let mut lapsed_turns = Vec::new();
        for delivery in &deliveries {
            let Some(peer) = delivery.peer.as_ref().filter(|peer| !peer.turn.is_empty()) else {
                continue;
            };
            let item = delivery.item.item.id.clone();
            if taking.working {
                return Ok(self.peer_paste(item, peer, taking.tools).await);
            }
            lapsed_turns.push(item);
        }
        let mut paste = InboxPaste {
            lapsed_turns,
            ..InboxPaste::default()
        };
        let mut texts = Vec::new();
        let mut untyped = Vec::new();
        for delivery in &deliveries {
            let item = &delivery.item.item;
            let answered = item.key.strip_prefix(ASK_ANSWERED_KEY);
            let follows_up = item.key.starts_with(ASK_FOLLOW_UP_KEY);
            if (answered.is_some() || follows_up) && !paste.typed.is_empty() {
                break;
            }
            if answered.is_some() || follows_up {
                let alone = InboxPaste {
                    typed: vec![item.id.clone()],
                    user_words: true,
                    lapsed_turns: paste.lapsed_turns,
                    ..InboxPaste::default()
                };
                return Ok(match answered {
                    Some(ask) => InboxPaste {
                        text: item.text.clone(),
                        ask: ask.into(),
                        ..alone
                    },
                    None => InboxPaste {
                        text: self.follow_up_to_bot(profile, item).await?,
                        shown: item.text.clone(),
                        ..alone
                    },
                });
            }
            if !users_voice(&item.kind, delivery.peer.as_ref()) {
                untyped.push(delivery);
                continue;
            }
            texts.push(self.users_text(delivery, profile).await?);
            match &item.kind[..] {
                QUICK_CAPTURE => paste.captures.push(item.source.clone()),
                AUTHORIZATION => paste.authorized_seeds.push(item.source.clone()),
                _ => {}
            }
            paste.typed.push(item.id.clone());
        }
        paste.notified = taking.bell && !untyped.is_empty() && paste.typed.is_empty();
        if paste.notified {
            texts.push(inbox_ring_text(taking.tools));
            paste.notice = only_supervisor_notices(&deliveries);
            paste.from = self.ring_from(&untyped).await;
        }
        paste.text = texts.join("\n\n");
        paste.user_words = !paste.typed.is_empty();
        Ok(paste)
    }

    async fn users_text(
        &self,
        delivery: &InboxDelivery,
        profile: &str,
    ) -> Result<String, HandlerError> {
        let item = &delivery.item.item;
        Ok(match (&item.kind[..], &delivery.peer) {
            (QUICK_CAPTURE, _) => {
                let record = self
                    .store
                    .for_profile(profile)
                    .quick_capture(&item.source)
                    .await;
                let record =
                    record.map_err(|err| format!("quick capture {}: {err}", item.source))?;
                quick_capture_text(&item.text, record.module.as_deref(), &record.attachments)
            }
            (PEER_MESSAGE, Some(peer)) => peer.body.clone(),
            _ => item.text.clone(),
        })
    }

    async fn follow_up_to_bot(&self, profile: &str, item: &Item) -> Result<String, HandlerError> {
        let asked = self.store.for_profile(profile).get_ask(&item.source).await;
        let asked = asked.map_err(|err| {
            format!(
                "the ask {} that the user followed up on: {err}",
                item.source
            )
        })?;
        Ok(follow_up_to_bot(&asked.subject, &item.text)?)
    }

    async fn peer_paste(&self, item: String, message: &Message, tools: bool) -> InboxPaste {
        let mut paste = InboxPaste {
            text: message.body.clone(),
            typed: vec![item],
            user_words: users_voice(PEER_MESSAGE, Some(message)),
            turn: Some(message.turn.clone()),
            ..InboxPaste::default()
        };
        if !paste.user_words {
            paste.text = self.peer_ring_text(message, tools).await;
            paste.from = Some(self.peer_as_from(message).await);
        }
        paste
    }
}

/// The newest notice, when nothing else waits.
fn only_supervisor_notices(deliveries: &[InboxDelivery]) -> Option<SupervisorNotice> {
    let notices: Option<Vec<_>> = deliveries
        .iter()
        .map(|delivery| delivery.item.item.notice.as_ref())
        .collect();
    notices?.pop().cloned()
}
