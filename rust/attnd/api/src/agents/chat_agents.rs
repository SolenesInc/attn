use std::sync::{Arc, Weak};

use attn_chats::chat::Deps;

use crate::prelude::*;
use attnd_state::daemon::Daemon;

/// What the chats of a harness open once one of them needs it.
pub fn chats(d: &Weak<Daemon>) -> Deps {
    let (hosts, log) = (d.clone(), d.clone());
    let running = |d: &Weak<Daemon>| d.upgrade().expect("a chat runs while its daemon does");
    Deps::new(
        Arc::new(move || {
            let d = running(&hosts);
            Box::pin(async move { Ok(d.chat_hosts()) })
        }),
        Arc::new(move || {
            let d = running(&log);
            Box::pin(async move { d.open_chat_log().await })
        }),
    )
}
