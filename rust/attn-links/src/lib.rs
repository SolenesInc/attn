//! What joins the machines of one home, and what replaces attn with its next version: Go's internal/bridge, outpostssh,
//! outpostbuild, selfupdate, preflight and protocol/homegateway. LEFT_OUT.md says what is different.

pub mod bridge;
mod disk;
pub mod homegateway;
pub mod outpostbuild;
pub mod outpostssh;
pub mod preflight;
mod process;
pub mod selfupdate;
