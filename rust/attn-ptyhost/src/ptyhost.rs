//! The program that holds every terminal of a daemon: its protocol, its records, and the copies of it that attn keeps.

mod artifacts;
mod protocol;
mod reap;
mod registry;

pub use artifacts::{
    Artifact, ArtifactEnvironment, ArtifactReceipt, ImportError, KeptArtifact, artifact_path,
    artifacts_dir, hash_artifact, import_artifact, read_artifact_receipt, remove_artifact,
    stored_artifact, stored_artifact_ids, write_artifact_receipt,
};
pub use protocol::*;
pub use reap::{host_registry_paths, reap_data_dir, running_host_pids};
pub use registry::*;
