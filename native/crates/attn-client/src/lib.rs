use attn_features as _;

pub mod chat;
mod clock;
mod courier;
mod frame;
pub mod layout;
mod link;
pub mod liveness;
mod performance;
mod presence;
mod pulse;
pub mod setting;
mod store;
mod wall;

pub use chat::{Chat, Live, Looked, Row, RowKind, Unfolded};
pub use clock::{Clock, ManualClock};
pub use frame::{Frame, KittyFormat};
pub use link::{
    Commands, FETCH_PR_DETAILS_ID, LIST_PLUGINS, LIVE_DOC_ID, Link, LinkConfig, NotConnected,
    Parked, REFRESH_PRS_ID, Reach, Reply, ReplySink, StartDaemon, TerminalEvent, TerminalSink,
    Traffic, context_cap_id, plugin_action, pr_action_id,
};
pub use performance::Performance;
pub use presence::{Sight, SystemPresence, SystemProbe};
pub use pulse::Pulse;
pub use store::{
    ASKS_DESKTOP, AppMachine, CLOSES_KEPT, Closes, Connection, Desktop, Drafts,
    FILE_CHANGE_PATHS_CAP, FILE_CHANGES_KEPT, Facts, FileChangeBatch, FileChangeEvents, Garden,
    GitHub, HomeUnreachable, MigrationMarker, ModuleData, ModuleSource, Notifications, Pane,
    Plugins, Profiles, PullRequests, Refusal, SURFACES as MODULE_SURFACES, SWEEPS_KEPT,
    SessionRevisions, SharedCodex, Shows, SkillChangeRef, Slices, StartFailure, Store,
    Subscription, TileContent, TileContents, TileKey, WorktreePush, WorktreePushes,
};
pub use wall::WallClock;

pub const CLIENT_KIND: &str = "native-app";
