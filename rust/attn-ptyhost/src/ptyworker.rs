//! What attn and the process that holds a terminal say to each other, and the record that such a process leaves.

mod protocol;
mod reap;
mod registry;

pub use protocol::*;
pub use reap::{
    ReapOutcome, ReapResult, process_has_arg, reap_data_dir, record_paths, registry_paths,
    started_registry_path,
};
pub use registry::{RegistryEntry, read_registry, write_registry_atomic};
