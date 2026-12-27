//! What this crate answers, against the recorded answers of `testdata/values.json`.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

#[path = "../answers/mod.rs"]
mod answers;
mod automation;
mod homemove;
mod review;

use answers::{Answers, Go, VALUES, read, told};
