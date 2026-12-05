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
		"crew.mail_start_window_seconds": "43200",
		"projects_directory":             "~/projects",
		"theme":                          "dark",
	} {
		if got := app.Initial.Settings[key]; got != want {
			t.Errorf("the app first sees %s = %q, want %q", key, got, want)
		}
	}

	for _, refused := range []struct{ key, value string }{
		{"crew.mail_start_window_seconds", "59"},
		{"crew.mail_start_window_seconds", "604801"},
		{"outpost_state", "elsewhere"},
		{"default_context_window_cap_codex", "1"},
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
		"queue_mode_enabled":               "true",
		"default_context_window_cap_codex": "128000",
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

	w.restart()
	for key, want := range map[string]string{
		"queue_mode_enabled":               "true",
		"crew.mail_start_window_seconds":   "43200",
		"default_context_window_cap_codex": "128000",
		"theme":                            "dark",
		"projects_directory":               "~/projects",
	} {
		if got := w.App().Initial.Settings[key]; got != want {
			t.Errorf("after a restart %s = %q, want %q", key, got, want)
		}
	}
}

func TestQuickCaptureShortcutIsDurableAndCanBeDisabled(t *testing.T) {
	w := newWorld(t)
	for _, binding := range []string{"Control+Alt+B", ""} {
		app := w.App()
		ack := trySetSetting(app, "capture.shortcut", binding)
		if !protocol.Deref(ack.Success) || protocol.Deref(ack.ChangedKey) != "capture.shortcut" {
			t.Fatalf("capture shortcut %q was refused: %+v", binding, ack)
		}
		w.restart()
		got, exists := w.App().Initial.Settings["capture.shortcut"]
		if !exists || got != binding {
			t.Fatalf("restarted shortcut = %q (present=%v), want %q", got, exists, binding)
		}
	}
}

func TestHiddenSessionsQueueByDefaultUntilTheUserTurnsThatOff(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	const key = "queue_show_hidden_sessions"
	if got := app.Initial.Settings[key]; got != "true" {
		t.Fatalf("a fresh daemon says %s = %v, want true", key, got)
	}
	set := func(value string) {
		t.Helper()
		if answer := trySetSetting(app, key, value); !protocol.Deref(answer.Success) {
			t.Fatalf("set %s = %s: %s", key, value, protocol.Deref(answer.Error))
		}
	}
	set("false")
	w.restart()
	app = w.App()
	if got := app.Initial.Settings[key]; got != "false" {
		t.Fatalf("after turning it off and restarting, %s = %v, want false", key, got)
	}
	set("true")
	if got := w.App().Initial.Settings[key]; got != "true" {
		t.Fatalf("after turning it back on, %s = %v, want true", key, got)
	}
}
