use std::collections::HashMap;
use std::time::SystemTime;

use parking_lot::Mutex;

/// What attn did for the tenders of seeds since the daemon started.
#[derive(Default)]
pub struct TenderResumes(pub Mutex<Ledger>);

#[derive(Default)]
pub struct Ledger {
    pub stamps: HashMap<String, Vec<SystemTime>>,
    pub blocked: HashMap<String, String>,
    pub unreturned: HashMap<String, String>,
}

/// The note of a wait that ended, for the first prompt of the session that attn resumed.
pub struct TenderResume {
    pub seed: String,
    pub title: String,
    pub note: String,
    pub channel: bool,
}
