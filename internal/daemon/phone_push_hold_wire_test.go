package daemon_test

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const pushIdleLimit = 90 * time.Second

type heldPushWorld struct {
	*world
	app   *testworld.Peer
	cli   *client.Client
	phone *pushedPhone
	home  string
	asks  <-chan struct{}
}

func newHeldPushWorld(t *testing.T) *heldPushWorld {
	t.Helper()
	return heldPushWorldIn(t, true)
}

func heldPushWorldIn(t *testing.T, quiet bool, others ...fakeagent.Harness) *heldPushWorld {
	t.Helper()
	w, app, cli, phone := phonePushWorld(t, true, quiet, others...)
	setSetting(t, app, "asks_enabled", "true")
	return &heldPushWorld{world: w, app: app, cli: cli, phone: phone, home: app.SelectedProfile(), asks: w.PassesOf(pausepoint.PhonePushAskHandled)}
}

func (h *heldPushWorld) report(idle *float64) {
	h.T.Helper()
	h.app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, DashboardVisible: true, IdleSeconds: idle})
	before := len(h.app.Log())
	h.app.Send(protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet})
	testworld.AwaitSince(h.app, before, protocol.EventPhonesUpdated, func(protocol.PhonesUpdatedMessage) bool { return true })
}

func (h *heldPushWorld) useAttn() {
	h.T.Helper()
	h.report(protocol.Ptr(0.0))
}

func (h *heldPushWorld) keepUsingAttn(rounds int) {
	h.T.Helper()
	const pause = pushIdleLimit - 10*time.Second
	h.advance(pause)
	h.useAttn()
	for range rounds {
		h.advance(pause)
		h.awaitHeld()
		h.useAttn()
	}
	h.expectNothingYet()
}

func (h *heldPushWorld) ask(session, subject string) string {
	h.T.Helper()
	asked, err := h.cli.AskOpen(protocol.SessionID(session), "", ":::question\n"+subject+"\n- [ ] Yes\n- [ ] No\n:::\n", "", h.Path(session))
	if err != nil {
		h.T.Fatalf("%s asks: %v", session, err)
	}
	select {
	case <-h.asks:
	case <-time.After(fakeagent.HangGuard):
		h.T.Fatalf("the phone pushes never handled the ask of %s", session)
	}
	return asked.ID
}

func (h *heldPushWorld) answer(askID string) {
	h.T.Helper()
	id := uuid.NewString()
	answered := testworld.Request(h.app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: id, AskID: askID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == id })
	if answered.Error != nil {
		h.T.Fatalf("ask_answer: %s", *answered.Error)
	}
}

func (h *heldPushWorld) expectNothingYet() {
	h.T.Helper()
	id := uuid.NewString()
	code := testworld.Request(h.app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: id, ProfileID: h.home},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == id })
	qr := testworld.ParsePhoneQR(h.phone.t, code.PairingCode.Qr)
	socket, err := h.phone.phone.Dial(qr)
	if err != nil {
		h.T.Fatal(err)
	}
	if err := socket.Resume(qr); err != nil {
		h.T.Fatal(err)
	}
	socket.Hello()
	select {
	case push := <-h.phone.cloud.Pushes():
		note, _ := h.phone.phone.OpenPush(push)
		h.T.Fatalf("the phone got %s %q while the user was active", note.Kind, note.Text)
	default:
	}
}

func (h *heldPushWorld) awaitHeld() {
	h.T.Helper()
	h.awaitTimer(daemon.PhonePushReleaseTimer)
}

func (h *heldPushWorld) expectOnly(kind, text string) {
	h.T.Helper()
	h.phone.expect(kind, text)
	h.expectNothingYet()
}

func (h *heldPushWorld) waitingAgent() (protocol.Session, *fakeagent.Run) {
	h.T.Helper()
	_, agent, owed := owingIdleAgent(h.phone.t, h.world, h.app, h.cli)
	settled := settleFromApp(h.app, owed)
	h.useAttn()
	return userRunStops(h.app, agent, settled, "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->"), agent
}

func (h *heldPushWorld) failedAgent() protocol.Session {
	h.T.Helper()
	session, agent, owed := owingIdleAgent(h.phone.t, h.world, h.app, h.cli)
	settled := settleFromApp(h.app, owed)
	h.useAttn()
	h.app.TypeLine(session, "rebase")
	agent.Prompted()
	working := testworld.AwaitStateAfter(h.app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.ProgramStatus("state=error:app=claude-code")
	return testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
}

func TestEveryPushWaitsWhileTheUserIsActiveAndGoesOutOnceTheyStop(t *testing.T) {
	kinds := []struct {
		name, text string
		happen     func(t *testing.T, h *heldPushWorld)
	}{
		{"waiting", "Should I land this?", func(_ *testing.T, h *heldPushWorld) { h.waitingAgent() }},
		{"run_failed", "", func(_ *testing.T, h *heldPushWorld) { h.failedAgent() }},
		{"needs_approval", "", func(t *testing.T, h *heldPushWorld) {
			session, agent, owed := owingIdleAgent(t, h.world, h.app, h.cli)
			settled := settleFromApp(h.app, owed)
			h.useAttn()
			h.app.TypeLine(session, "rebase")
			agent.Prompted()
			working := testworld.AwaitStateAfter(h.app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			agent.AskApproval()
			testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
		}},
		{"ask", "Ship it?", func(_ *testing.T, h *heldPushWorld) {
			h.useAttn()
			h.ask("reviewer", "Ship it?")
		}},
	}
	for _, kind := range kinds {
		t.Run(kind.name, func(t *testing.T) {
			h := newHeldPushWorld(t)
			kind.happen(t, h)
			h.awaitHeld()
			h.keepUsingAttn(3)
			h.advance(pushIdleLimit)
			h.expectOnly(kind.name, kind.text)
		})
	}
}

func TestAHeldPushTheUserHandledIsNeverSent(t *testing.T) {
	handled := []struct {
		name   string
		handle func(t *testing.T, h *heldPushWorld)
	}{
		{"an answered ask", func(_ *testing.T, h *heldPushWorld) {
			h.useAttn()
			asked := h.ask("reviewer", "Ship it?")
			h.awaitHeld()
			h.answer(asked)
		}},
		{"a settled turn", func(_ *testing.T, h *heldPushWorld) {
			stopped, _ := h.waitingAgent()
			h.awaitHeld()
			settleFromApp(h.app, stopped)
		}},
		{"an answered approval", func(t *testing.T, h *heldPushWorld) {
			session, agent, owed := owingIdleAgent(t, h.world, h.app, h.cli)
			settled := settleFromApp(h.app, owed)
			h.useAttn()
			h.app.TypeLine(session, "rebase")
			agent.Prompted()
			working := testworld.AwaitStateAfter(h.app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			agent.AskApproval()
			pending := testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
			h.awaitHeld()
			h.app.AwaitScreen(session, "Allow the command to run?")
			h.app.TypeLine(session, "1")
			agent.Answered()
			testworld.AwaitStateAfter(h.app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
		}},
	}
	for _, c := range handled {
		t.Run(c.name, func(t *testing.T) {
			h := newHeldPushWorld(t)
			registerSessions(t, h.world, h.cli, "asker")
			c.handle(t, h)
			h.ask("asker", "Still here?")
			h.awaitHeld()
			h.advance(pushIdleLimit)
			h.expectOnly("ask", "Still here?")
		})
	}
}

func TestAHeldStopStillPushesWhenANotificationRanTheAgentAgain(t *testing.T) {
	h := heldPushWorldIn(t, false)
	stopped, agent := h.waitingAgent()
	h.awaitHeld()
	working, _ := notificationRunStarts(t, h.app, h.cli, agent, string(stopped.ID), stopped, "the review is in")
	agent.Reply("Noted. <!-- attn:state=waiting_input -->")
	testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	h.advance(pushIdleLimit)
	h.phone.expect("waiting", "Noted.")
}

func TestAHeldStopTheUserAnsweredIsNeverSent(t *testing.T) {
	for _, after := range []string{"still working", "done"} {
		t.Run(after, func(t *testing.T) {
			h := newHeldPushWorld(t)
			registerSessions(t, h.world, h.cli, "asker")
			stopped, agent := h.waitingAgent()
			h.awaitHeld()
			h.app.TypeLine(string(stopped.ID), "yes")
			agent.Prompted()
			working := testworld.AwaitStateAfter(h.app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			h.ask("asker", "Still here?")
			if after == "done" {
				agent.Reply("Landed. <!-- attn:state=idle -->")
				testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
			}
			h.awaitHeld()
			h.advance(pushIdleLimit)
			h.expectOnly("ask", "Still here?")
		})
	}
}

func (h *heldPushWorld) attnSettlesAHeldStop() (protocol.Session, protocol.Session, *fakeagent.Run) {
	h.T.Helper()
	stopped, agent := h.waitingAgent()
	h.awaitHeld()
	working, _ := notificationRunStarts(h.phone.t, h.app, h.cli, agent, string(stopped.ID), stopped, "the review is in")
	return notificationRunSettled(h.app, working), working, agent
}

func TestAHeldStopIsStillSentWhenAttnSettledItsTurnInANotificationRun(t *testing.T) {
	t.Run("still working", func(t *testing.T) {
		h := newHeldPushWorld(t)
		h.attnSettlesAHeldStop()
		h.awaitHeld()
		h.advance(pushIdleLimit)
		h.expectOnly("waiting", "Should I land this?")
	})
	t.Run("the notification run stopped", func(t *testing.T) {
		h := newHeldPushWorld(t)
		_, working, agent := h.attnSettlesAHeldStop()
		agent.Reply("Noted. <!-- attn:state=waiting_input -->")
		testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
		h.advance(pushIdleLimit)
		h.expectOnly("waiting", "Noted.")
	})
	t.Run("after a restart", func(t *testing.T) {
		h := newHeldPushWorld(t)
		settled, _, _ := h.attnSettlesAHeldStop()
		h.restart()
		h.app, h.cli = h.TrustedApp(), h.Client()
		h.awaitHeld()
		testworld.AwaitSessionFromConnect(h.app, string(settled.ID), func(s protocol.Session) bool {
			return s.State == protocol.SessionStateIdle
		})
		h.awaitLink()
		h.advance(pushIdleLimit)
		h.expectOnly("waiting", "Should I land this?")
	})
}

func TestALateSettleOfAnEarlierTurnKeepsTheHeldStopOfTheNextOne(t *testing.T) {
	for _, restarts := range []bool{false, true} {
		t.Run(fmt.Sprintf("restarts=%t", restarts), func(t *testing.T) {
			h := newHeldPushWorld(t)
			asker, _ := mailIdleAgent(h.world, h.app, "docs")
			h.ask(asker, "Handled?")
			h.phone.expect("ask", "Handled?")
			facts := h.PauseEvery(pausepoint.PhonePushStateHandling)
			session, agent, owed := owingIdleAgent(t, h.world, h.app, h.cli)
			settled := settleFromApp(h.app, owed)
			h.useAttn()
			stopped := userRunStops(h.app, agent, settled, "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
			facts.Await()
			facts.Release()
			h.awaitHeld()
			facts.Await()
			working, _ := notificationRunStarts(t, h.app, h.cli, agent, session, stopped, "the review is in")
			notificationRunSettled(h.app, working)
			facts.Release()
			h.pauses.Close()
			if restarts {
				h.restart()
				h.pauses.Close()
				h.app, h.cli = h.TrustedApp(), h.Client()
				testworld.AwaitSessionFromConnect(h.app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
				h.awaitLink()
				h.useAttn()
			}
			h.answer(h.ask(asker, "Handled?"))
			h.advance(pushIdleLimit)
			h.expectOnly("waiting", "Should I land this?")
		})
	}
}

func TestASettleAppliedTogetherWithTheNextStopKeepsThePushHeldForThatStop(t *testing.T) {
	h := newHeldPushWorld(t)
	asker, _ := mailIdleAgent(h.world, h.app, "docs")
	driver := connectDriver(t, h.world, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true, "message_delivery": true, "attributed_input": true})
	session, run := spawnDriven(h.world, h.app, driver, h.Path("shop"))
	h.ask(asker, "Handled?")
	h.phone.expect("ask", "Handled?")
	h.useAttn()
	report := func(seq uint64, state string) {
		if err := driver.state(run, seq, state); err != nil {
			t.Fatal(err)
		}
	}
	facts := h.PauseEvery(pausepoint.PhonePushStateHandling)
	report(1, protocol.StateWorking)
	report(2, protocol.StateWaitingInput)
	stopped := testworld.AwaitSession(h.app, session, func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) })
	applying := h.PauseAt(pausepoint.ConversationReportReady)
	reported := make(chan error, 1)
	go func() {
		reported <- driver.report("session.report_metadata", map[string]any{"session_id": run.SessionID, "run_id": run.RunID, "seq": 3,
			"metadata": map[string]string{"native_id": "first"}, "resume_session_id": "first"})
	}()
	applying.Await()
	h.app.Send(protocol.SettleTurnMessage{Cmd: protocol.CmdSettleTurn, SessionID: stopped.ID})
	h.useAttn()
	report(4, protocol.StateWorking)
	report(5, protocol.StateWaitingInput)
	facts.Await()
	facts.Release()
	h.awaitHeld()
	facts.Await()
	applying.Release()
	if err := <-reported; err != nil {
		t.Fatal(err)
	}
	if err := h.cli.RecordPullRequestCreated(protocol.SessionID(session), "https://github.com/acme/shop/pull/4"); err != nil {
		t.Fatal(err)
	}
	h.advance(pushIdleLimit)
	h.phone.expect("waiting", "")
	facts.Release()
}

func TestAHeldStopTheUserSettledOrAnsweredIsNeverSentAfterANotificationRun(t *testing.T) {
	for _, c := range []struct {
		name   string
		handle func(h *heldPushWorld)
	}{
		{"the user settled it before the notification run", func(h *heldPushWorld) {
			stopped, agent := h.waitingAgent()
			h.awaitHeld()
			settled := settleFromApp(h.app, stopped)
			notificationRunStarts(h.phone.t, h.app, h.cli, agent, string(stopped.ID), settled, "the review is in")
		}},
		{"the user settled it again after attn did", func(h *heldPushWorld) {
			settled, _, _ := h.attnSettlesAHeldStop()
			settleFromApp(h.app, settled)
		}},
		{"the user answered after attn settled it", func(h *heldPushWorld) {
			_, working, agent := h.attnSettlesAHeldStop()
			agent.Reply("Noted. <!-- attn:state=waiting_input -->")
			stopped := testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
			h.app.TypeLine(string(stopped.ID), "yes")
			agent.Prompted()
			testworld.AwaitStateAfter(h.app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			h := newHeldPushWorld(t)
			registerSessions(t, h.world, h.cli, "asker")
			c.handle(h)
			h.ask("asker", "Still here?")
			h.awaitHeld()
			h.advance(pushIdleLimit)
			h.expectOnly("ask", "Still here?")
		})
	}
}

func TestAHeldStopTheUserSettledIsNotSentAfterARestart(t *testing.T) {
	h := newHeldPushWorld(t)
	asker, _ := mailIdleAgent(h.world, h.app, "docs")
	stopped := h.failedAgent()
	h.awaitHeld()
	settleFromApp(h.app, stopped)
	h.ask(asker, "Still here?")
	h.awaitHeld()
	h.restart()
	h.app, h.cli = h.TrustedApp(), h.Client()
	h.awaitHeld()
	testworld.AwaitSessionFromConnect(h.app, string(stopped.ID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	h.awaitLink()
	h.advance(pushIdleLimit)
	h.expectOnly("ask", "Still here?")
}

func TestAHeldStopOfAnAppServerAgentIsDroppedOnlyWhenTheUserAnsweredIt(t *testing.T) {
	eachAppServer(t, func(t *testing.T, harness fakeagent.Harness) {
		for _, answered := range []bool{true, false} {
			t.Run(fmt.Sprintf("answered=%t", answered), func(t *testing.T) {
				h := heldPushWorldIn(t, true, harness)
				registerSessions(t, h.world, h.cli, "asker")
				session, view, server := appServerSession(t, h.world, h.app, harness)
				promptUntilWorking(h.app, session, view, server, "anything to land?")
				h.useAttn()
				server.Reply(view.ConversationID, "Should I land this? <!-- attn:state=waiting_input -->")
				testworld.AwaitSession(h.app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
				h.awaitHeld()
				if answered {
					mark := len(h.app.Log())
					h.app.TypeLine(session, "yes")
					view.Prompted()
					server.Prompted(view.ConversationID)
					testworld.AwaitSessionSince(h.app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				}
				if !answered {
					h.advance(pushIdleLimit)
					h.expectOnly("waiting", "Should I land this?")
					return
				}
				h.ask("asker", "Still here?")
				h.awaitHeld()
				h.advance(pushIdleLimit)
				h.expectOnly("ask", "Still here?")
			})
		}
	})
}

func TestInputWithAnotherProfileSelectedHoldsAPush(t *testing.T) {
	h := newHeldPushWorld(t)
	id := uuid.NewString()
	other := mustProfileRequest(h.app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: id, Name: "Other"}, id).Profile
	selectProfile(h.app, other.ID)
	h.useAttn()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.expectNothingYet()
	h.advance(pushIdleLimit)
	h.expectOnly("ask", "Ship it?")
}

func TestAReportWithoutRecentInputHoldsNoPush(t *testing.T) {
	h := newHeldPushWorld(t)
	h.report(nil)
	h.ask("reviewer", "No input yet?")
	h.phone.expect("ask", "No input yet?")
	h.report(protocol.Ptr(pushIdleLimit.Seconds()))
	h.ask("reviewer", "Idle past the limit?")
	h.phone.expect("ask", "Idle past the limit?")
}

func TestAnOlderReportDoesNotMakeAnActiveUserIdle(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.report(protocol.Ptr(600.0))
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.expectNothingYet()
}

func TestAPushGoesOutAtOnceAfterTheAppQuitLongerAgoThanTheLimit(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.app.Close()
	h.advance(pushIdleLimit)
	h.ask("reviewer", "Ship it?")
	h.phone.expect("ask", "Ship it?")
}

func TestThePushHoldSettingOffPushesAtOnceAndReleasesWhatIsHeld(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.ask("reviewer", "Held?")
	h.awaitHeld()
	h.expectNothingYet()
	setSetting(t, h.app, "phone_hold_while_active", "false")
	h.phone.expect("ask", "Held?")
	h.ask("reviewer", "At once?")
	h.phone.expect("ask", "At once?")
}

func TestAShorterIdleLimitReleasesAHeldPushThatIsAlreadyDue(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.advance(30 * time.Second)
	setSetting(t, h.app, "activity.presence_idle_seconds", "20")
	h.expectOnly("ask", "Ship it?")
}

func TestAHeldPushOlderThanTheFreshnessLimitIsStillSent(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	h.keepUsingAttn(4)
	h.advance(pushIdleLimit)
	h.expectOnly("ask", "Ship it?")
}

func TestHeldPushesSurviveARestartAndOnlyThoseStillNeededAreSent(t *testing.T) {
	h := newHeldPushWorld(t)
	stopped, _ := h.waitingAgent()
	h.awaitHeld()
	asker, _ := mailIdleAgent(h.world, h.app, "docs")
	h.ask(asker, "Still here?")
	h.awaitHeld()
	answered := h.ask(asker, "Answered later?")
	h.awaitHeld()

	h.restart()
	h.app, h.cli = h.TrustedApp(), h.Client()
	h.awaitHeld()
	testworld.AwaitSessionFromConnect(h.app, string(stopped.ID), func(s protocol.Session) bool {
		return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
	})
	h.awaitLink()
	h.answer(answered)
	h.advance(pushIdleLimit - time.Second)
	h.expectNothingYet()
	h.advance(time.Second)
	h.phone.expect("waiting", "Should I land this?")
	h.expectOnly("ask", "Still here?")
}

func (h *heldPushWorld) awaitLink() {
	h.T.Helper()
	before := len(h.app.Log())
	h.app.Send(protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet})
	testworld.AwaitSince(h.app, before, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
}

func TestAfterARestartANewPushGoesOutWhileAnEarlierOneWaits(t *testing.T) {
	h := newHeldPushWorld(t)
	session, _, owed := owingIdleAgent(t, h.world, h.app, h.cli)
	settleFromApp(h.app, owed)
	h.useAttn()
	h.ask(session, "Held?")
	h.awaitHeld()
	h.restart()
	h.app, h.cli = h.TrustedApp(), h.Client()
	h.awaitHeld()
	testworld.AwaitSessionFromConnect(h.app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	h.awaitLink()
	h.ask(session, "New?")
	h.phone.expect("ask", "New?")
	h.useAttn()
	h.awaitHeld()
	h.advance(pushIdleLimit)
	h.expectOnly("ask", "Held?")
}

func TestAHeldPushDueWhileTheLinkIsDownIsSentWhenItReturns(t *testing.T) {
	h := newHeldPushWorld(t)
	h.useAttn()
	h.ask("reviewer", "Ship it?")
	h.awaitHeld()
	before := len(h.app.Log())
	restore := h.phone.cloud.Outage()
	testworld.AwaitSince(h.app, before, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State != protocol.PhoneLinkStateConnected
	})
	h.advance(pushIdleLimit)
	h.advance(10 * time.Minute)
	restore()
	h.expectOnly("ask", "Ship it?")
}

func TestNoReleaseTimerIsArmedWhileNoPushIsHeld(t *testing.T) {
	h := newHeldPushWorld(t)
	armed := func() bool {
		ended, cancel := context.WithCancel(context.Background())
		cancel()
		timers, found := h.clock.AwaitTimer(ended, daemon.PhonePushReleaseTimer)
		if found {
			return true
		}
		for _, timer := range timers {
			if strings.HasPrefix(timer, string(daemon.PhonePushReleaseTimer)+" ") {
				return true
			}
		}
		return false
	}
	h.useAttn()
	if armed() {
		t.Fatal("input alone armed the release timer")
	}
	h.ask("reviewer", "Held?")
	h.awaitHeld()
	h.advance(pushIdleLimit)
	h.phone.expect("ask", "Held?")
	if armed() {
		t.Fatal("the release timer is armed after the last held push was sent")
	}
	h.ask("reviewer", "At once?")
	h.phone.expect("ask", "At once?")
	if armed() {
		t.Fatal("a push sent at once armed the release timer")
	}
}
