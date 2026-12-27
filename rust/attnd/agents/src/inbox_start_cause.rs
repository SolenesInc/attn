//! Why a session was started for its mail, in the words of its first prompt.

use attn_foundation::command::HandlerError;
use attn_foundation::who::{Actor, Address};
use attn_garden::inbox::{
    AUTOMATION_MESSAGE, MAX_ATTEMPTS, NOTICE, PEER_MESSAGE, SEED_UPDATE, users_voice,
};
use attn_store::InboxDelivery;
use attn_transcript::prompts::render_text;

use crate::agent_inbox::mailbox_item_content;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Tripwire: of 651 production inbox attempts from 2026-08-11 to 2026-11-04, 649 covered at most 6 items.
const START_CAUSE_LIST_LIMIT: usize = 8;

#[methods]
impl Daemon {
    /// Empty when the user's own words wait, which are the first prompt themselves.
    pub async fn inbox_start_cause(&self, of: &Address) -> Result<String, HandlerError> {
        let deliveries = self.store.unread_inbox_deliveries(vec![of.clone()]).await?;
        let tools = self.address_carries_agent_tools(of).await;
        let mut lines = Vec::new();
        let mut unlisted = 0;
        for delivery in &deliveries {
            if users_voice(&delivery.item.item.kind, delivery.peer.as_ref()) {
                return Ok(String::new());
            }
            if delivery.item.attempts >= MAX_ATTEMPTS as i64 {
                continue;
            }
            let line = self.start_cause_line(delivery, tools).await;
            if line.is_empty() || lines.len() == START_CAUSE_LIST_LIMIT {
                unlisted += 1;
            } else {
                lines.push(format!("- {line}"));
            }
        }
        if !lines.is_empty() && unlisted > 0 {
            let count = [("count", &unlisted.to_string()[..])];
            let more = render_text("session", "start-cause-more", &count);
            lines.push(format!("- {more}"));
        }
        Ok(lines.join("\n"))
    }

    async fn start_cause_line(&self, delivery: &InboxDelivery, tools: bool) -> String {
        let item = &delivery.item.item;
        match &item.kind[..] {
            SEED_UPDATE => mailbox_item_content(delivery, tools),
            NOTICE => item.hint.clone(),
            AUTOMATION_MESSAGE => {
                let definition = [("definition", &item.hint[..])];
                render_text("session", "start-cause-automation", &definition)
            }
            PEER_MESSAGE => match &delivery.peer {
                Some(peer) => {
                    let sender = self.peer_sender_name(peer.sender.as_ref()).await;
                    let sender = [("sender", &sender[..])];
                    render_text("session", "start-cause-message", &sender)
                }
                None => String::new(),
            },
            _ => String::new(),
        }
    }

    pub async fn peer_sender_name(&self, sender: Option<&Actor>) -> String {
        const ANOTHER: &str = "another agent";
        let Some(sender) = sender else {
            return ANOTHER.into();
        };
        let party = sender.party();
        match party.as_ref().and_then(|party| party.as_session()) {
            Some(session) => self.launch_requester(session, ANOTHER).await,
            None => self.actor_name(Some(sender)).await,
        }
    }
}
