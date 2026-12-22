package daemon_test

import (
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestALaunchCutShortByADaemonCrashResumesAfterTheRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.StartCrashingAt("launch-step-running-crash")
	app := s.App()
	id := sendSpawn(t, app, fakeagent.Claude, s.Path("shop"))
	s.AwaitCrash()

	s.Start()
	app = s.App()
	testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool { return x.Launch == nil })
	s.Launched(id)
	if !app.Placed(id) {
		t.Errorf("the resumed launch's session has no pane")
	}
}

func TestALaunchCutShortAfterItsTerminalStartedKeepsThatTerminalAfterTheRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	started := s.PauseAt(pausepoint.LaunchTerminalStarted)
	boot := s.HoldNextBoot()
	s.Start()
	app := s.App()
	id := sendSpawn(t, app, fakeagent.Claude, s.Path("shop"))
	started.Await()
	boot.Await()
	s.Kill()

	s.Start()
	app = s.App()
	settled := testworld.AwaitSessionFromConnect(app, id, func(x protocol.Session) bool {
		return x.Launch == nil || strings.Contains(launchShape(x.Launch), "failed")
	})
	if settled.Launch != nil {
		t.Fatalf("after the restart the launch is %s: %+v; want it finished on the terminal that outlived the daemon", launchShape(settled.Launch), settled.Launch)
	}
	boot.Release()
	s.Launched(id)
	if !app.Placed(id) {
		t.Errorf("the resumed launch's session has no pane")
	}
}

func TestADelegatedChatLaunchCutShortByADaemonCrashResumesAndConfirmsItsFirstTurn(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Start()
	setSetting(t, s.App(), "chat_agents_enabled", "true")
	cwd := s.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	s.Stop()

	s.StartCrashingAt("launch-step-running-crash")
	request := brief(cwd, "# Retry tax\n\nImplement the retry tax")
	request.Agent = protocol.Ptr(string(fakeagent.Codex))
	request.Kind = protocol.Ptr(protocol.SessionKindChat)
	op, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatalf("start delegated chat: %v", err)
	}
	s.AwaitCrash()

	s.Start()
	app := s.App()
	settled, err := s.Client().AwaitDelegation(op, func(*protocol.DelegationOperation) {})
	if err != nil {
		t.Fatalf("await recovered delegated chat: %v", err)
	}
	if settled.State != protocol.DelegationOperationStateCompleted || settled.Result == nil {
		t.Fatalf("recovered delegated chat operation = %+v, want completed with result", settled)
	}
	if settled.Result.FirstTurnAt == nil || protocol.Deref(settled.Result.FirstTurnUnconfirmed) != "" {
		t.Fatalf("recovered delegated chat first turn = at %v unconfirmed %q, want confirmed", protocol.Deref(settled.Result.FirstTurnAt), protocol.Deref(settled.Result.FirstTurnUnconfirmed))
	}
	session := string(settled.Result.SessionID)
	testworld.AwaitSessionFromConnect(app, session, func(x protocol.Session) bool { return x.Launch == nil && x.State == protocol.SessionStateIdle })
	if got := s.AwaitACPRead(acpPrompt).Text; !strings.Contains(got, "Retry tax") || !strings.Contains(got, settled.Result.SeedID) {
		t.Fatalf("recovered delegated chat took prompt %q, want the assignment for %q (%s)", got, "Retry tax", settled.Result.SeedID)
	}
}
