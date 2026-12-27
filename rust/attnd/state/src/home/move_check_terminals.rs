use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use parking_lot::Mutex;

/// The shells that are to end, by their terminals, and why. One stays while its machine is out of reach.
#[derive(Default)]
pub struct MoveCheckTerminals {
    pub pending: Mutex<HashMap<String, String>>,
    pub unsettled: AtomicBool,
}
