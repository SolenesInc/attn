use attn_foundation::config;
use attn_rt::golang::filepath;

use crate::daemon::websocket::normalize_ws_host;

pub const ARTIFACT_ID_PREFIX: &str = "art-";

pub const ARTIFACT_ADDRESS_START: &str = "attn://artifact/";

pub const POLICY: &str =
    "default-src data: blob: 'unsafe-inline' 'unsafe-eval'; form-action 'none'; base-uri 'none'";

pub fn artifacts_dir(id: &str) -> String {
    filepath::join(&[&config::data_dir(), "artifacts", id])
}

pub fn artifact_file(id: &str, sha: &str) -> String {
    filepath::join(&[&artifacts_dir(id), &format!("{sha}.html")])
}

/// A host name that an artifact answers: its own, or that of attn's page around it.
pub struct ArtifactHost {
    pub id: String,
    pub page: bool,
}

pub fn artifact_host(host: &str) -> Option<ArtifactHost> {
    let host = normalize_ws_host(host);
    let named = host.strip_suffix(".localhost")?;
    let (id, page) = match named.strip_prefix("attn.") {
        Some(id) => (id, true),
        None => (named, false),
    };
    let body = id.strip_prefix(ARTIFACT_ID_PREFIX)?;
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (!body.is_empty() && body.bytes().all(plain)).then(|| ArtifactHost {
        id: id.into(),
        page,
    })
}
