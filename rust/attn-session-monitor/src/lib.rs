//! What a session is doing, what its turn owes, what it cost, and what attn may type into it.
//!
//! Await each call to its end. A dropped future can stop between a change and the save of it.

pub mod agent_launch;
mod autosettle;
mod branch;
mod classify;
mod commands;
mod conversation;
mod cost;
mod dwell;
mod evidence;
mod folder_trust;
mod home;
mod judged_replies;
mod lane;
mod lane_keys;
mod lane_pty;
mod lane_wire;
mod link_rest;
mod pausepoints;
mod poll;
mod reactions;
mod registry;
mod reports;
mod resolver;
mod run_record;
mod runs;
mod saver;
pub mod session_lifecycle;
mod silence;
mod state;
mod stops;
mod titles;
mod trace;
mod transcript;
mod turns;
mod unseen_run;
mod usage;
mod view;

pub use attn_harness::moment;
pub use attn_harness::runtime::{
    AutoSettleView, Background, BackgroundTask, ConversationObservation, Exit, FileReport,
    PullRequest, RunRecord, RunRecordExtra, RuntimeCore, RuntimeRecord, SavedFileReports, Settler,
    StandingVerdict, TurnStamps, VerdictClaim,
};
pub use autosettle::*;
pub use classify::*;
pub use commands::*;
pub use conversation::*;
pub use cost::*;
pub use dwell::*;
pub use evidence::*;
pub use home::*;
pub use lane::*;
pub use lane_keys::*;
pub use lane_pty::*;
pub use lane_wire::*;
pub use registry::*;
pub use resolver::*;
pub use run_record::*;
pub use runs::*;
pub use saver::*;
pub use silence::*;
pub use state::*;
pub use titles::*;
pub use trace::*;
pub use transcript::*;
pub use turns::*;
pub use view::*;
