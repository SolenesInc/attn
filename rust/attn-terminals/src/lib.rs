//! How the daemon starts terminals and talks to the hosts that hold them.

pub mod pty;
pub mod ptybackend;
mod typed_text;

pub use attn_ptyhost::ptyworker;
pub use typed_text::without_control_characters;
