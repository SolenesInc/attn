#![recursion_limit = "256"]
#![expect(clippy::unwrap_used, reason = "test harness crate")]

pub mod allocations;
mod capture;
mod courier;
mod daemon;
mod frames;
mod machine;
mod screen;
mod tiles;
pub mod tree;
mod world;

pub use daemon::{
    Answer, ArtifactReceiver, CLIENT_TOKEN, Daemon, HOME_MACHINE_ID, INSTANCE, IntoReplies, Marker,
    Request, Traffic, built_in_harnesses, message, push,
};
pub use frames::drawn;
pub use machine::{mac, platform};
pub use screen::{Node, Screen, Target};
pub use tiles::TileWindowView;
pub use world::{Driver, Heard, VIEWPORT, WALL_START_MS, World, key_event};
