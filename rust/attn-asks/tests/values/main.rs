//! What this crate answers, against the recorded answers of `testdata/values.json`.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[path = "../answers/mod.rs"]
mod answers;
mod automation;
mod homemove;
mod review;
mod said_words;

use answers::{Answers, Go, VALUES, read, told};
