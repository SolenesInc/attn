#![expect(
    deprecated,
    reason = "compatibility handler for legacy phone API versions"
)]

use attn_links::homegateway::{HomeGatewayChatBringBack, HomeGatewayChatRows, SubmitPrompt};

use crate::home_gateway_chat::chat_result;
use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::chat_result_unread;
use attnd_state::daemon::features::Features;

const CHAT_GO_BACK_UNTIL_API: i64 = 45;

const GOES_BACK_AS_BEFORE: &str = "This chat keeps every branch now. Update attn on this device to go back to an earlier message.";

pub(crate) fn register(f: &mut Features) {
    super::gateway::<CHAT_GO_BACK_UNTIL_API, _, _>(
        f,
        "chat_bring_back",
        chat_result_unread,
        |_, conn, asked| async move {
            let HomeGatewayChatBringBack { request_id, .. } = asked;
            conn.send(&chat_result(request_id, Err(GOES_BACK_AS_BEFORE)))
                .await
        },
    );
}

pub(crate) const fn retired_error() -> &'static str {
    super::until::<CHAT_GO_BACK_UNTIL_API>();
    GOES_BACK_AS_BEFORE
}

pub(crate) fn has_retired_aside(asked: &HomeGatewayChatRows) -> bool {
    super::until::<CHAT_GO_BACK_UNTIL_API>();
    asked.aside.is_some()
}

pub(crate) fn has_retired_back_to(asked: &SubmitPrompt) -> bool {
    super::until::<CHAT_GO_BACK_UNTIL_API>();
    asked.back_to.is_some() && asked.place.is_none()
}
