use std::sync::LazyLock;

#[used]
static SLOT: attn_stamp::Slot = attn_stamp::EMPTY;

pub(crate) struct Stamp {
    version: String,
    time: String,
    source_fingerprint: String,
    commit: String,
    pub(crate) instance: String,
    pub(crate) ws_port: String,
    pub(crate) bundle_id: String,
}

/// What `scripts/stamp-build` wrote into this app. None in a build that nobody stamped, such as a test.
pub(crate) fn stamp() -> Option<&'static Stamp> {
    static STAMP: LazyLock<Option<Stamp>> = LazyLock::new(|| {
        let [
            version,
            time,
            source_fingerprint,
            commit,
            instance,
            ws_port,
            bundle_id,
        ] = attn_stamp::values(&SLOT)?;
        Some(Stamp {
            version,
            time,
            source_fingerprint,
            commit,
            instance,
            ws_port,
            bundle_id,
        })
    });
    STAMP.as_ref()
}

pub(crate) fn version() -> &'static str {
    stamp().map_or("unknown", |stamp| &stamp.version)
}

pub(crate) fn commit() -> &'static str {
    stamp().map_or("unknown", |stamp| &stamp.commit)
}

pub(crate) fn time() -> &'static str {
    stamp().map_or("unknown", |stamp| &stamp.time)
}

pub(crate) fn source_fingerprint() -> &'static str {
    stamp().map_or("unknown", |stamp| &stamp.source_fingerprint)
}
