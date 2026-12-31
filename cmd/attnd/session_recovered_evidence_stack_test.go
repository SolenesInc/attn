package main_test

import (
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestACodexReviewerKeepsAnsweringBriefApprovalsUnseenAfterADaemonRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Start()
	app := s.App()
	requestID := uuid.NewString()
	set := testworld.Request(app, protocol.SetSettingMessage{Cmd: protocol.CmdSetSetting, Key: "auto_approve_enabled", Value: "true", RequestID: protocol.Ptr(requestID)},
		protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return protocol.Deref(m.RequestID) == requestID })
	if !protocol.Deref(set.Success) {
		t.Fatalf("turn the reviewer on: %s", protocol.Deref(set.Error))
	}
	session := s.Spawn(app, fakeagent.Codex, s.Path("shop"))
	codex := s.Launched(session)
	app.TypeLine(session, "run the migration")
	codex.Prompted()
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })

	s.Stop()
	s.Start()
	app = s.App()
	codex.AskApproval()
	app.AwaitScreen(session, "Allow the command to run?")
	codex.Dismiss()
	codex.Reply("Ran it. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(x protocol.Session) bool { return x.State == protocol.SessionStateIdle })
	for _, e := range app.Received() {
		if e.Session != nil && string(e.Session.ID) == session && e.Session.State == protocol.SessionStatePendingApproval {
			t.Fatal("after the restart the app saw an approval the reviewer answered inside its dwell")
		}
	}
}

func claudeAtWork(t *testing.T, s *testworld.Stack, app *testworld.Peer, repo string) (string, *fakeagent.Run) {
	t.Helper()
	id := s.Spawn(app, fakeagent.Claude, s.Path(repo), func(m *protocol.SpawnSessionMessage) { m.InitialPrompt = protocol.Ptr("add a discount field") })
	run := s.Launched(id)
	run.Prompted()
	testworld.AwaitSession(app, id, func(x protocol.Session) bool { return x.State == protocol.SessionStateWorking })
	return id, run
}
