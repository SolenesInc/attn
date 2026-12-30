use std::sync::Arc;

use attn_rt::KeyedLocks;

use crate::modules::module_data::ModuleKey;

/// Per-module serialization: whatever changes a module waits for its turn, one at a time for that module.
#[derive(Default)]
pub struct ModuleTurns {
    pub turns: Arc<KeyedLocks<ModuleKey>>,
}
