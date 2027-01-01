//! attn's store.

#[cfg(test)]
extern crate self as attn_store;
#[cfg(test)]
#[path = "../tests/play/mod.rs"]
mod play;

mod activity;
mod adapter_terminals;
mod all_profiles_store;
mod analytics;
mod approval_rules;
mod artifacts;
mod ask_command_runs;
mod asks;
mod attachments;
mod attndoc;
mod automation_guards;
mod automation_versions;
mod automations;
mod bot_memory;
mod bot_messages;
mod bot_skills;
mod bot_versions;
mod bots;
mod bus;
mod clients;
mod code_nav_setups;
mod command_terminals;
mod command_usage;
mod conversation;
pub mod conversation_archive;
mod crew_members;
mod delegation_operations;
mod delegation_preferences;
mod desktop_narrowest_cols;
mod documents;
mod drafts;
mod error;
mod file_activity;
mod files;
mod following;
mod garden_nudges;
mod garden_profiles;
mod held_phone_pushes;
mod home_desktop;
mod home_move;
mod home_paths;
mod home_store;
mod inbox;
mod job_store;
mod jobs;
mod kept_conversations;
mod launch_desktops;
mod live_docs;
mod machine_store;
mod machines;
mod markdown_annotations;
mod message_positions;
mod mirror_db;
mod mirror_store;
mod model_calls;
mod module_command_runs;
mod notebook_folders;
mod notice_runs;
mod notifications;
mod outpost_copy;
mod peer_messages;
mod phone_pairings;
mod phone_push_bells;
mod plan_reviews;
mod profile_migration;
mod profile_settings;
mod profile_store;
mod profile_store_features;
mod profiles;
pub mod pull_request_refresh;
mod pull_request_watches;
mod pull_requests;
mod quick_captures;
mod recent_locations;
mod repository_choices;
mod returned_messages;
mod routines;
mod said;
mod saved_checkouts;
mod secrets;
mod seed_waits;
mod sent_phone_pushes;
mod session_claims;
mod session_context_cap;
mod session_exit_screens;
mod session_files;
mod session_focus;
mod session_labels;
mod session_launches;
mod session_ledger;
mod session_memory_limit;
mod session_monitor_cost;
mod session_pull_requests;
mod session_routings;
mod session_rows;
mod session_runtime;
mod sql;
mod started;
mod storage_split;
mod store;
mod store_sessions;
mod succession;
mod tasks;
mod terminal_open_commands;
mod terminal_views;
mod timestamps;
mod turn;
mod update_runs;
mod vents;
mod worktree;
pub mod worktree_removal_policy;
pub mod worktree_verdict;
mod writes;

pub use activity::SessionActivity;
pub use analytics::{AnalyticsPage, AnalyticsRow, AnalyticsStatus, UnsentAnalytics};
pub use artifacts::{Artifact, ArtifactOwner, ArtifactPublish, ArtifactVersion};
pub use ask_command_runs::AskCommandRun;
pub use asks::{Ask, AskAmendment, NoteBeside};
pub use attachments::{
    ATTACHMENT_COMMITTED, ATTACHMENT_DISCARDED, ATTACHMENT_READY, ATTACHMENT_STAGED,
    StoredAttachment,
};
pub use attndoc::{AttnDocSidecar, AttnDocSidecarOp};
pub use automation_guards::AutomationGuardCheck;
pub use automation_versions::AutomationVersion;
pub use automations::{
    AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED, AUTOMATION_BINDING_RELEASED_DEFINITION_DELETED,
    AUTOMATION_BINDING_RELEASED_LAUNCH_FAILED, AUTOMATION_BINDING_RELEASED_OTHER_MACHINE,
    AUTOMATION_BINDING_RELEASED_TICKET_SWEPT, AUTOMATION_BINDING_RELEASED_UNRESUMABLE,
    AUTOMATION_BINDING_STATUS_ACTIVE, AUTOMATION_BINDING_STATUS_RELEASED,
    AUTOMATION_CANCEL_REASON_DEFINITION_DELETED, AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED,
    AUTOMATION_CANCEL_REASON_HOME_MOVED, AUTOMATION_CANCEL_REASON_REVIEW_WITHDRAWN,
    AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY, AUTOMATION_CANCEL_REASON_STOPPED,
    AUTOMATION_RUN_STATE_CANCELLED, AUTOMATION_RUN_STATE_DELIVERED, AUTOMATION_RUN_STATE_FAILED,
    AUTOMATION_RUN_STATE_PENDING, AutomationCommandEnd, AutomationContinuityBinding,
    AutomationDefinition, AutomationOccurrence, AutomationProvenanceRecord,
    AutomationReviewRequestCandidate, AutomationReviewRequestObservation, AutomationRun,
    AutomationRunFix, AutomationRunReservation, AutomationRunWithOccurrenceKey,
};
pub use bot_messages::{BotMessage, BotMessageCounts};
pub use bot_skills::SkillSave;
pub use bots::{BotChange, BotSaved};
pub use bus::trim_garden_receipts;
pub use clients::{CLIENT_KIND_MCP, CLIENT_KIND_SENDER, Client, PairedSender};
pub use command_usage::CommandUsage;
pub use conversation::SessionConversation;
pub use crew_members::{CrewHomeMove, CrewIdentity, CrewRetireFacts, CrewRetirement};
pub use delegation_operations::{
    DelegationChanges, DelegationHandoverSnapshot, DelegationOperationRecord,
};
pub use delegation_preferences::{DelegationPreferencesNote, DelegationPreferencesRevision};
pub use documents::InlineSeedBody;
pub use drafts::DraftError;
pub use error::{Kind, Result, StoreError};
pub use file_activity::{FILE_ACTIVITY_EDITED, FILE_ACTIVITY_OPENED, FileActivity};
pub use files::Files;
pub use following::WaitingJob;
pub use garden_nudges::{GardenSeedBellDelivery, GardenSeedMailboxItem, SeedWatch};
pub use held_phone_pushes::HeldPhonePush;
pub use home_move::{MovedHome, MovedHomeFiles, PathRemap, build_moved_home, build_moved_outpost};
pub use home_paths::{
    HOME_BOUND_AUTOMATION, HOME_BOUND_CREW, HomeBoundPath, expand_from_home, follow_notebook,
};
pub use home_store::{Fence, HomeStore};
pub use inbox::{
    InboxAttempt, InboxBatch, InboxDelivery, InboxItem, InboxKey, ToldOfSeed, inbox_ring_stamp,
};
pub use job_store::JobStore;
pub use jobs::JobRecord;
pub use kept_conversations::{ConversationPin, ConversationSession, KeptConversation};
pub use launch_desktops::{LaunchDesktopItem, LaunchDesktopSetting, TerminalBinding};
pub use live_docs::{LiveDoc, LiveDocCollab, LiveDocOp};
pub use machine_store::MachineStore;
pub use machines::{Machine, OutpostRekey, TRANSPORT_REVERSE};
pub use markdown_annotations::MarkdownAnnotationDraft;
pub use message_positions::ChatLastRead;
pub use mirror_db::MIRROR_DB_FILE_NAME;
pub use mirror_store::MirrorStore;
pub use model_calls::{ModelCallFilter, model_call_time};
pub use module_command_runs::ModuleCommandRun;
pub use notebook_folders::NotebookFolderKey;
pub use notifications::{NotificationAction, NotificationRecord, normalize_notification_severity};
pub use outpost_copy::OutboxBatch;
pub use phone_pairings::{PhonePairing, PhonePushKey};
pub use phone_push_bells::{
    PHONE_PUSH_LEVEL_ALL, PHONE_PUSH_LEVEL_ATTENTION, PHONE_PUSH_LEVEL_NONE, PhonePushBell,
    effective_phone_push_bell, valid_phone_push_level,
};
pub use plan_reviews::{PlanMark, PlanReview, SentPlanMark};
pub use profile_settings::ProfileSettingChange;
pub use profile_store::{AllProfilesStore, ProfileStore};
pub use profiles::{
    ArrangementCursor, DeleteProfileFacts, DesktopMove, LeafMove, LeafMoveRequest,
    SessionPlacementRequest,
};
pub use pull_request_watches::{
    PullRequestWatch, PullRequestWatchReconcile, WatchedPullRequest,
    pull_request_watch_coalesce_key, pull_request_watch_outage_coalesce_key,
};
pub use pull_requests::{PRChanges, PRDetails};
pub use quick_captures::quick_capture_inbox_id;
pub use repository_choices::RepositoryChoice;
pub use routines::{RoutineChat, SkippedRuns};
pub use said::{BestText, NewlySaid, Said, SaidQuery};
pub use saved_checkouts::*;
pub use secrets::{
    Secrets, forget_secrets_in_keychain, keep_moved_secrets, read_secret_in_keychain,
};
pub use seed_waits::{SeedChange, SeedChangeEffects, SeedWait, WaitEnding};
pub use sent_phone_pushes::SentPhonePush;
pub use session_claims::SessionClaim;
pub use session_exit_screens::SessionExitScreen;
pub use session_files::{SessionFile, SessionFileUse};
pub use session_labels::{
    SESSION_NAME_RUNES, SessionLabels, default_session_label, session_label_is_placeholder,
};
pub use session_launches::SessionLaunch;
pub use session_ledger::{
    SessionClose, SessionClosure, SessionDirectoryUse, SessionLedgerPage, SessionLedgerQuery,
    SessionLedgerScope,
};
pub use session_pull_requests::{SessionPullRequestRecord, SessionPullRequestStatus};
pub use session_routings::RoutingFacts;
pub use session_runtime::{
    LoadedRuntime, SavedRuntimeBundle, SessionCostWrite, SessionExitWrite, SessionPullRequestWrite,
    SessionRuntimeBundle,
};
pub use sql::Row;
pub use started::{StartOutcome, StartedConversation};
pub use store::{OpenMirror, Opened, Options, Store};
pub use store_sessions::{
    ActiveAgentDriverRun, AgentDriverReportCursor, ChatHarness, LaunchIntent, TerminalCommand,
};
pub use succession::{Succession, SuccessionFacts, SuccessionOutcome};
pub use tasks::LegacyTaskRecord;
pub use terminal_open_commands::TerminalOpenCommand;
pub use terminal_views::TerminalView;
pub use turn::{TurnOpening, TurnOpeningOutcome, TurnStamps, apply_turn_stamps};
pub use update_runs::{
    UPDATE_OUTPOST_DONE, UPDATE_OUTPOST_FAILED, UPDATE_OUTPOST_SKIPPED, UPDATE_OUTPOST_STAGED,
    UPDATE_OUTPOST_STAGING, UPDATE_OUTPOST_SWITCHING, UPDATE_REQUEST_DECLINED,
    UPDATE_REQUEST_PENDING, UPDATE_REQUEST_STARTED, UPDATE_ROLE_APP_MACHINE, UPDATE_ROLE_HOME,
    UPDATE_ROLE_OUTPOST, UpdateRequest, UpdateRun, UpdateRunOutpost,
};
pub use vents::{AddVentError, Vent};
pub use worktree::*;
