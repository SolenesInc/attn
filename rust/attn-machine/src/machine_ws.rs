//! What an app may ask of a machine that is not its home, over the machine's own socket.

use attn_foundation::setting::{self, CHAT_EXECUTABLE, Class, Setting, TERMINAL_EXECUTABLE};

pub const PATH: &str = "/ws/machine";

const COMMANDS: &[&str] = &[
    "client_hello",
    "attach_session",
    "detach_session",
    "pty_input",
    "pty_resize",
    "terminal_focus",
    "terminal_pointer_activity",
    "get_screen_snapshot",
    "get_kitty_image",
    "terminal_read_text",
    "get_settings",
    "set_setting",
    "start_update",
];

/// The fields that decide whether a command of the list is this machine's to run.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub struct Asked {
    pub attach_policy: Option<String>,
    pub key: Option<String>,
}

/// Go's lookupSetting: none for a setting that only attn itself writes, or that names no harness.
fn client_setting(key: &str) -> Option<&'static Setting> {
    let spec = setting::lookup(key).filter(|spec| !spec.internal)?;
    let executables = [&TERMINAL_EXECUTABLE.key, &CHAT_EXECUTABLE.key];
    let named = spec.key == key || !executables.contains(&&spec.key) || names_harness(key);
    named.then_some(spec)
}

fn names_harness(key: &str) -> bool {
    let lower = key.to_lowercase();
    let lower = lower.trim();
    let harness = lower.strip_suffix("_terminal_executable");
    let harness = harness.or_else(|| lower.strip_suffix("_chat_executable"));
    let harness = harness.map(str::trim).unwrap_or_default();
    harness.starts_with(|first: char| first.is_ascii_lowercase() || first.is_ascii_digit())
        && harness
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

pub fn refusal(cmd: &str, asked: &Asked) -> Option<String> {
    if !COMMANDS.contains(&cmd) {
        return Some(format!(
            "{PATH} carries only this machine's terminals and settings; send {cmd} to the home"
        ));
    }
    match cmd {
        "attach_session" if asked.attach_policy.as_deref() == Some("revive") => Some(
            "reviving a session starts it again, which the home does; send it to the home".into(),
        ),
        "set_setting" => {
            let key = asked.key.as_deref().unwrap_or_default();
            let here = client_setting(key).is_some_and(|spec| spec.class == Class::Machine);
            (!here).then(|| format!("{key} is not a setting of this machine; set it at the home"))
        }
        _ => None,
    }
}
