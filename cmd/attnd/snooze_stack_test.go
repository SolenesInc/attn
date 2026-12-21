package main_test

import (
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestASnoozeTheDaemonCrashedWhileWakingWakesAfterTheRestart(t *testing.T) {
	t.Parallel()
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.StartCrashingAt("snooze-wake-running")
	app := s.App()
	id := s.Spawn(app, fakeagent.Claude, s.Path("cart"))
	agent := s.Launched(id)
	app.TypeLine(id, "add a discount field")
	agent.Prompted()
	agent.Reply("Before or after tax? <!-- attn:state=waiting_input -->")
	testworld.AwaitSession(app, id, func(x protocol.Session) bool {
		return x.State == protocol.SessionStateWaitingInput && protocol.Deref(x.TurnOwed)
	})
	snooze(s, app, id, 100*time.Millisecond)
	testworld.AwaitSession(app, id, func(x protocol.Session) bool { return protocol.Deref(x.TurnSnoozedUntil) != "" })
	s.AwaitTimer("monitorSnoozeWake")
	s.Advance(100 * time.Millisecond)
	s.AwaitCrash()

	s.Start()
	app = s.App()
	var came protocol.Session
	for _, x := range app.Initial.Sessions {
		if string(x.ID) == id {
			came = x
		}
	}
	if !protocol.Deref(came.TurnOwed) {
		came = testworld.AwaitSession(app, id, func(x protocol.Session) bool { return protocol.Deref(x.TurnOwed) })
	}
	if came.State != protocol.SessionStateWaitingInput || protocol.Deref(came.TurnSnoozedUntil) != "" {
		t.Errorf("after the restart the session is %s, snoozed until %q; want it waiting with its lapsed snooze woken", came.State, protocol.Deref(came.TurnSnoozedUntil))
	}
}

func snooze(s *testworld.Stack, app *testworld.Peer, id string, lasting time.Duration) {
	until := s.Now().Add(lasting).Format(time.RFC3339Nano)
	app.Send(protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: protocol.SessionID(id), Until: until})
}
