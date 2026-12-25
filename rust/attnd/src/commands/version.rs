//! What this build is.

use attn_foundation::buildinfo;
use serde::Serialize;

use super::{outprintln, print_json, short_sha};
use crate::isolation;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildJson<'a> {
    build_time: &'a str,
    channel: &'a str,
    dirty: bool,
    git_commit: &'a str,
    protocol_version: &'a str,
    snapshot_format: &'a str,
    source_fingerprint: &'a str,
    version: &'a str,
}

/// `args` are the words after `version`.
pub fn run(args: &[String]) {
    if args.first().is_some_and(|arg| arg == "--json") {
        return build_info_json(args);
    }
    let build = buildinfo::get();
    let dirty = if build.dirty { ", dirty" } else { "" };
    outprintln!(
        "{} ({}, {}{dirty})",
        build.version,
        build.channel,
        short_sha(&build.git_commit)
    );
}

pub fn bare(_: &[String]) {
    outprintln!("{}", buildinfo::get().version);
}

/// The instance this build is for, empty for none. `scripts/check-attnd-is-go.sh` asks before it lets an app pack this
/// program.
pub fn built_for(_: &[String]) {
    outprintln!("{}", isolation::BUILT_FOR.unwrap_or_default());
}

pub fn protocol_version(_: &[String]) {
    outprintln!("{}", attn_protocol::PROTOCOL_VERSION);
}

pub fn build_info_json(_: &[String]) {
    let build = buildinfo::get();
    print_json(&BuildJson {
        build_time: &build.build_time,
        channel: &build.channel,
        dirty: build.dirty,
        git_commit: &build.git_commit,
        protocol_version: attn_protocol::PROTOCOL_VERSION,
        snapshot_format: &build.snapshot_format,
        source_fingerprint: &build.source_fingerprint,
        version: &build.version,
    });
}
