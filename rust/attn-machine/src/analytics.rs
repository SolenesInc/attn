//! The records that attn's analytics ship: their form, and what is taken out of them first. Nothing here sends them.

mod derived;
mod envelope;
mod fields;
mod ingest;
mod redact;

pub use derived::{DERIVED_FIELDS, Derived, Launch, RepoTraits, SessionTraits, props};
pub use envelope::{Batch, MACHINE_STREAM_LIKE, Record, Stream, write_batch};
pub use fields::{CLI_FIELDS, RUN_FIELDS, app_fields, bus_fields, sample_fields};
pub use ingest::{Accepted, Refusal, RefusalError, Registration, UNKNOWN_INSTALL};
pub use redact::{Field, Fields, hash_subject, redact};

use attn_foundation::buildinfo;
pub use attn_protocol::AnalyticsBuild as Build;

pub const VENT_TEXT_LIMIT: usize = 16 << 10;
pub const RECORD_LINE_LIMIT: usize = 64 << 10;

pub fn current_build() -> Build {
    let build = buildinfo::get();
    Build {
        version: build.version.clone(),
        commit: build.git_commit.clone(),
        channel: build.channel.clone(),
        build_time: build.build_time.clone(),
        fingerprint: build.source_fingerprint.clone(),
        protocol: attn_protocol::PROTOCOL_VERSION.into(),
        os: crate::GO_OS.into(),
        arch: crate::GO_ARCH.into(),
        dirty: build.dirty,
        ..Build::default()
    }
}
