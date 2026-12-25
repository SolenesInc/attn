mod codec;
mod doc;
pub mod export;
mod import;
mod ops;

pub use codec::{
    FallbackReason, IdRepair, ParseOutcome, block_text, canonical_text, decode_block, decode_mark,
    marshal_canonical, parse_strict, parse_tolerant,
};
pub use doc::{Block, Doc, Mark, Page, Run, SCHEMA_VERSION};
pub use export::export_markdown;
pub use import::{coalesce_runs, import_blocks, import_markdown, split_frontmatter};
pub use ops::{
    BlockOp, Fields, JoinOp, OldText, OpError, apply_op, apply_ops, changed_span, clamped_index,
    collect_ids, collect_ordered_ids, decode_op, decode_ops_json, encode_ops_json, find_block,
    find_slot, text_offset, transform_ops,
};
