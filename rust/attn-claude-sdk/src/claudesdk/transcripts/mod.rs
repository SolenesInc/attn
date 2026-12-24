//! The Agent SDK's functions that read transcripts without Claude Code. Its contract is
//! docs/internal/sdk-contract/transcripts.md, and internal/sdkparity/corpus/transcripts holds the reference's answers.
//! Each reads files and blocks: call it through attn_rt::files.

mod entry;
mod fork;
mod rewrite;
mod stats;
mod stats_totals;
mod subagents;

pub use fork::*;
pub use stats::*;
pub use subagents::*;
