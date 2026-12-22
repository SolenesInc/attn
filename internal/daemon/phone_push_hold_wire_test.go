package daemon_test

import (
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const holdIdleLimit = 90 * time.Second

type holdWorld struct {
	*world
	app   *testworld.Peer
	cli   *client.Client
	phone *pushedPhone
}

func newHoldWorld(t *testing.T) *holdWorld {
	t.Helper()
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	return &holdWorld{world: w, app: app, cli: cli, phone: phone}
}

func (h *holdWorld) report(msg protocol.SetClientPresenceMessage) {
	h.T.Helper()
	msg.Cmd = protocol.CmdSetClientPresence
	h.app.Send(msg)
	before := len(h.app.Log())
	h.app.Send(protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet})
	testworld.AwaitSince(h.app, before, protocol.EventPhonesUpdated, func(protocol.PhonesUpdatedMessage) bool { return true })
}

func (h *holdWorld) typeAtTheComputer() {
	h.T.Helper()
	h.report(protocol.SetClientPresenceMessage{Visible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
}

func (h *holdWorld) awaitHeld() {
	h.T.Helper()
	h.awaitTimer(daemon.PhonePushReleaseTimer)
}

func (h *holdWorld) expectNothing() {
	h.T.Helper()
	select {
	case push := <-h.phone.cloud.Pushes():
		note, _ := h.phone.phone.OpenPush(push)
		h.T.Fatalf("the phone got %s %q while you were at the computer", note.Kind, note.Text)
	default:
	}
}

func (h *holdWorld) ask(session, subject string) string {
	h.T.Helper()
	asked, err := h.cli.AskOpen(protocol.SessionID(session), "", ":::question\n"+subject+"\n- [ ] Yes\n- [ ] No\n:::\n", "", h.Path(session))
	if err != nil {
		h.T.Fatalf("%s asks: %v", session, err)
	}
	return asked.ID
}

func (h *holdWorld) answer(askID string) {
	h.T.Helper()
	id := uuid.NewString()
	answered := testworld.Request(h.app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: id, AskID: askID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == id })
	if answered.Error != nil {
		h.T.Fatalf("ask_answer: %s", *answered.Error)
	}
}

func (h *holdWorld) stoppedAgent() (protocol.Session, *fakeagent.Run) {
	h.T.Helper()
	_, agent, owed := owingIdleAgent(h.phone.t, h.world, h.app, h.cli)
	settled := settleFromApp(h.app, owed)
	h.typeAtTheComputer()
	return userRunStops(h.app, agent, settled, "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->"), agent
}

func (h *holdWorld) answerTheStop(stopped protocol.Session, agent *fakeagent.Run) {
	h.T.Helper()
	h.app.TypeLine(string(stopped.ID), "yes")
	agent.Prompted()
	working := testworld.AwaitStateAfter(h.app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.Reply("Landed. <!-- attn:state=idle -->")
	testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
}

func (h *holdWorld) atWork() (string, *fakeagent.Run, protocol.Session) {
	h.T.Helper()
	session, agent, owed := owingIdleAgent(h.phone.t, h.world, h.app, h.cli)
	settled := settleFromApp(h.app, owed)
	h.typeAtTheComputer()
	h.app.TypeLine(session, "rebase")
	agent.Prompted()
	return session, agent, testworld.AwaitStateAfter(h.app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
}

func (h *holdWorld) releasesAtTheLimit(kind, text string) {
	h.T.Helper()
	h.advance(holdIdleLimit - 30*time.Second)
	h.expectNothing()
	h.advance(30 * time.Second)
	h.phone.expect(kind, text)
}

func TestAPushWaitsWhileYouAreAtTheComputerAndGoesOutWhenPresenceLapses(t *testing.T) {
	for _, c := range []struct {
		kind, text string
		happen     func(h *holdWorld)
	}{
		{"waiting", "Should I land this?", func(h *holdWorld) { h.stoppedAgent() }},
		{"run_failed", "", func(h *holdWorld) {
			_, agent, working := h.atWork()
			agent.ProgramStatus("state=error:app=claude-code")
			testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
		}},
		{"needs_approval", "", func(h *holdWorld) {
			_, agent, working := h.atWork()
			agent.AskApproval()
			testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
		}},
		{"ask", "Ship it?", func(h *holdWorld) {
			h.typeAtTheComputer()
			h.ask("reviewer", "Ship it?")
		}},
	} {
		t.Run(c.kind, func(t *testing.T) {
			h := newHoldWorld(t)
			c.happen(h)
			h.awaitHeld()
			h.expectNothing()
			h.releasesAtTheLimit(c.kind, c.text)
		})
	}
}

func TestInputDuringAHoldMovesTheReleaseToOneIdleLimitAfterIt(t *testing.T) {
	h := newHoldWorld(t)
	h.typeAtTheComputer()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.advance(60 * time.Second)
	h.typeAtTheComputer()
	h.awaitHeld()
	h.advance(holdIdleLimit - 60*time.Second)
	h.expectNothing()
	h.advance(30 * time.Second)
	h.expectNothing()
	h.advance(30 * time.Second)
	h.phone.expect("ask", "Ship it?")
}

func TestAHeldPushYouHandledAtTheComputerIsNeverSent(t *testing.T) {
	for _, c := range []struct {
		name   string
		handle func(h *holdWorld)
	}{
		{"an answered ask", func(h *holdWorld) {
			h.typeAtTheComputer()
			asked := h.ask("reviewer", "Ship it?")
			h.awaitHeld()
			h.answer(asked)
		}},
		{"a turn you settled", func(h *holdWorld) {
			stopped, _ := h.stoppedAgent()
			h.awaitHeld()
			settleFromApp(h.app, stopped)
		}},
		{"a stop you answered", func(h *holdWorld) {
			stopped, agent := h.stoppedAgent()
			h.awaitHeld()
			h.answerTheStop(stopped, agent)
		}},
		{"a stop you answered while phone pushes were paused", func(h *holdWorld) {
			stopped, agent := h.stoppedAgent()
			h.awaitHeld()
			setBusConsumerEnabled(h.phone.t, h.app, "phone_push", false)
			h.answerTheStop(stopped, agent)
			setBusConsumerEnabled(h.phone.t, h.app, "phone_push", true)
		}},
		{"an approval you answered", func(h *holdWorld) {
			session, agent, working := h.atWork()
			agent.AskApproval()
			pending := testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
			h.awaitHeld()
			h.app.AwaitScreen(session, "Allow the command to run?")
			h.app.TypeLine(session, "1")
			agent.Answered()
			testworld.AwaitStateAfter(h.app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newHoldWorld(t)
			registerSessions(t, h.world, h.cli, "asker")
			c.handle(h)
			h.ask("asker", "Still here?")
			h.awaitHeld()
			h.releasesAtTheLimit("ask", "Still here?")
			h.expectNothing()
		})
	}
}

func TestAHeldStopIsSentWhenANotificationRunSettledItsTurn(t *testing.T) {
	h := newHoldWorld(t)
	stopped, agent := h.stoppedAgent()
	h.awaitHeld()
	working, _ := notificationRunStarts(t, h.app, h.cli, agent, string(stopped.ID), stopped, "the review is in")
	notificationRunSettled(h.app, working)
	h.releasesAtTheLimit("waiting", "Should I land this?")
}

func TestAReleasedTurnTheAgentOpenedDoesNotPushAgainForANotificationsStop(t *testing.T) {
	h := newHoldWorld(t)
	session, agent, owed := owingIdleAgent(t, h.world, h.app, h.cli)
	settled := settleFromApp(h.app, owed)
	h.typeAtTheComputer()
	working, _ := notificationRunStarts(t, h.app, h.cli, agent, session, settled, "the migration failed")
	if opened, err := h.cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
		t.Fatalf("attn turn open while working = %+v, %v; want it to open at the stop", opened, err)
	}
	agent.Reply("The migration needs your call. <!-- attn:state=waiting_input -->")
	stopped := testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	h.awaitHeld()
	h.releasesAtTheLimit("waiting", "The migration needs your call.")
	notifWorking, _ := notificationRunStarts(t, h.app, h.cli, agent, session, stopped, "the review is in")
	agent.Reply("Noted. <!-- attn:state=waiting_input -->")
	testworld.AwaitStateAfter(h.app, notifWorking, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	h.ask("reviewer", "Still here?")
	h.phone.expect("ask", "Still here?")
}

func TestAHeldPushSurvivesARestartAndGoesOutOneIdleLimitAfterTheStart(t *testing.T) {
	h := newHoldWorld(t)
	asker, _ := mailIdleAgent(h.world, h.app, "docs")
	h.typeAtTheComputer()
	h.ask(asker, "Ship it?")
	h.awaitHeld()
	h.restart()
	h.app, h.cli = h.TrustedApp(), h.Client()
	h.awaitHeld()
	h.releasesAtTheLimit("ask", "Ship it?")
}

func TestTurningTheHoldOffSendsWhatIsHeldAndPushesAtOnce(t *testing.T) {
	h := newHoldWorld(t)
	h.typeAtTheComputer()
	h.ask("reviewer", "Held?")
	h.awaitHeld()
	setSetting(t, h.app, "phone_hold_at_computer", "false")
	h.phone.expect("ask", "Held?")
	h.ask("reviewer", "At once?")
	h.phone.expect("ask", "At once?")
}

func TestAHeldPushDueWhileTheLinkIsDownGoesOutWhenItReturns(t *testing.T) {
	h := newHoldWorld(t)
	h.typeAtTheComputer()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	before := len(h.app.Log())
	restore := h.phone.cloud.Outage()
	testworld.AwaitSince(h.app, before, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State != protocol.PhoneLinkStateConnected
	})
	h.advance(holdIdleLimit + 10*time.Minute)
	h.expectNothing()
	restore()
	h.phone.expect("ask", "Ship it?")
}

func TestTurningPhoneAccessOffDropsWhatIsHeld(t *testing.T) {
	h := newHoldWorld(t)
	h.typeAtTheComputer()
	h.ask("reviewer", "Held?")
	h.awaitHeld()
	setSetting(t, h.app, "phone_access_enabled", "false")
	setSetting(t, h.app, "phone_access_enabled", "true")
	testworld.Await(h.app, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	h.advance(holdIdleLimit)
	h.ask("reviewer", "After?")
	h.phone.expect("ask", "After?")
}

func TestAShorterIdleLimitReleasesAHeldPushThatIsAlreadyDue(t *testing.T) {
	h := newHoldWorld(t)
	h.typeAtTheComputer()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.advance(70 * time.Second)
	h.expectNothing()
	setSetting(t, h.app, "activity.presence_idle_seconds", "60")
	h.phone.expect("ask", "Ship it?")
}

func setBusConsumerEnabled(t *testing.T, app *testworld.Peer, consumer string, enabled bool) {
	t.Helper()
	requestID := consumer + time.Now().String()
	result := testworld.Request(app, protocol.BusSetConsumerEnabledMessage{
		Cmd: protocol.CmdBusSetConsumerEnabled, RequestID: requestID, Consumer: consumer, Enabled: enabled,
	}, protocol.EventBusSetConsumerEnabledResult, func(m protocol.BusSetConsumerEnabledResultMessage) bool { return m.RequestID == requestID })
	if !result.Success {
		t.Fatalf("set %s enabled=%t: %s", consumer, enabled, protocol.Deref(result.Error))
	}
}
