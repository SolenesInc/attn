//! A world in which a test runs the real daemon and reaches it only from outside: the app's WebSocket, the CLI's socket,
//! the stepped clock, the stand-in agents and the fake PTY host.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::print_stderr,
    reason = "a test's end of the sockets blocks threads of its own"
)]
#![expect(clippy::unwrap_used, reason = "test harness crate")]

use attn_features as _;

mod agents;
mod app;
mod attnx_releases;
mod attnx_servers;
mod chat_screen;
mod chats;
mod client;
mod clock;
mod cloud;
mod daemon;
mod door;
mod faults;
mod model;
mod modules;
mod outposts;
mod pauses;
mod phone;
mod plugins;
mod providers;
mod scripted_attnx;
mod steps;
mod terminals;
mod watched;
mod world;

pub use agents::{CLAUDE, ChatRead, ChatTurn, HeldChatTurn, PLUG, Run, Transcript};
pub use app::App;
pub use attnx_releases::AttnxReleases;
pub use attnx_servers::AttnxServer;
pub use chat_screen::ChatScreen;
pub use chats::{
    AGY, CODEX, FailingChatLog, FileBeingRewritten, Gate, OPENCODE, PI, UnreadableChatLog,
};
pub use client::Client;
pub use faults::Fault;
pub use model::{Asked, HeldAnswer, Model, Reply, called, said};
pub use modules::{FailingModuleData, can_be_run};
pub use outposts::PairedOutpost;
pub use pauses::{Held, Pause};
pub use phone::Phone;
pub use plugins::{HarnessLaunch, HarnessPlugin};
pub use providers::HeldUsage;
pub use scripted_attnx::ScriptedAttnx;
pub use steps::{
    await_successor, branches, git, git_repository, queried_session, register_sessions,
    settle_turn, snooze_until,
};
pub use world::{Ran, World, pinned_attnx, released_attnx};
