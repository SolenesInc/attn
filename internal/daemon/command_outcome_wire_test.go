package daemon_test

import (
	"encoding/json"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func outcomeOf(app *testworld.Peer, cmd any, requestID string) protocol.CommandOutcomeEvent {
	app.T.Helper()
	return testworld.Request(app, cmd, protocol.EventCommandOutcome, func(e protocol.CommandOutcomeEvent) bool { return e.RequestID == requestID })
}

func TestACommandCarryingARequestIDIsAnsweredWithHowItEndedAtTheHome(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	other := w.App()
	session := w.Spawn(app, fakeagent.Claude, w.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr("shop") })
	w.Launched(session)
	id := protocol.SessionID(session)

	blank := outcomeOf(app, protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: id, Label: " ", RequestID: protocol.Ptr("blank")}, "blank")
	if blank.Outcome != protocol.CommandOutcomeRefused || protocol.Deref(blank.Reason) == "" {
		t.Errorf("a blank rename = %+v, want refused with the reason", blank)
	}
	renamed := outcomeOf(app, protocol.RenameSessionMessage{Cmd: protocol.CmdRenameSession, SessionID: id, Label: "store", RequestID: protocol.Ptr("rename")}, "rename")
	if renamed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("a rename = %+v, want ok", renamed)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.Label == "store" })

	first := outcomeOf(app, protocol.SetSessionPriorityMessage{Cmd: protocol.CmdSetSessionPriority, SessionID: id, Priority: true, RequestID: protocol.Ptr("first")}, "first")
	if first.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("putting the session first = %+v, want ok", first)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return protocol.Deref(s.Priority) })

	until := time.Now().Add(2 * time.Hour).UTC().Format(time.RFC3339)
	snoozed := outcomeOf(app, protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: id, Until: until, RequestID: protocol.Ptr("snooze")}, "snooze")
	if snoozed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("a snooze = %+v, want ok", snoozed)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil != nil })
	waited := outcomeOf(app, protocol.WaitSessionMessage{Cmd: protocol.CmdWaitSession, SessionID: id, Until: time.Now().Add(2 * time.Hour).UTC(), RequestID: protocol.Ptr("wait")}, "wait")
	if waited.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("a wait the home takes answers ok, got %+v", waited)
	}
	past := outcomeOf(app, protocol.WaitSessionMessage{Cmd: protocol.CmdWaitSession, SessionID: id, Until: time.Now().Add(-time.Hour).UTC(), RequestID: protocol.Ptr("past")}, "past")
	if past.Outcome != protocol.CommandOutcomeRefused || past.Reason == nil || *past.Reason == "" {
		t.Fatalf("a wait until a past instant is refused with the home's reason, got %+v", past)
	}
	woken := outcomeOf(app, protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: id, RequestID: protocol.Ptr("wake")}, "wake")
	if woken.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("an unsnooze = %+v, want ok", woken)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil == nil })

	for name, cmd := range map[string]any{
		"settle":    protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: id, RequestID: protocol.Ptr("settle")},
		"countdown": protocol.CancelCountdownMessage{Cmd: protocol.CmdCancelCountdown, SessionID: id, RequestID: protocol.Ptr("countdown")},
		"reload":    protocol.ReloadSessionMessage{Cmd: protocol.CmdReloadSession, ID: id, Cols: 80, Rows: 24, RequestID: protocol.Ptr("reload")},
	} {
		answer := outcomeOf(app, cmd, name)
		if answer.Outcome != protocol.CommandOutcomeOk && answer.Outcome != protocol.CommandOutcomeRefused {
			t.Errorf("%s = %+v, want ok or refused", name, answer)
		}
	}

	if mine := outcomeOf(other, protocol.SetSessionPriorityMessage{Cmd: protocol.CmdSetSessionPriority, SessionID: id, Priority: false, RequestID: protocol.Ptr("other")}, "other"); mine.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("the other client's own command = %+v, want ok", mine)
	}
	for _, raw := range other.Log() {
		var heard protocol.CommandOutcomeEvent
		if json.Unmarshal(raw, &heard) == nil && heard.Event == protocol.EventCommandOutcome && heard.RequestID != "other" {
			t.Errorf("another client heard an outcome it did not ask for: %s", raw)
		}
	}

	closed := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: id, RequestID: protocol.Ptr("close")}, "close")
	if closed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("a close = %+v, want ok", closed)
	}
}
