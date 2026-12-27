use std::collections::HashMap;

use attn_protocol::SessionID;
use parking_lot::Mutex;

/// The original of each fork that offers it.
#[derive(Default)]
pub struct ForkOffers(pub Mutex<HashMap<SessionID, SessionID>>);
