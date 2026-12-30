use attn_testworld::World;

#[test]
fn the_daemon_accepts_only_valid_setting_values() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let folder = w.path("projects").display().to_string();
    let initial = app.initial.settings.clone().unwrap_or_default();
    let initial = |key: &str| initial.get(key).map(String::as_str).unwrap_or_default();
    assert_eq!(initial("desktop_audio_volume"), "0.7");
    assert_eq!(initial("desktop_audio_pack"), "subtle");
    assert!(matches!(initial("desktop_audio_enabled"), "" | "false"));
    assert_eq!(initial("chat_idle_compaction"), "true");

    let mut wrong = Vec::new();
    for (key, value, accepted) in [
        ("projects_directory", folder.as_str(), true),
        ("projects_directory", "", true),
        ("projects_directory", "relative/path", false),
        ("new_session_agent", "codex", true),
        ("new_session_agent", "claude", true),
        ("new_session_agent", "", true),
        ("new_session_agent", "plug", false),
        ("new_session_agent", "gpt", false),
        ("claude_terminal_executable", "", true),
        ("codex_terminal_executable", "", true),
        ("claude_terminal_executable", "not-a-real-binary-123", false),
        ("reviewer_model", "", true),
        ("reviewer_model", "claude-sonnet-4-6", true),
        ("document_block_width", "", true),
        ("document_block_width", "full", true),
        ("document_block_width", " medium ", true),
        ("document_block_width", "320", true),
        ("document_block_width", "4000", true),
        ("document_block_width", "319", false),
        ("document_block_width", "4001", false),
        ("document_block_width", "default", false),
        ("uiScale", "", true),
        ("uiScale", "3.0", false),
        ("gardenScale", "1.2", true),
        ("gardenScale", "", true),
        ("gardenScale", "3.0", false),
        ("gardenScale", "big", false),
        ("ticketBoardScale", "1.2", false),
        ("queue_crew_enabled", "true", true),
        ("queue_crew_enabled", "maybe", false),
        ("id_labels", "lantern", true),
        ("id_labels", "name", true),
        ("id_labels", "boxes", false),
        ("asks_button_motion", "off", true),
        ("asks_button_motion", "arrival", true),
        ("asks_button_motion", "remind", true),
        ("asks_button_motion", "loud", false),
        ("chat_idle_compaction", "true", true),
        ("chat_idle_compaction", "false", true),
        ("chat_idle_compaction", "", true),
        ("chat_idle_compaction", "on_return", false),
        ("launcher_lists", "clis_first", true),
        ("launcher_lists", "chats_first", true),
        ("launcher_lists", "clis", true),
        ("launcher_lists", "chats", true),
        ("launcher_lists", "", true),
        ("launcher_lists", "none", false),
        ("asks_button_remind_seconds", "30", true),
        ("asks_button_remind_seconds", "300", true),
        ("asks_button_remind_seconds", "45", false),
        ("garden.tender_resume", "on", true),
        ("garden.tender_resume", "off", true),
        ("garden.tender_resume", "", true),
        ("garden.tender_resume", "any", false),
        ("garden.tender_resume", "watches", false),
        ("profile.instructions", "own", true),
        ("profile.instructions", "shared", true),
        ("profile.instructions", "", true),
        ("profile.instructions", "mine", false),
        ("keybindings_config", "", true),
        (
            "keybindings_config",
            r#"{"version":1,"overrides":{"session.new":{"key":"m","meta":true}}}"#,
            true,
        ),
        ("keybindings_config", "{not json", false),
        (
            "module.keys",
            r#"{"desk/refresh":{"key":"r","meta":true,"shift":true}}"#,
            true,
        ),
        ("module.keys", "", true),
        (
            "module.keys",
            r#"{"refresh":{"key":"r","meta":true}}"#,
            false,
        ),
        ("module.keys", r#"["desk/refresh"]"#, false),
        (
            "browser.favorites",
            r#"[{"url":"https://example.com/a?b=c","name":"Example"}]"#,
            true,
        ),
        ("browser.favorites", "", true),
        (
            "browser.favorites",
            r#"{"https://example.com/":"Example"}"#,
            false,
        ),
        (
            "browser.favorites",
            r#"[{"url":"javascript:alert(1)","name":"Script"}]"#,
            false,
        ),
        ("sidebar_harness_logos_enabled", "false", true),
        ("sidebar_harness_logos_enabled", "sometimes", false),
        ("unknown_setting", "value", false),
        ("default_terminal_context_window_cap_claude", "", true),
        ("default_terminal_context_window_cap_claude", "800000", true),
        ("default_terminal_context_window_cap_codex", "5000", false),
        ("default_terminal_context_window_cap_claude", "lots", false),
        ("headless_context_window_cap", "", true),
        ("headless_context_window_cap", "200000", true),
        ("headless_context_window_cap", "1", false),
        ("default_terminal_model_claude", "opus", true),
        ("default_terminal_model_claude", "", true),
        ("default_terminal_effort_claude", "high", true),
        ("default_terminal_effort_claude", "", true),
        (
            "new_session_destination_local_/Users/v/projects/attn",
            "new_worktree",
            true,
        ),
        (
            "new_session_destination_local_/Users/v/projects/attn",
            "",
            true,
        ),
        (
            "new_session_destination_local_/Users/v/projects/attn",
            "somewhere_else",
            false,
        ),
        ("desktop_audio_enabled", "true", true),
        ("desktop_audio_enabled", "false", true),
        ("desktop_audio_enabled", "", true),
        ("desktop_audio_enabled", "maybe", false),
        ("desktop_audio_volume", "0", true),
        ("desktop_audio_volume", "0.7", true),
        ("desktop_audio_volume", "1.0", true),
        ("desktop_audio_volume", "", true),
        ("desktop_audio_volume", "-0.1", false),
        ("desktop_audio_volume", "1.1", false),
        ("desktop_audio_volume", "NaN", false),
        ("desktop_audio_volume", "Inf", false),
        ("desktop_audio_volume", "loud", false),
        ("desktop_audio_pack", "subtle", true),
        ("desktop_audio_pack", "crisp", true),
        ("desktop_audio_pack", "system", true),
        ("desktop_audio_pack", "", true),
        ("desktop_audio_pack", "retro", false),
        ("desktop_audio_channels", "", true),
        ("desktop_audio_channels", "{}", true),
        (
            "desktop_audio_channels",
            r#"{"approval":{"when":"always","sound":"Glass","volume":0.8},"turn_owed":{"when":"blurred"},"delegate_done":{"when":"focused","sound":"/tmp/done.wav","volume":0}}"#,
            true,
        ),
        (
            "desktop_audio_channels",
            r#"{"error":{"when":"off"},"ask":{"sound":"~/sounds/ask.wav","volume":1}}"#,
            true,
        ),
        ("desktop_audio_channels", "null", false),
        ("desktop_audio_channels", "[]", false),
        ("desktop_audio_channels", "{not json", false),
        ("desktop_audio_channels", "{}{}", false),
        (
            "desktop_audio_channels",
            r#"{"unknown":{"when":"always"}}"#,
            false,
        ),
        ("desktop_audio_channels", r#"{"approval":null}"#, false),
        (
            "desktop_audio_channels",
            r#"{"approval":{"when":"loud"}}"#,
            false,
        ),
        (
            "desktop_audio_channels",
            r#"{"approval":{"when":"always","extra":true}}"#,
            false,
        ),
        (
            "desktop_audio_channels",
            r#"{"approval":{"volume":-0.1}}"#,
            false,
        ),
        (
            "desktop_audio_channels",
            r#"{"approval":{"volume":1.5}}"#,
            false,
        ),
        (
            "desktop_audio_channels",
            r#"{"approval":{"sound":"bad\u0000path"}}"#,
            false,
        ),
    ] {
        let answer = app.try_set(key, value);
        if answer.success.unwrap_or_default() != accepted {
            wrong.push(format!(
                "{key} = {value:?}, accepted={}: {:?}",
                !accepted, answer.error
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
