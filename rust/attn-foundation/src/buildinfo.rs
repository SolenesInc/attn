//! What this build is, written into the finished executable by `scripts/stamp-build`: a commit compiled in would build
//! every crate again.

use std::sync::{LazyLock, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: String,
    pub channel: String,
    pub build_time: String,
    pub source_fingerprint: String,
    pub git_commit: String,
    pub snapshot_format: String,
    pub release_source: String,
    pub repository_path: String,
    /// Whether the source differs from the commit.
    pub dirty: bool,
}

#[used]
static OVERRIDE_SLOT: attn_stamp::Slot = attn_stamp::EMPTY;

static SNAPSHOT_FORMAT: OnceLock<&str> = OnceLock::new();

/// For the program itself, as the first thing it does. Were it compiled in here, a build with the format and one without
/// it would each build every crate again. A format that comes after somebody read it would have the daemon take its
/// running terminals for those of another format.
pub fn set_snapshot_format(format: &'static str) {
    if let Err(late) = SNAPSHOT_FORMAT.set(format) {
        panic!("the snapshot format {late} was set after it was read or set before");
    }
}

pub fn get() -> &'static BuildInfo {
    static BUILD: LazyLock<BuildInfo> = LazyLock::new(|| {
        let unstamped = [
            "dev",
            "unknown",
            "unknown",
            "unknown",
            "unknown",
            SNAPSHOT_FORMAT.get_or_init(|| "unknown"),
            "https://github.com/SolenesInc/attn/releases/download",
            "",
        ];
        BuildInfo::of(attn_stamp::values(&OVERRIDE_SLOT).unwrap_or(unstamped.map(String::from)))
    });
    &BUILD
}

impl BuildInfo {
    fn of(values: [String; 8]) -> BuildInfo {
        let [
            version,
            channel,
            build_time,
            source_fingerprint,
            git_commit,
            snapshot_format,
            release_source,
            repository_path,
        ] = values;
        BuildInfo {
            dirty: source_fingerprint.starts_with("tree:"),
            version,
            channel,
            build_time,
            source_fingerprint,
            git_commit,
            snapshot_format,
            release_source,
            repository_path,
        }
    }
}
