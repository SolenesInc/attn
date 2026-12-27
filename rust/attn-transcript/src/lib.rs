//! What builds prompts and reads the agents' transcripts.

pub mod activity;
pub mod attnskill;
pub mod classifier;
pub mod hooks;
pub mod prompts;
pub mod sessioncost;
pub mod transcript;

use attn_rt::gojson;
