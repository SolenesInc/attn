pub mod declarative;
pub mod harness_models;
pub mod registry;

use attn_machine::supervise::Supervisor;

use crate::plugins::declarative::Declared;
use crate::plugins::harness_models::ModelCatalogs;
use crate::plugins::registry::Registry;

pub struct Plugins {
    pub registry: Registry,
    pub supervisor: Supervisor,
    pub declared: Declared,
    pub models: ModelCatalogs,
    /// Held for the whole of an install, a restart or another change, which waits for other programs in the middle.
    pub actions: tokio::sync::Mutex<()>,
}
