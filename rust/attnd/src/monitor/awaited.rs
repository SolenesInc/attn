use attn_harness::harness::{Kind, ModelChoice};

use crate::daemon::Daemon;

pub const MODEL_CALLS_RUNNING_TRIPWIRE: usize = 8;

pub struct AdmittedModelCall;

impl Daemon {
    pub fn admit_model_call(&self) -> Option<AdmittedModelCall> {
        Some(AdmittedModelCall)
    }

    pub fn terminal_tier_facts(&self, harness: &str, tier: &str) -> ModelChoice {
        let facts = self.facts_or_none(harness, Kind::Terminal);
        facts.tiers.get(tier).cloned().unwrap_or_default()
    }
}
