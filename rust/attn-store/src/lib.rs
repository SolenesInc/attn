//! attn's store, converted from Go one module for each file of internal/store.
//! LEFT_OUT.md lists what each module leaves out, and what happens in its place.

mod activity;
mod adapter_terminals;
mod asks;
mod attndoc;
mod automation_versions;
mod bot_versions;
mod bots;
mod bus;
mod command_terminals;
mod conversation;
mod crew_members;
mod desktop_narrowest_cols;
mod documents;
mod error;
mod file_activity;
mod files;
mod garden_nudges;
mod garden_profiles;
mod home_desktop;
mod home_move;
mod home_paths;
mod home_store;
mod inbox;
mod kept_conversations;
mod launch_desktops;
mod live_docs;
mod machine_store;
mod machines;
mod mirror_db;
mod mirror_store;
mod outpost_copy;
mod profile_migration;
mod profile_settings;
mod profile_store;
mod profiles;
mod pull_request_watches;
mod pull_requests;
mod recent_locations;
mod saved_checkouts;
mod seed_waits;
mod session_claims;
mod session_context_cap;
mod session_exit_screens;
mod session_focus;
mod session_labels;
mod session_launches;
mod session_ledger;
mod session_monitor_cost;
mod session_pull_requests;
mod session_routings;
mod session_rows;
mod session_runtime;
mod sql;
mod storage_split;
mod store;
mod store_sessions;
mod succession;
mod terminal_open_commands;
mod terminal_views;
mod timestamps;
mod turn;
mod worktree;
mod writes;

pub use activity::SessionActivity;
pub use attndoc::{AttnDocSidecar, AttnDocSidecarOp};
pub use bus::trim_garden_receipts;
pub use conversation::SessionConversation;
pub use documents::InlineSeedBody;
pub use error::{Kind, Result, StoreError};
pub use file_activity::{FILE_ACTIVITY_EDITED, FILE_ACTIVITY_OPENED, FileActivity};
pub use files::Files;
pub use garden_nudges::SeedWatch;
pub use home_move::{MovedHome, MovedHomeFiles, PathRemap, build_moved_home, build_moved_outpost};
pub use home_paths::{
    HOME_BOUND_AUTOMATION, HOME_BOUND_CREW, HomeBoundPath, expand_from_home, follow_notebook,
};
pub use home_store::{Fence, HomeStore};
pub use inbox::InboxKey;
pub use kept_conversations::{ConversationPin, ConversationSession, KeptConversation};
pub use launch_desktops::{LaunchDesktopItem, LaunchDesktopSetting, TerminalBinding};
pub use live_docs::{LiveDoc, LiveDocCollab, LiveDocOp};
pub use machine_store::MachineStore;
pub use machines::TRANSPORT_REVERSE;
pub use mirror_store::MirrorStore;
pub use outpost_copy::OutboxBatch;
pub use profile_settings::ProfileSettingChange;
pub use profile_store::ProfileStore;
pub use profiles::{
    ArrangementCursor, DeleteProfileFacts, LeafMove, LeafMoveRequest, SessionDesktopMove,
    SessionPlacementRequest,
};
pub use pull_requests::{PRChanges, PRDetails};
pub use saved_checkouts::*;
pub use seed_waits::WaitEnding;
pub use session_claims::SessionClaim;
pub use session_exit_screens::SessionExitScreen;
pub use session_labels::{
    SESSION_NAME_RUNES, SessionLabels, default_session_label, session_label_is_placeholder,
};
pub use session_launches::SessionLaunch;
pub use session_ledger::{
    SessionClose, SessionClosure, SessionDirectoryUse, SessionLedgerPage, SessionLedgerQuery,
    SessionLedgerScope,
};
pub use session_pull_requests::{SessionPullRequestRecord, SessionPullRequestStatus};
pub use session_runtime::{
    SessionCostWrite, SessionExitWrite, SessionRuntimeBundle, SessionRuntimeRecords,
    SessionRuntimeState,
};
pub use store::{OpenMirror, Opened, Options, Store};
pub use store_sessions::{
    ActiveAgentDriverRun, AgentDriverReportCursor, ChatHarness, LaunchIntent, TerminalCommand,
};
pub use succession::{Succession, SuccessionFacts, SuccessionOutcome};
pub use terminal_open_commands::TerminalOpenCommand;
pub use terminal_views::TerminalView;
pub use turn::{TurnOpening, TurnOpeningOutcome, TurnStamps, apply_turn_stamps};
pub use worktree::*;
