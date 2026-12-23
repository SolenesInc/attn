use std::sync::LazyLock;

const fn or(value: Option<&'static str>, fallback: &'static str) -> &'static str {
    match value {
        Some(value) => value,
        None => fallback,
    }
}

const SLOT_SIZE: usize = 4096;
const MAGIC_LEN: usize = 32;
const HEADER: usize = MAGIC_LEN + 4;

/// The slot that `buildinfo.Patch` in Go rewrites inside a built executable: Go's magic, then the length and the
/// length-prefixed fields of an `Override`, in its order.
#[used]
static SLOT: [u8; SLOT_SIZE] = {
    let magic: [u8; MAGIC_LEN] = [
        0x61, 0x74, 0x74, 0x6e, 0x2d, 0x62, 0x75, 0x69, 0x6c, 0x64, 0x69, 0x6e, 0x66, 0x6f, 0x2d,
        0x73, 0x6c, 0x6f, 0x74, 0x2d, 0x76, 0x31, 0x3a, 0x9f, 0x2c, 0xd4, 0x71, 0x08, 0xe3, 0x55,
        0xb6, 0x1a,
    ];
    let mut slot = [0; SLOT_SIZE];
    let mut i = 0;
    while i < MAGIC_LEN {
        slot[i] = magic[i];
        i += 1;
    }
    slot
};

struct Build {
    version: String,
    source_fingerprint: String,
    snapshot_format: String,
}

fn patched(slot: &[u8; SLOT_SIZE]) -> Option<[String; 8]> {
    let n = u32::from_le_bytes(slot[MAGIC_LEN..HEADER].try_into().ok()?) as usize;
    if n == 0 || n > SLOT_SIZE - HEADER {
        return None;
    }
    let mut data = &slot[HEADER..HEADER + n];
    let mut fields: [String; 8] = Default::default();
    for field in &mut fields {
        let (len, rest) = data.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        if len > rest.len() {
            return None;
        }
        *field = String::from_utf8_lossy(&rest[..len]).into_owned();
        data = &rest[len..];
    }
    data.is_empty().then_some(fields)
}

static BUILD: LazyLock<Build> =
    LazyLock::new(
        || match patched(&unsafe { std::ptr::read_volatile(&raw const SLOT) }) {
            Some(
                [
                    version,
                    _channel,
                    _build_time,
                    source_fingerprint,
                    _git_commit,
                    snapshot_format,
                    ..,
                ],
            ) => Build {
                version,
                source_fingerprint,
                snapshot_format,
            },
            None => Build {
                version: or(option_env!("ATTN_VERSION"), "dev").to_string(),
                source_fingerprint: or(option_env!("ATTN_SOURCE_FINGERPRINT"), "unknown")
                    .to_string(),
                snapshot_format: or(option_env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT"), "unknown")
                    .to_string(),
            },
        },
    );

pub fn version() -> &'static str {
    &BUILD.version
}

pub fn source_fingerprint() -> &'static str {
    &BUILD.source_fingerprint
}

pub fn snapshot_format() -> &'static str {
    &BUILD.snapshot_format
}
