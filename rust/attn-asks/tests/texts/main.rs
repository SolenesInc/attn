//! What this crate answers with words of the prompts, the skills and the guide, against the recorded answers of
//! `testdata/values.json`.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

#[path = "../answers/mod.rs"]
mod answers;
mod ask;
mod reading;

use answers::{Go, read, told};
