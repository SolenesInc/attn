//! What attn knows about agent programs, their state and their chats, converted from Go one module for each package.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod attention;
pub mod chatlog;
pub mod harness;
pub mod headless;
pub mod sessionstate;
pub mod timeline;

mod error;
mod names;
mod raw;
mod scratch;

pub use error::{Error, cause};
pub use names::Named;
pub use raw::RawJson;
pub use scratch::Scratch;

/// The first bytes of a text's SHA-256, in hexadecimal.
fn digest(text: &str, bytes: usize) -> String {
    use sha2::{Digest, Sha256};

    let sum = Sha256::digest(text.as_bytes());
    sum[..bytes].iter().map(|b| format!("{b:02x}")).collect()
}
