//! attn's port of the Claude Agent SDK: the contract that the TypeScript SDK keeps with the CLI (claudesdk, with query
//! and transcripts), the approval judge and the mod that attn loads into Claude Code. docs/internal/sdk-parity.md says
//! how its tests hold it to the SDK.
//!
//! approvaljudge is attnd-approval's judge. What a reader of the code could not guess:
//! - No CLI line comes between a start or a claim and its string prompt, as in the SDK.
//! - Errors are the variants of one enum. Their words are attn's own.
//! - A raw message comes without the whitespace around it. Outside the CLI's lines, JSON keys match by their case and a
//!   repeated key is not merged.
//! - An environment value or a stderr line that is not UTF-8 gets U+FFFD.
//! - A spawn that does not return within 30 s fails.
//! - Dropping the messages of a query closes it, also before the first is read.
//! - A fork that cannot be closed is not reported.
//! - A relative claim folder is resolved against the folder's real path, as the SDK does.
//!
//! No lock is held across a wait. A query's lock is held while the core steps, which only queues lines and starts tasks.

pub mod approvaljudge;
pub mod claudemod;
pub mod claudesdk;
