//! How the daemon starts terminals and talks to the hosts that hold them, converted from Go one module for each package.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

pub mod pty;
pub mod ptybackend;

pub use attn_ptyhost::ptyworker;
