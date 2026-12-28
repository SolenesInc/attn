use attn_machine::jobs::Job;
use serde::{Deserialize, Serialize};

pub const KIND: &str = "document_conversion";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Conversion {
    pub profile: String,
    pub from: String,
    pub from_hash: String,
    pub to: String,
    pub to_hash: String,
}

pub fn profile_of(job: &Job) -> String {
    let conversion: Conversion = job.decode_payload().unwrap_or_default();
    conversion.profile
}
