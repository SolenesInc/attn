use std::collections::BTreeMap;

use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;
use serde_json::Value;

use super::{ID, Logo, SkillDirs};
use crate::{Error, RawJson};

/// An agent that a plugin registered.
#[derive(Clone, Default)]
pub struct PluginDriver {
    pub plugin: String,
    pub agent: ID,
    pub display_name: String,
    pub logo: Logo,
    pub capabilities: BTreeMap<String, bool>,
    pub skill_dirs: Option<SkillDirs>,
}

pub trait PluginHost: Send + Sync {
    fn drivers(&self) -> Vec<PluginDriver>;

    fn driver(&self, agent: &str) -> Option<PluginDriver>;

    fn health(&self, plugin: &str) -> PluginHealth;

    /// Gives the JSON of the plugin's result.
    fn call<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        plugin: &'a str,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<RawJson, Error>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginHealth {
    pub status: String,
    pub detail: String,
    pub connected: bool,
}
