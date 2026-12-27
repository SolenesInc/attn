use std::collections::HashMap;

use parking_lot::Mutex;

/// The sessions whose cost was told within the window, and whether it grew since.
#[derive(Default)]
pub struct CostWindows {
    pub grew: Mutex<HashMap<String, bool>>,
}
