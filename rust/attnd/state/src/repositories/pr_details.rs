use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use parking_lot::Mutex;

/// The reads of pull request details that are under way. An older read that ends after a newer one was stored is dropped.
#[derive(Default)]
pub struct PrDetailFetches(pub Mutex<Fetches>);

#[derive(Default)]
pub struct Fetches {
    pub started: u64,
    pub overlaps: HashMap<String, Overlap>,
}

#[derive(Default)]
pub struct Overlap {
    pub active: usize,
    /// The newest read that was stored. Held while a read is stored, so that two of one pull request take turns.
    pub accepted: Arc<tokio::sync::Mutex<u64>>,
}

/// The read of every pull request's details that a client's start asks for.
#[derive(Default)]
pub struct LaunchFetch(pub Mutex<Launch>);

#[derive(Default)]
pub struct Launch {
    pub running: bool,
    pub finished_at: Option<SystemTime>,
}
