use std::sync::Arc;

use attn_harness::RawJson;
use attn_harness::harness::Card;
use attn_protocol::{ChatPlaceMessage, ChatPlaceResult};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, golang};

use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::place_chat_card);
}

impl Daemon {
    async fn place_chat_card(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPlaceMessage,
    ) -> Result<ChatPlaceResult, PartError> {
        let chat = self.chat_of(&m.session_id).await?;
        let subject = match &m.subject {
            Some(subject) => RawJson::new(golang::json(subject)?),
            None => RawJson::default(),
        };
        let card = Card {
            key: m.key.unwrap_or_default(),
            module: m.module,
            screen: m.screen,
            subject,
            text: m.text,
        };
        let id = chat.place(&ctx, &m.session_id, card).await?;
        Ok(ChatPlaceResult { id })
    }
}
