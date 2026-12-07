package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnalyticsIsOffByDefaultAndTheFirstEnableCreatesTheInstallSecretOnce(t *testing.T) {
	w := newWorld(t)
	secretPath := filepath.Join(w.Dir, "analytics-secret")

	app := w.App()
	settings := testworld.Request(app, protocol.GetSettingsMessage{Cmd: protocol.CmdGetSettings}, protocol.EventSettingsUpdated,
		func(protocol.SettingsUpdatedMessage) bool { return true })
	if settings.Settings["analytics.enabled"] != "false" {
		t.Fatalf("analytics.enabled by default = %v, want false", settings.Settings["analytics.enabled"])
	}
	if _, err := os.Stat(secretPath); !os.IsNotExist(err) {
		t.Fatalf("the install secret exists before analytics was ever enabled: %v", err)
	}

	setAnalyticsEnabled(app, "true")
	info, err := os.Stat(secretPath)
	if err != nil {
		t.Fatalf("enabling analytics left no install secret: %v", err)
	}
	if info.Mode().Perm() != 0o600 {
		t.Errorf("the install secret's mode = %v, want 0600", info.Mode().Perm())
	}
	first := readSecret(t, secretPath)
	if len(first) != 64 {
		t.Errorf("the install secret = %d hex characters, want 64 (32 bytes)", len(first))
	}

	setAnalyticsEnabled(app, "false")
	setAnalyticsEnabled(app, "true")
	w.restart()
	if again := readSecret(t, secretPath); again != first {
		t.Errorf("the install secret changed across a toggle and a restart: %q, then %q", first, again)
	}
}

func TestRunsRecordNothingWhileAnalyticsIsOffAndNothingOfARunThatBeganBeforeItWasTurnedOn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	session, agent, working := mailAgentAtWork(w, app, "shop", "find the flaky test")
	stopped := runEnds(w, app, agent, working, "It races the tax lookup. <!-- attn:state=idle -->")
	if listed := listAnalyticsRecords(app, protocol.ListAnalyticsRecordsMessage{Limit: 100}); len(listed.Records) != 0 {
		t.Fatalf("a run with analytics off left %d outbox records, want none: %+v", len(listed.Records), listed.Records)
	}

	startRun := func(after protocol.Session, prompt string) protocol.Session {
		after = settleFromApp(app, after)
		app.TypeLine(session, prompt)
		agent.Prompted()
		return testworld.AwaitStateAfter(app, after, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	}
	working = startRun(stopped, "fix it")
	setAnalyticsEnabled(app, "true")
	stopped = runEnds(w, app, agent, working, "Fixed the race. <!-- attn:state=idle -->")
	working = startRun(stopped, "add a regression test")
	capturedReply := "Added the test. <!-- attn:state=idle -->"
	runEnds(w, app, agent, working, capturedReply)

	var got []string
	for _, run := range runRecords(t, w, app, session) {
		got = append(got, run.String())
	}
	want := []string{fmt.Sprintf("started_by=user ended=idle opened_turn=true approvals=0 usage=known tokens=%d harness=claude", claudeTokens(capturedReply))}
	if !slices.Equal(got, want) {
		t.Fatalf("run records %q, want only the run captured throughout: %q", got, want)
	}
}

func setAnalyticsEnabled(app *testworld.Peer, value string) {
	app.T.Helper()
	requestID := uuid.NewString()
	answer := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "analytics.enabled", Value: value, RequestID: protocol.Ptr(requestID)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == requestID })
	if !protocol.Deref(answer.Success) {
		app.T.Fatalf("setting analytics.enabled=%s refused: %s", value, protocol.Deref(answer.Error))
	}
}

func readSecret(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func requestAnalyticsRecords(app *testworld.Peer, msg protocol.ListAnalyticsRecordsMessage) protocol.ListAnalyticsRecordsResultMessage {
	app.T.Helper()
	requestID := uuid.NewString()
	msg.Cmd, msg.RequestID = protocol.CmdListAnalyticsRecords, protocol.Ptr(requestID)
	return testworld.Request(app, msg, protocol.EventListAnalyticsRecordsResult,
		func(r protocol.ListAnalyticsRecordsResultMessage) bool { return r.RequestID == requestID })
}

func listAnalyticsRecords(app *testworld.Peer, msg protocol.ListAnalyticsRecordsMessage) protocol.ListAnalyticsRecordsResultMessage {
	app.T.Helper()
	listed := requestAnalyticsRecords(app, msg)
	if !listed.Success {
		app.T.Fatalf("list analytics records refused: %s", protocol.Deref(listed.Error))
	}
	return listed
}
