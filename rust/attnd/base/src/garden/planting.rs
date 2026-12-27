use attn_garden::garden::Check;

use crate::garden::beds::PlantedFrom;
use crate::garden::read::GardenRead;

/// A seed to plant. Its plot is in `from`.
#[derive(Debug, Clone, Default)]
pub struct NewSeed {
    pub title: String,
    pub body: String,
    pub checks: Vec<Check>,
    pub discovered_from: String,
    pub from: PlantedFrom,
}

/// A seed as it was planted, and the garden with it.
pub struct Planted {
    pub seed: attn_protocol::Seed,
    pub read: GardenRead,
}
