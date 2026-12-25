//! How attn runs a chat with an agent program, converted from Go one module for each package.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod acp;
pub mod approval;
pub mod attnx;
pub mod builtin;
pub mod chat;
pub mod streamjson;

mod points;
