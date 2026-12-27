use std::time::Duration;

use attn_documents::{attndoc, notebook};
use attn_garden::garden::SeedBody;

use crate::documents::annotations::file_document_uri;
use attnd_macros::methods;
use attnd_state::documents::doc_backing::DocBacking;

pub const CALL_LIMIT: Duration = Duration::from_secs(20);

pub enum DocWrite {
    Written { hash: String, version: i64 },
    Conflict,
}

pub fn is_tile_doc_not_found(message: &str) -> bool {
    message.contains("file not found:") || message.contains("no such file or directory")
}

pub fn seed_backing_doc(body: &SeedBody) -> attndoc::Doc {
    let mut doc = body.resolve_doc();
    if doc.blocks.is_empty() {
        doc.blocks = vec![attndoc::Block::new("b_01", "p")];
    }
    doc
}

pub fn seed_backing_canonical(body: &SeedBody) -> Result<String, String> {
    match &body.doc {
        Some(written) if !written.doc.blocks.is_empty() => Ok(written.json.clone()),
        _ => attndoc::marshal_canonical(&seed_backing_doc(body)),
    }
}

pub fn seed_backing_hash(body: &SeedBody) -> String {
    seed_backing_canonical(body).map_or_else(
        |_| String::new(),
        |canonical| notebook::hash(canonical.as_bytes()),
    )
}

#[methods]
impl DocBacking {
    /// The same document once the machine that has it goes by another id.
    pub fn rehosted(&self, old: &str, new: &str) -> Option<DocBacking> {
        let DocBacking::Remote {
            profile_id,
            host,
            path,
        } = self
        else {
            return None;
        };
        (host == old).then(|| DocBacking::Remote {
            profile_id: profile_id.clone(),
            host: new.to_owned(),
            path: path.clone(),
        })
    }

    pub fn key(&self) -> String {
        match self {
            DocBacking::Local { abs, .. } => abs.clone(),
            DocBacking::Remote { host, path, .. } => file_document_uri(host, path),
            DocBacking::Seed { seed_id, .. } => format!("attn://seed/{seed_id}"),
        }
    }

    pub fn display(&self) -> String {
        match self {
            DocBacking::Local {
                rel,
                notebook: true,
                ..
            } => rel.clone(),
            _ => self.path(),
        }
    }

    pub fn path(&self) -> String {
        match self {
            DocBacking::Local { abs, .. } => abs.clone(),
            DocBacking::Remote { path, .. } => path.clone(),
            DocBacking::Seed { seed_id, .. } => format!("seed:{seed_id}"),
        }
    }
}
