//! The names of the facts that the daemon publishes.

pub const SESSION_REGISTERED: &str = "session.registered";
pub const SESSION_REREGISTERED: &str = "session.reregistered";
pub const SESSION_CONVERSATION_CHANGED: &str = "session.conversation.changed";
pub const SESSION_COST_CHANGED: &str = "session.cost.changed";
pub const SESSION_CLOSED: &str = "session.closed";
pub const SESSION_UNREGISTERED: &str = "session.unregistered";
pub const SESSION_TERMINATED: &str = "session.terminated";
pub const SESSION_LAUNCH_CHANGED: &str = "session.launch.changed";
pub const SESSION_TITLE_CHANGED: &str = "session.title.changed";
pub const SESSION_TERMINAL_BUILD_CHANGED: &str = "session.terminal_build.changed";
pub const SESSION_STATE_CHANGED: &str = "session.state.changed";
pub const SESSION_LIVE_CHANGED: &str = "session.live.changed";
pub const SESSION_ASSISTANT_WINDOW_CHANGED: &str = "session.assistant_window.changed";
pub const SESSION_PTY_EXITED: &str = "session.pty.exited";
pub const SESSION_RESPAWNED: &str = "session.respawned";
pub const SESSION_PTY_RESIZED: &str = "session.pty.resized";
pub const PROFILE_ARRANGEMENT_CHANGED: &str = "profile.arrangement.changed";
pub const ASK_CLOSED: &str = "ask.closed";
pub const CREW_UPDATED: &str = "crew.updated";
pub const CREW_BOUND: &str = "crew.bound";
pub const BOT_CHANGED: &str = "bot.changed";
pub const BACKUP_WRITTEN: &str = "backup.written";
pub const NOTIFICATION_CREATED: &str = "notification.created";
pub const NOTIFICATION_READ: &str = "notification.read";
pub const TASK_CHANGED: &str = "task.changed";
