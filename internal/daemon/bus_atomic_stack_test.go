package daemon_test

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASettingCommittedBeforeACrashStillReachesDurableConsumersOnRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t)
	s.Start()
	setAnalyticsEnabled(s.App(), "true")
	s.Stop()

	announce := s.PauseAt(pausepoint.BusAnnounce)
	s.Start()
	app := s.App()
	app.Send(protocol.SetSettingMessage{
		Cmd:       protocol.CmdSetSetting,
		Key:       "theme",
		Value:     "light",
		RequestID: protocol.Ptr("crash-setting"),
	})
	announce.Await()
	s.Kill()
	announce.Release()

	handled := s.PassesOf(pausepoint.BusEventHandled)
	s.Start()
	app = s.App()
	if got := app.Initial.Settings["theme"]; got != "light" {
		t.Fatalf("after restart theme = %v, want light", got)
	}

	mirroredTheme := func() bool {
		page := listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 1000})
		for _, row := range page.Records {
			var record analytics.Record
			if err := json.Unmarshal([]byte(row.Record), &record); err != nil {
				t.Fatalf("outbox row %d is not a record: %v", row.ID, err)
			}
			if record.Name == "setting.changed" && record.Subject == "theme" {
				return true
			}
		}
		return false
	}
	for !mirroredTheme() {
		select {
		case <-handled:
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("analytics-mirror did not record theme setting.changed after restart within %s (status=%+v)", fakeagent.HangGuard, busStatus(t, app))
		}
	}
}
