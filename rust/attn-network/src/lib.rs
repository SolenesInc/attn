//! The packages that talk to attn's relay, language servers, downloads and other tools, converted from Go one module for
//! each package. LEFT_OUT.md lists what each module leaves out, and what happens in its place.
//!
//! Await each call to its end. Go runs a function to its end, and a dropped future here stops between two steps. To stop
//! a call, cancel its context.

pub mod acp;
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
