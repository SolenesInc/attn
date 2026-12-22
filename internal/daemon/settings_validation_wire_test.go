package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestTheDaemonAcceptsOnlyValidSettingValues(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for _, tc := range []struct {
		key, value string
		accepted   bool
	}{
		{"projects_directory", t.TempDir(), true},
		{"projects_directory", "", true},
		{"projects_directory", "relative/path", false},
		{"new_session_agent", "codex", true},
		{"new_session_agent", "claude", true},
		{"new_session_agent", "", true},
		{"new_session_agent", "plug", false},
		{"new_session_agent", "gpt", false},
		{"claude_terminal_executable", "", true},
		{"codex_terminal_executable", "", true},
		{"claude_terminal_executable", "not-a-real-binary-123", false},
		{"reviewer_model", "", true},
		{"reviewer_model", "claude-sonnet-4-6", true},
		{"uiScale", "", true},
		{"uiScale", "3.0", false},
		{"gardenScale", "1.2", true},
		{"gardenScale", "", true},
		{"gardenScale", "3.0", false},
		{"gardenScale", "big", false},
		{"ticketBoardScale", "1.2", false},
		{"queue_crew_enabled", "true", true},
		{"queue_crew_enabled", "maybe", false},
		{"id_labels", "lantern", true},
		{"id_labels", "name", true},
		{"id_labels", "boxes", false},
		{"asks_button_motion", "off", true},
		{"asks_button_motion", "arrival", true},
		{"asks_button_motion", "remind", true},
		{"asks_button_motion", "loud", false},
		{"chat_idle_compaction_enabled", "true", true},
		{"chat_idle_compaction_enabled", "false", true},
		{"chat_idle_compaction_enabled", "", true},
		{"chat_idle_compaction_enabled", "maybe", false},
		{"chat_idle_compaction", "before_cache_expires", true},
		{"chat_idle_compaction", "on_return", true},
		{"chat_idle_compaction", "never", true},
		{"chat_idle_compaction", "", true},
		{"chat_idle_compaction", "always", false},
		{"asks_button_remind_seconds", "30", true},
		{"asks_button_remind_seconds", "300", true},
		{"asks_button_remind_seconds", "45", false},
		{"garden.tender_resume", "on", true},
		{"garden.tender_resume", "off", true},
		{"garden.tender_resume", "", true},
		{"garden.tender_resume", "any", false},
		{"garden.tender_resume", "watches", false},
		{"keybindings_config", "", true},
		{"keybindings_config", `{"version":1,"overrides":{"session.new":{"key":"m","meta":true}}}`, true},
		{"keybindings_config", "{not json", false},
		{"module.keys", `{"desk/refresh":{"key":"r","meta":true,"shift":true}}`, true},
		{"module.keys", "", true},
		{"module.keys", `{"refresh":{"key":"r","meta":true}}`, false},
		{"module.keys", `["desk/refresh"]`, false},
		{"sidebar_harness_logos_enabled", "false", true},
		{"sidebar_harness_logos_enabled", "sometimes", false},
		{"unknown_setting", "value", false},
		{"default_terminal_context_window_cap_claude", "", true},
		{"default_terminal_context_window_cap_claude", "800000", true},
		{"default_terminal_context_window_cap_codex", "5000", false},
		{"default_terminal_context_window_cap_claude", "lots", false},
		{"headless_context_window_cap", "", true},
		{"headless_context_window_cap", "200000", true},
		{"headless_context_window_cap", "1", false},
		{"default_terminal_model_claude", "opus", true},
		{"default_terminal_model_claude", "", true},
		{"default_terminal_effort_claude", "high", true},
		{"default_terminal_effort_claude", "", true},
		{"new_session_destination_local_/Users/v/projects/attn", "new_worktree", true},
		{"new_session_destination_local_/Users/v/projects/attn", "", true},
		{"new_session_destination_local_/Users/v/projects/attn", "somewhere_else", false},
		{"desktop_audio_enabled", "true", true},
		{"desktop_audio_enabled", "false", true},
		{"desktop_audio_enabled", "", true},
		{"desktop_audio_enabled", "maybe", false},
		{"desktop_audio_volume", "0", true},
		{"desktop_audio_volume", "0.7", true},
		{"desktop_audio_volume", "1.0", true},
		{"desktop_audio_volume", "", true},
		{"desktop_audio_volume", "-0.1", false},
		{"desktop_audio_volume", "1.1", false},
		{"desktop_audio_volume", "NaN", false},
		{"desktop_audio_volume", "Inf", false},
		{"desktop_audio_volume", "loud", false},
		{"desktop_audio_pack", "subtle", true},
		{"desktop_audio_pack", "crisp", true},
		{"desktop_audio_pack", "system", true},
		{"desktop_audio_pack", "", true},
		{"desktop_audio_pack", "retro", false},
		{"desktop_audio_channels", "", true},
		{"desktop_audio_channels", "{}", true},
		{"desktop_audio_channels", `{"approval":{"when":"always","sound":"Glass","volume":0.8},"turn_owed":{"when":"blurred"},"delegate_done":{"when":"focused","sound":"/tmp/done.wav","volume":0}}`, true},
		{"desktop_audio_channels", `{"error":{"when":"off"},"ask":{"sound":"~/sounds/ask.wav","volume":1}}`, true},
		{"desktop_audio_channels", "null", false},
		{"desktop_audio_channels", "[]", false},
		{"desktop_audio_channels", "{not json", false},
		{"desktop_audio_channels", "{}{}", false},
		{"desktop_audio_channels", `{"unknown":{"when":"always"}}`, false},
		{"desktop_audio_channels", `{"approval":null}`, false},
		{"desktop_audio_channels", `{"approval":{"when":"loud"}}`, false},
		{"desktop_audio_channels", `{"approval":{"when":"always","extra":true}}`, false},
		{"desktop_audio_channels", `{"approval":{"volume":-0.1}}`, false},
		{"desktop_audio_channels", `{"approval":{"volume":1.5}}`, false},
		{"desktop_audio_channels", "{\"approval\":{\"sound\":\"bad\\u0000path\"}}", false},
	} {
		ack := trySetSetting(app, tc.key, tc.value)
		if got := protocol.Deref(ack.Success); got != tc.accepted {
			t.Errorf("set %s = %q was accepted=%v (%s), want accepted=%v", tc.key, tc.value, got, protocol.Deref(ack.Error), tc.accepted)
		}
	}
	if app.Initial.Settings["desktop_audio_volume"] != "0.7" {
		t.Errorf("initial desktop_audio_volume = %q, want 0.7", app.Initial.Settings["desktop_audio_volume"])
	}
	if app.Initial.Settings["desktop_audio_pack"] != "subtle" {
		t.Errorf("initial desktop_audio_pack = %q, want subtle", app.Initial.Settings["desktop_audio_pack"])
	}
	if app.Initial.Settings["desktop_audio_enabled"] != "" && app.Initial.Settings["desktop_audio_enabled"] != "false" {
		t.Errorf("initial desktop_audio_enabled = %q, want off by default", app.Initial.Settings["desktop_audio_enabled"])
	}
	if app.Initial.Settings["chat_idle_compaction"] != "before_cache_expires" {
		t.Errorf("initial chat_idle_compaction = %q, want before_cache_expires", app.Initial.Settings["chat_idle_compaction"])
	}
	if app.Initial.Settings["chat_idle_compaction_enabled"] != "" && app.Initial.Settings["chat_idle_compaction_enabled"] != "false" {
		t.Errorf("initial chat_idle_compaction_enabled = %q, want off by default", app.Initial.Settings["chat_idle_compaction_enabled"])
	}
}
