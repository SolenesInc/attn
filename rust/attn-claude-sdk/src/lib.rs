//! attn's Claude Agent SDK: Go's internal/claudesdk, claudesdk/query, claudesdk/transcripts, approvaljudge and claudemod.
//!
//! approvaljudge is attnd-approval's judge. Nothing else is left out. These things differ from Go:
//! - No CLI line comes between a start or a claim and its string prompt, as in the SDK. Go can read one there and drop
//!   the prompt.
//! - An error keeps Go's words up to the reader of JSON's own. Errors are the variants of one enum.
//! - A raw message comes without the whitespace around it. Outside the CLI's lines, JSON keys match by their case and a
//!   repeated key is not merged. A list that is not there is written as [] where Go writes null.
//! - An environment value or a stderr line that is not UTF-8 gets U+FFFD.
//! - A spawn that does not return within 30 s fails.
//! - Dropping the messages of a query closes it, also before the first is read.
//! - The methods of a Query that only pass a request on have no file each.
//! - A fork that cannot be closed is not reported. A year of five digits is read otherwise, and a number halfway between
//!   two shortest forms of the same value may be written as the other one.
//! - A relative claim folder is resolved against the folder's real path, as the SDK does, where Go may keep a link.
//!
//! No lock is held across a wait, in Go or here. A query's lock is held while the core steps, which only queues lines and
//! starts tasks.

pub mod approvaljudge;
pub mod claudemod;
pub mod claudesdk;
