package daemon_test

import (
	"testing"

	"github.com/victorarias/attn/internal/protocol"
)

func TestASettingIsAcknowledgedOnlyOnceItPersistsAndRefusalsLeaveItUnchanged(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	for key, want := range map[string]string{
		"queue_mode_enabled":             "false",
		"queue_quiet_notifications":      "true",
		"activity.presence_idle_seconds": "90",
		"projects_directory":             "~/projects",
		"theme":                          "dark",
		"worktree_cleanup_idle_days":     "14",
	} {
		if got := app.Initial.Settings[key]; got != want {
			t.Errorf("the app first sees %s = %q, want %q", key, got, want)
		}
	}

	for _, refused := range []struct{ key, value string }{
		{"activity.presence_idle_seconds", "59"},
		{"activity.presence_idle_seconds", "3601"},
		{"worktree_cleanup_idle_days", "0"},
		{"worktree_cleanup_idle_days", "366"},
		{"worktree_cleanup_idle_days", "a week"},
		{"outpost_state", "elsewhere"},
		{"default_terminal_context_window_cap_codex", "1"},
	} {
		ack := trySetSetting(app, refused.key, refused.value)
		if protocol.Deref(ack.Success) || protocol.Deref(ack.Error) == "" || protocol.Deref(ack.ChangedKey) != refused.key {
			t.Errorf("set %s = %s acknowledged %+v, want a failure naming its reason", refused.key, refused.value, ack)
		}
		if got, was := w.App().Initial.Settings[refused.key], app.Initial.Settings[refused.key]; got != was {
			t.Errorf("the refused %s = %s changed the setting from %q to %q", refused.key, refused.value, was, got)
		}
	}

	for key, value := range map[string]string{
		"queue_mode_enabled":                        "true",
		"default_terminal_context_window_cap_codex": "128000",
	} {
		if ack := trySetSetting(app, key, value); !protocol.Deref(ack.Success) || protocol.Deref(ack.ChangedKey) != key {
			t.Errorf("set %s = %s acknowledged %+v, want success", key, value, ack)
		}
		if got := w.App().Initial.Settings[key]; got != value {
			t.Errorf("once set %s = %s was acknowledged, a new app reads %q", key, value, got)
		}
	}

	defaults := map[string]string{"theme": "dark", "projects_directory": "~/projects"}
	for key, changed := range map[string]string{"theme": "light", "projects_directory": t.TempDir()} {
		for _, value := range []string{changed, ""} {
			if ack := trySetSetting(app, key, value); !protocol.Deref(ack.Success) {
				t.Errorf("set %s = %q acknowledged %+v, want success", key, value, ack)
			}
		}
		if got := w.App().Initial.Settings[key]; got != defaults[key] {
			t.Errorf("after setting %s back to empty a new app reads %q, want its default %q", key, got, defaults[key])
		}
	}

	for _, binding := range []string{"Control+Alt+B", ""} {
		if ack := trySetSetting(app, "capture.shortcut", binding); !protocol.Deref(ack.Success) || protocol.Deref(ack.ChangedKey) != "capture.shortcut" {
			t.Errorf("set capture.shortcut = %q acknowledged %+v, want success", binding, ack)
		}
	}

	w.restart()
	if got, exists := w.App().Initial.Settings["capture.shortcut"]; !exists || got != "" {
		t.Errorf("after a restart capture.shortcut = %q (present %v), want it present and empty, the shortcut off", got, exists)
	}
	for key, want := range map[string]string{
		"queue_mode_enabled":                        "true",
		"activity.presence_idle_seconds":            "90",
		"default_terminal_context_window_cap_codex": "128000",
		"theme":              "dark",
		"projects_directory": "~/projects",
	} {
		if got := w.App().Initial.Settings[key]; got != want {
			t.Errorf("after a restart %s = %q, want %q", key, got, want)
		}
	}
}
