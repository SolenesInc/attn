use std::collections::HashMap;

use attn_harness::harness::StartedConversation;
use attn_protocol::SessionID;
use parking_lot::Mutex;

/// The started conversations that the home has not answered, by the parent and the conversation.
#[derive(Default)]
pub struct PendingStarts(pub Mutex<HashMap<(SessionID, String), StartedConversation>>);
