use attn_documents::bot::Version;
use attn_protocol::BotVersion;

pub fn versions_wire(versions: Vec<Version>) -> Vec<BotVersion> {
    let wire = |version: Version| BotVersion {
        what: version.what,
        version: version.version,
        title: version.title,
        text: version.text,
        restored_from: version.restored_from,
        saved_at: version.saved_at,
    };
    versions.into_iter().map(wire).collect()
}
