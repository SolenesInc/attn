use attn_documents::attndoc::{BlockOp, Doc, EditError, apply_ops};
use attn_foundation::command::{
    CODE_INVALID_PATCH, CODE_PASSAGE_NOT_FOUND, CODE_PASSAGE_NOT_UNIQUE,
    CODE_RICH_BLOCK_DELETE_REFUSED, refuse,
};
use attn_garden::garden::{Seed, SeedBody};

use crate::documents::doc_backing::seed_backing_doc;
use crate::garden::error::{Error, Result};
use attnd_state::garden::seeds::Stamp;

pub fn edit_refused(seed: &str, err: EditError) -> Error {
    let refusal = match err {
        EditError::PassageNotFound => refuse(
            CODE_PASSAGE_NOT_FOUND,
            format!("passage not found in {seed}"),
        ),
        EditError::PassageNotUnique => refuse(
            CODE_PASSAGE_NOT_UNIQUE,
            format!("passage appears more than once in {seed}"),
        ),
        err @ EditError::RichBlockDeleteRefused(_) => {
            refuse(CODE_RICH_BLOCK_DELETE_REFUSED, err.to_string())
        }
        EditError::Op(err) => refuse(CODE_INVALID_PATCH, err.to_string()),
        err @ EditError::SectionNotFound(_) => return Error::Other(err.to_string()),
    };
    refusal.into()
}

/// What a body becomes.
pub enum Next {
    Markdown(String),
    Blocks { doc: Doc, committed: Vec<BlockOp> },
}

/// A seed whose body somebody edits, as it is now.
pub struct Editing {
    pub seed: Seed,
    pub stamp: Stamp,
    pub body: SeedBody,
    pub sha256: String,
}

impl Editing {
    pub fn blocks(&self, ops: Vec<BlockOp>) -> Result<Next> {
        let applied = apply_ops(&seed_backing_doc(&self.body), &ops);
        let (doc, committed) =
            applied.map_err(|err| edit_refused(&self.seed.id, EditError::Op(err)))?;
        Ok(Next::Blocks { doc, committed })
    }
}
