use std::collections::BTreeMap;

use attn_foundation::config::SESSION_SCOPED_ENV;

use super::{HARNESS_LIFELINE_FD_ENV, HARNESS_WS_LISTENER_FD_ENV, HOME_UNIT_ENV, READY_FD_ENV};

const BIRTH_ENV_NAMES: [&str; 11] = [
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "PATH",
    "TMPDIR",
    "LANG",
    "SSH_AUTH_SOCK",
    "__CF_USER_TEXT_ENCODING",
    "DEBUG",
    "XDG_RUNTIME_DIR",
];

pub(super) const GRAPHICAL_LOGIN_ENV_NAMES: [&str; 2] = ["DISPLAY", "XAUTHORITY"];

const START_HANDOFF_ENV: [&str; 4] = [
    READY_FD_ENV,
    HARNESS_WS_LISTENER_FD_ENV,
    HARNESS_LIFELINE_FD_ENV,
    HOME_UNIT_ENV,
];

/// What a daemon keeps of the environment that it is started from, sorted by name. Entries are NAME=value.
pub fn birth_env(env: &[String]) -> Vec<String> {
    let mut kept = BTreeMap::new();
    for entry in env {
        if let Some((name, _)) = entry.split_once('=')
            && born_with(name)
        {
            kept.insert(name, entry);
        }
    }
    kept.into_values().cloned().collect()
}

fn born_with(name: &str) -> bool {
    if name.starts_with("ATTN_") {
        return !SESSION_SCOPED_ENV.contains(&name) && !START_HANDOFF_ENV.contains(&name);
    }
    BIRTH_ENV_NAMES.contains(&name)
        || GRAPHICAL_LOGIN_ENV_NAMES.contains(&name)
        || name.starts_with("LC_")
        || is_xdg_base_directory(name)
}

fn is_xdg_base_directory(name: &str) -> bool {
    name.starts_with("XDG_") && (name.ends_with("_HOME") || name.ends_with("_DIRS"))
}
