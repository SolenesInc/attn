use serde::Deserialize;

use super::content::Files;
use super::model::{Catalog, Recipient};

pub const MANIFEST_VERSION: i64 = 1;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: i64,
    pub recipients: Vec<Recipient>,
    #[serde(default)]
    pub definitions_hash: String,
}

pub fn load_manifest(data: &str, sources: &Files) -> Result<Catalog, String> {
    Catalog::new(sources, parse_manifest(data)?.recipients)
}

pub fn parse_manifest(data: &str) -> Result<Manifest, String> {
    let manifest: Manifest =
        serde_json::from_str(data).map_err(|err| format!("invalid catalog manifest: {err}"))?;
    if manifest.version != MANIFEST_VERSION {
        return Err(format!(
            "unsupported catalog version {} (editor supports {MANIFEST_VERSION})",
            manifest.version
        ));
    }
    Ok(manifest)
}
