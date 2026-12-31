use attn_store::RoutingFacts;

pub const SESSION_REGISTERED: &str = "session.registered";

pub const SESSION_CONVERSATION_CHANGED: &str = "session.conversation.changed";

pub const SESSION_COST_CHANGED: &str = "session.cost.changed";

pub const SESSION_CLOSED: &str = "session.closed";

pub const SESSION_REREGISTERED: &str = "session.reregistered";

pub const SESSION_UNREGISTERED: &str = "session.unregistered";

pub const SESSION_TERMINATED: &str = "session.terminated";

pub const SESSION_LAUNCH_CHANGED: &str = "session.launch.changed";

pub const SESSION_RENAMED: &str = "session.renamed";

pub const SESSION_TITLE_CHANGED: &str = "session.title.changed";

pub const SESSION_TERMINAL_BUILD_CHANGED: &str = "session.terminal_build.changed";

pub const SESSION_STATE_CHANGED: &str = "session.state.changed";

pub const SESSION_CAP_CHANGED: &str = "session.cap.changed";

pub const SESSION_PUSH_BELL_CHANGED: &str = "session.push_bell.changed";

pub const SESSION_ROUTING_CHANGED: &str = "session.routing.changed";

pub const SESSION_MODEL_REQUEST_STARTED: &str = "session.model_request.started";

pub const SESSION_ACTIVITY_CHANGED: &str = "session.activity.changed";

pub const SESSION_BRANCH_CHANGED: &str = "session.branch.changed";

pub const SESSION_RECONCILED: &str = "session.reconciled";

pub const WORKTREE_SESSIONS_REMOVED: &str = "worktree.sessions.removed";

pub const SESSION_LIVE_CHANGED: &str = "session.live.changed";

pub const SESSION_ASSISTANT_WINDOW_CHANGED: &str = "session.assistant_window.changed";

/// A message of a user or an agent, with its text. The home has one for each message of every machine.
pub const SESSION_MESSAGE_ADDED: &str = "session.message.added";

pub const SESSION_PTY_EXITED: &str = "session.pty.exited";

pub const SESSION_RESPAWNED: &str = "session.respawned";

pub const SESSION_PTY_RESIZED: &str = "session.pty.resized";

pub const SESSION_BACKGROUND_LAUNCH: &str = "session.background.launch";

pub const PROFILE_RENAMED: &str = "profile.renamed";

pub const PROFILE_DELETED: &str = "profile.deleted";

pub const PROFILE_ARRANGEMENT_CHANGED: &str = "profile.arrangement.changed";

pub const OUTPOST_CHANGED: &str = "outpost.changed";

pub const UPDATE_CHANGED: &str = "update.changed";

pub const ASK_OPENED: &str = "ask.opened";

pub const ASK_PASSED: &str = "ask.passed";

pub const ASK_AMENDED: &str = "ask.amended";

pub const ASK_CLOSED: &str = "ask.closed";

pub const PHONES_CHANGED: &str = "phones.changed";

pub const SENDERS_CHANGED: &str = "senders.changed";

pub const ASK_COMMAND_ENDED: &str = "ask.command.ended";

pub const QUICK_CAPTURE_READ: &str = "quick_capture.read";

pub const AUTOMATION_CHANGED: &str = "automation.changed";

pub const CREW_REGISTERED: &str = "crew.registered";

pub const CREW_BOUND: &str = "crew.bound";

pub const CREW_RELEASED: &str = "crew.released";

pub const CREW_UPDATED: &str = "crew.updated";

pub const BOT_CHANGED: &str = "bot.changed";

pub const NOTIFICATION_CREATED: &str = "notification.created";

pub const NOTIFICATION_READ: &str = "notification.read";

pub const SEED_AUTHORIZATION_TYPED: &str = "seed_authorization.typed";

pub const INBOX_RING_RETURNED: &str = "inbox.ring_returned";

pub const TASK_CHANGED: &str = "task.changed";

pub const SETTING_CHANGED: &str = "setting.changed";

pub const ROUTING_FACTS: RoutingFacts = RoutingFacts {
    session_routing_changed: SESSION_ROUTING_CHANGED,
    setting_changed: SETTING_CHANGED,
};

pub const DELEGATION_PREFERENCES_CHANGED: &str = "delegation.preferences.changed";

pub const VENT_CHANGED: &str = "vent.changed";

pub const ARTIFACT_CHANGED: &str = "artifact.changed";

pub const PLUGIN_INSTALLED: &str = "plugin.installed";

pub const PLUGIN_UNINSTALLED: &str = "plugin.uninstalled";

pub const PLUGIN_PRIORITY_CHANGED: &str = "plugin.priority.changed";

pub const PLUGIN_CONNECTED: &str = "plugin.connected";

pub const PLUGIN_DISCONNECTED: &str = "plugin.disconnected";

pub const PLUGIN_HEALTH_CHANGED: &str = "plugin.health.changed";

pub const PLUGIN_DRIVER_REGISTERED: &str = "plugin.driver.registered";

pub const BACKUP_WRITTEN: &str = "backup.written";

pub const SEED_WAIT_VIEW_CHANGED: &str = "seed.wait_view.changed";

pub const GITHUB_HOST_ADDED: &str = "github.host.added";

pub const GITHUB_HOST_REMOVED: &str = "github.host.removed";

pub const RATE_LIMITED: &str = "ratelimit.hit";

pub const GIT_OPERATION_STARTED: &str = "git.operation.started";

pub const GIT_OPERATION_FINISHED: &str = "git.operation.finished";
