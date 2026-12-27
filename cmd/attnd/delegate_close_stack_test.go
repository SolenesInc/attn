package main_test

import (
	"os"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAClosedAgentsSeedIsFreeForTheNextDelegationThoughItNeverStartedATurn(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	killing := s.PauseAt(pausepoint.SessionTeardownKilling)
	s.Start()
	app := s.App()
	request := delegationOfAPlantedSeed(t, s)
	boot := s.HoldNextBoot()
	closed, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	boot.Await()
	defer boot.Release()
	awaitLaunchEnded(app, closed.SessionID)
	if err := s.Client().Unregister(closed.SessionID); err != nil {
		t.Fatal(err)
	}
	killing.Await()
	defer killing.Release()

	request.RequestID = "again"
	next, err := s.Client().Delegate(request)
	if err != nil || next.SessionID == closed.SessionID {
		t.Fatalf("after its agent closed, the seed's next delegation = %+v, %v; want a new agent", next, err)
	}
}

func TestASeedIsFreeForTheNextDelegationOnceACloseCutsItsAgentsLaunch(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	launching := s.PauseAt(pausepoint.LaunchTerminalStarted)
	closing := s.PauseAt(pausepoint.LaunchCloseWaiting)
	failing := s.PauseAt(pausepoint.DelegationFailing)
	s.Start()
	request := delegationOfAPlantedSeed(t, s)
	cut, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	launching.Await()
	closed := make(chan error, 1)
	go func() { closed <- s.Client().Unregister(cut.SessionID) }()
	closing.Await()
	closing.Release()
	launching.Release()
	if err := <-closed; err != nil {
		t.Fatal(err)
	}
	failing.Await()
	defer failing.Release()

	request.RequestID = "again"
	next, err := s.Client().Delegate(request)
	if err != nil || next.SessionID == cut.SessionID {
		t.Fatalf("after a close cut its agent's launch, the seed's next delegation = %+v, %v; want a new agent", next, err)
	}
}

func TestAnAgentClosesWhileItsDelegationRecoversFromARestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Codex))
	s.Start()
	app := s.App()
	request := delegationOfAPlantedSeed(t, s)
	boot := s.HoldNextBoot()
	accepted, err := s.Client().StartDelegation(request)
	if err != nil {
		t.Fatal(err)
	}
	boot.Await()
	defer boot.Release()
	awaitLaunchEnded(app, accepted.SessionID)
	s.Stop()

	recovering := s.PauseAt(pausepoint.DelegationLaunchRecovering)
	closing := s.PauseAt(pausepoint.SessionTeardownPrepared)
	s.Start()
	recovering.Await()
	closed := make(chan error, 1)
	go func() { closed <- s.Client().Unregister(accepted.SessionID) }()
	closing.Await()
	recovering.Release()
	closing.Release()
	if err := <-closed; err != nil {
		t.Fatal(err)
	}
}

func awaitLaunchEnded(app *testworld.Peer, id protocol.SessionID) {
	app.T.Helper()
	testworld.AwaitSession(app, string(id), func(s protocol.Session) bool { return s.Launch == nil })
}

func delegationOfAPlantedSeed(t *testing.T, s *testworld.Stack) protocol.DelegateMessage {
	t.Helper()
	cwd := s.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	s.SetCodexFolderTrust(cwd, "trusted")
	planted, err := s.Client().SeedPlant("", "Say hello", "Say hello to the team.", "", "")
	if err != nil {
		t.Fatal(err)
	}
	return protocol.DelegateMessage{
		Cmd: protocol.CmdDelegate, RequestID: "first", Cwd: cwd, Agent: protocol.Ptr("codex"),
		Assignment: protocol.DelegateAssignment{Kind: protocol.DelegateAssignmentKindSeed, SeedID: protocol.Ptr(planted.ID)},
	}
}
