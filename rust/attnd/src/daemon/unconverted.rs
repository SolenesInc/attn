//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use attn_foundation::setting;

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "get_settings",
        "profile_create",
        "profile_delete",
        "profile_rename",
        "profile_select",
        "set_client_presence",
        "set_setting",
    ],
    catalog: &["settings get", "settings list", "settings set"],
    http: &["/ws/machine"],
    steps: &[
        Step::ApplyHeadlessContextWindowCap,
        Step::ApplyHeadlessTasksMode,
        Step::BeginRun,
        Step::FollowLoginEnv,
        Step::RemoveLegacyStateFile,
        Step::StartPermanentMaintenance,
    ],
    settings: &[
        &setting::AUTO_SETTLE_ARM_SECONDS,
        &setting::AUTO_SETTLE_COUNTDOWN_SECONDS,
        &setting::BROWSER_FAVORITES,
        &setting::CHAT_EXECUTABLE,
        &setting::CLAUDE_TERMINAL_EXECUTABLE,
        &setting::CODEX_TERMINAL_EXECUTABLE,
        &setting::COLOR_OVERRIDES,
        &setting::COLOR_SCHEME,
        &setting::DEFAULT_TERMINAL_CONTEXT_CAP,
        &setting::DESKTOP_AUDIO_CHANNELS,
        &setting::DESKTOP_AUDIO_PACK,
        &setting::DESKTOP_AUDIO_VOLUME,
        &setting::EDITOR_EXECUTABLE,
        &setting::GARDEN_SCALE,
        &setting::HEADLESS_CONTEXT_WINDOW_CAP,
        &setting::ID_LABELS,
        &setting::KEYBINDINGS_CONFIG,
        &setting::MODULE_KEYS,
        &setting::NARROWEST_TILE_COLS,
        &setting::NEW_SESSION_AGENT,
        &setting::NEW_SESSION_DESTINATION,
        &setting::NOTEBOOK_ROOT,
        &setting::PROJECTS_DIRECTORY,
        &setting::SIDEBAR_WIDTH,
        &setting::TERMINAL_EXECUTABLE,
        &setting::THEME,
        &setting::UI_SCALE,
        &setting::WORKTREE_CLEANUP_IDLE_DAYS,
    ],
    parts: &[
        (
            "the login shell's environment",
            "a shell gets the environment of the daemon",
        ),
        (
            "the app's warnings about terminals that recovery could not reach",
            "only the log tells of them",
        ),
        (
            "a start by the home's systemd unit, which waits for the running daemon to exit",
            "it is refused as any second start is, and systemd tries again every 2 seconds",
        ),
    ],
    ..Unconverted::NOTHING
};
