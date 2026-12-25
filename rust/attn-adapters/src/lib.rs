//! What attn knows about each agent program that it runs, converted from Go one module for each package.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod builtinfacts;
pub mod chatdef;
pub mod claude;
pub mod codex;
mod marks;
pub mod opencode;
pub mod plugin;
pub mod release;
mod server;
#[cfg(test)]
mod testhost;
