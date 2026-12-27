//! What talks to attn's relay, language servers, downloads and other tools.
//!
//! Await each call to its end. A dropped future stops between two steps. To stop
//! a call, cancel its context.

pub mod acp;
pub mod answers;
pub mod artifactsnap;
pub mod cloudlink;
pub mod codenav;
pub mod codexshared;
pub mod desktopentry;
mod disk;
pub mod download;
pub mod enrollment;
pub mod http;
pub mod json;
pub mod mcpserver;
pub mod probetui;
pub mod tooldetect;
