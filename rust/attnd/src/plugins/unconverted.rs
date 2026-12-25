//! What the Go daemon does here and this one does not yet. Converting it removes its line.

use crate::daemon::{Step, Unconverted};

pub const UNCONVERTED: Unconverted = Unconverted {
    app: &[
        "install_plugin",
        "list_plugins",
        "reload_plugin",
        "remove_plugin",
        "set_plugin_enabled",
        "set_plugin_priority",
        "uninstall_plugin",
        "update_plugin",
    ],
    steps: &[
        Step::EnsurePluginSupervisor,
        Step::ReapStrandedPluginRuntimes,
        Step::RecoverInterruptedPluginSwaps,
        Step::RefreshDeclarativePlugins,
    ],
    parts: &[(
        "the connection of a plugin and what it calls",
        "its first frame is refused, as one that names no command",
    )],
    ..Unconverted::NOTHING
};
