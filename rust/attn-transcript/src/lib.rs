//! The packages that build prompts and read the agents' transcripts, converted from Go one module for each package.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod activity;
pub mod attnskill;
pub mod classifier;
pub mod hooks;
pub mod prompts;
pub mod sessioncost;
pub mod transcript;

use attn_rt::gojson;
