use std::sync::Arc;

use attn_chats::builtin::PluginHarnesses;
use attn_harness::harness::Harness;

pub struct Harnesses {
    pub builtin: Vec<Harness>,
    pub plugins: Arc<PluginHarnesses>,
}
