//! What this build is, written into the finished executable by `scripts/stamp-attnd`: a commit compiled in would build
//! every crate again.

use std::sync::LazyLock;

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

const SLOT_BYTES: usize = 4096;
const MAGIC_BYTES: usize = 32;

/// The same bytes as in Go's executable, so one tool patches both.
#[used]
static OVERRIDE_SLOT: [u8; SLOT_BYTES] = {
    let magic = *b"attn-buildinfo-slot-v1:\x9f\x2c\xd4\x71\x08\xe3\x55\xb6\x1a";
    let mut slot = [0; SLOT_BYTES];
    let mut at = 0;
    while at < MAGIC_BYTES {
        slot[at] = magic[at];
        at += 1;
    }
    slot
};

pub fn get() -> &'static BuildInfo {
    static BUILD: LazyLock<BuildInfo> = LazyLock::new(|| {
        // The compiler knows the bytes it wrote, not the ones that a patch put in their place.
        let slot = unsafe { std::ptr::read_volatile(&raw const OVERRIDE_SLOT) };
        let unstamped = [
            "dev",
            "unknown",
            "unknown",
            "unknown",
            "unknown",
            option_env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT").unwrap_or("unknown"),
            "https://github.com/SolenesInc/attn/releases/download",
            "",
        ];
        BuildInfo::of(patched(&slot).unwrap_or(unstamped.map(String::from)))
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

fn length(data: &[u8]) -> Option<(usize, &[u8])> {
    let (length, rest) = data.split_first_chunk()?;
    Some((u32::from_le_bytes(*length) as usize, rest))
}

/// None when nobody patched the slot, or its content is not eight whole values.
fn patched(slot: &[u8; SLOT_BYTES]) -> Option<[String; 8]> {
    let (size, data) = length(&slot[MAGIC_BYTES..])?;
    if size == 0 {
        return None;
    }
    let mut data = data.get(..size)?;
    let mut values: [String; 8] = Default::default();
    for value in &mut values {
        let (size, rest) = length(data)?;
        *value = String::from_utf8_lossy(rest.get(..size)?).into_owned();
        data = &rest[size..];
    }
    data.is_empty().then_some(values)
}
