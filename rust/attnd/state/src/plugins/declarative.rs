use std::collections::BTreeMap;

use attn_harness::harness::McpServer;
use attn_modules::plugins::Manifest;
use attn_transcript::attnskill::PluginSkill;
use parking_lot::RwLock;

/// What the enabled plugins declare in their manifests.
#[derive(Default)]
pub struct Declared(pub RwLock<Contents>);

#[derive(Default)]
pub struct Contents {
    /// The plugin that provides each module.
    pub modules: BTreeMap<String, Manifest>,
    pub skills: Vec<PluginSkill>,
    pub mcp_servers: Vec<McpServer>,
}
