//! What this crate answers with words of the prompts, the skills and the guide, against the recorded answers of
//! `testdata/values.json`.

#[path = "../answers/mod.rs"]
mod answers;
mod ask;
mod reading;

use answers::{Go, read, told};
