//! The names of the facts that the daemon publishes.

pub const SESSION_REGISTERED: &str = "session.registered";
pub const SESSION_CLOSED: &str = "session.closed";
pub const SESSION_UNREGISTERED: &str = "session.unregistered";
pub const SESSION_TERMINATED: &str = "session.terminated";
pub const SESSION_LAUNCH_CHANGED: &str = "session.launch.changed";
pub const SESSION_TITLE_CHANGED: &str = "session.title.changed";
pub const SESSION_TERMINAL_BUILD_CHANGED: &str = "session.terminal_build.changed";
pub const SESSION_STATE_CHANGED: &str = "session.state.changed";
pub const SESSION_LIVE_CHANGED: &str = "session.live.changed";
pub const SESSION_PTY_EXITED: &str = "session.pty.exited";
pub const SESSION_RESPAWNED: &str = "session.respawned";
pub const SESSION_PTY_RESIZED: &str = "session.pty.resized";
pub const PROFILE_ARRANGEMENT_CHANGED: &str = "profile.arrangement.changed";
pub const ASK_OPENED: &str = "ask.opened";
pub const ASK_AMENDED: &str = "ask.amended";
pub const ASK_CLOSED: &str = "ask.closed";
pub const ASK_COMMAND_ENDED: &str = "ask.command.ended";
pub const QUICK_CAPTURE_READ: &str = "quick_capture.read";
pub const BOT_CHANGED: &str = "bot.changed";
pub const BACKUP_WRITTEN: &str = "backup.written";
pub const NOTIFICATION_CREATED: &str = "notification.created";
pub const NOTIFICATION_READ: &str = "notification.read";
pub const TASK_CHANGED: &str = "task.changed";
pub const SETTING_CHANGED: &str = "setting.changed";
pub const OUTPOST_CHANGED: &str = "outpost.changed";
