#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
use std::fs;

use attn_protocol::{SetSettingMessage, SettingsUpdatedMessage};
use attn_testworld::{App, World};
use uuid::Uuid;

#[test]
fn a_setting_is_acknowledged_only_once_it_persists_and_refusals_leave_it_unchanged() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    for (key, want) in [
        ("queue_mode_enabled", "false"),
        ("queue_quiet_notifications", "true"),
        ("activity.presence_idle_seconds", "90"),
        ("projects_directory", "~/projects"),
        ("theme", "dark"),
        ("worktree_cleanup_idle_days", "7"),
    ] {
        assert_eq!(first_sees(&app, key), Some(want), "the default of {key}");
    }

    for (key, value) in [
        ("activity.presence_idle_seconds", "59"),
        ("activity.presence_idle_seconds", "3601"),
        ("worktree_cleanup_idle_days", "0"),
        ("worktree_cleanup_idle_days", "366"),
        ("worktree_cleanup_idle_days", "a week"),
        ("agent_memory_limit", "12"),
        ("outpost_state", "elsewhere"),
        ("default_terminal_context_window_cap_codex", "1"),
    ] {
        let ack = set(&app, key, value);
        assert_eq!(ack.success, Some(false), "set {key} = {value}: {ack:?}");
        assert_eq!(ack.changed_key.as_deref(), Some(key));
        assert!(ack.error.is_some_and(|error| !error.is_empty()));
        let (was, now) = (first_sees(&app, key), w.app());
        assert_eq!(first_sees(&now, key), was, "after the refused {value}");
    }

    let caps_codex = ("default_terminal_context_window_cap_codex", "128000");
    for (key, value) in [("queue_mode_enabled", "true"), caps_codex] {
        accepted(&app, key, value);
        assert_eq!(first_sees(&w.app(), key), Some(value), "the new {key}");
    }

    let projects = w.path("projects");
    fs::create_dir_all(&projects).unwrap();
    for (key, changed, default) in [
        ("theme", "light", "dark"),
        (
            "projects_directory",
            projects.to_str().unwrap(),
            "~/projects",
        ),
    ] {
        accepted(&app, key, changed);
        accepted(&app, key, "");
        assert_eq!(first_sees(&w.app(), key), Some(default), "{key} set empty");
    }

    accepted(&app, "capture.shortcut", "Control+Alt+B");
    accepted(&app, "capture.shortcut", "");

    w.restart();
    let app = w.app();
    for (key, want) in [
        ("capture.shortcut", ""),
        ("queue_mode_enabled", "true"),
        ("activity.presence_idle_seconds", "90"),
        caps_codex,
        ("theme", "dark"),
        ("projects_directory", "~/projects"),
    ] {
        assert_eq!(first_sees(&app, key), Some(want), "{key} after a restart");
    }
}

fn first_sees<'a>(app: &'a App, key: &str) -> Option<&'a str> {
    let settings = app.initial.settings.as_ref()?;
    settings.get(key).map(String::as_str)
}

fn set(app: &App, key: &str, value: &str) -> SettingsUpdatedMessage {
    let request = SetSettingMessage {
        key: key.into(),
        value: value.into(),
        request_id: Some(Uuid::new_v4().to_string()),
        ..SetSettingMessage::new()
    };
    app.request(
        &request,
        "settings_updated",
        |ack: &SettingsUpdatedMessage| ack.request_id == request.request_id,
    )
}

pub fn accepted(app: &App, key: &str, value: &str) {
    let ack = set(app, key, value);
    assert_eq!(ack.success, Some(true), "set {key} = {value:?}: {ack:?}");
    assert_eq!(ack.changed_key.as_deref(), Some(key));
}
