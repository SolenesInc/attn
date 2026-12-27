use attn_garden::garden::{Ask, Seed, Verb};
use attn_protocol::{SeedClosedAsk, SeedNote};

use attnd_state::garden::seeds::Stamp;

/// A move that somebody asks for.
pub struct MoveAsked<'a> {
    pub id: &'a str,
    pub verb: Verb,
    pub ask: Ask,
    /// What a park adds to the log.
    pub comment: &'a str,
    /// The revision that the move was decided on, or None to move the seed as it is.
    pub expected: Option<i64>,
}

/// A seed after a move, and what the move did.
pub struct SeedMoved {
    pub seed: Seed,
    pub stamp: Stamp,
    pub moved: bool,
    pub noted: Option<SeedNote>,
    pub comment: Option<SeedNote>,
    pub audit: Option<SeedNote>,
    pub plot_emptied: Option<attn_protocol::Seed>,
    pub ring_recipients: Vec<String>,
    pub closed_asks: Vec<SeedClosedAsk>,
}
