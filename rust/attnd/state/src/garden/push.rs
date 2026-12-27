use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::GardenClosedCounts;
use tokio::sync::Mutex;

/// The garden as a client has it. Whoever sends a client seeds holds it from the choice of what to send until that is
/// queued, so what is noted here is what the client gets, in that order.
#[derive(Default)]
pub struct ClientGarden(pub Arc<Mutex<Option<Arc<Held>>>>);

pub struct Held {
    pub profile_id: String,
    pub order: Vec<String>,
    pub prints: HashMap<String, [u8; 32]>,
    pub total: i64,
    pub closed_counts: Option<GardenClosedCounts>,
}
