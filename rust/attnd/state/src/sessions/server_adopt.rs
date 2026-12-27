use std::collections::HashMap;

use attn_harness::harness::Adoption;
use attn_protocol::SessionID;
use parking_lot::Mutex;

/// The adoptions that the home has not answered, by the parent and the conversation.
#[derive(Default)]
pub struct PendingAdoptions(pub Mutex<HashMap<(SessionID, String), Adoption>>);
