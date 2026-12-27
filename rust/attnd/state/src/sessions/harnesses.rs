use std::sync::Arc;

use attn_adapters::plugin;
use attn_harness::harness::Harness;

pub struct Harnesses {
    pub builtin: Vec<Harness>,
    pub plugins: Arc<plugin::Source>,
}
