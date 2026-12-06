package daemon_test

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/config"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAPushWaitingForTheLinkDoesNotHoldTheDaemonsStop(t *testing.T) {
	cloud := testworld.StartCloud(t)
	w := newWorld(t, fakeagent.Claude)
	t.Setenv(config.CloudURLEnv, cloud.HomeURL)
	app := w.App()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	linked := func(m protocol.PhonesUpdatedMessage) bool { return m.Link.State == protocol.PhoneLinkStateConnected }
	testworld.Await(app, protocol.EventPhonesUpdated, linked)
	paired := testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: "pair", ProfileID: app.SelectedProfile()},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == "pair" })
	if !paired.Success {
		t.Fatalf("phone_pair_begin: %s", protocol.Deref(paired.Error))
	}
	qr := testworld.ParsePhoneQR(t, paired.PairingCode.Qr)
	phone := testworld.NewPhone(t, cloud, "iPhone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)

	before := len(app.Log())
	cloud.Outage()
	testworld.AwaitSince(app, before, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool { return !linked(m) })
	if _, err := w.Client().AskOpen(protocol.SessionID(asker), "", ":::question\nShip during the gap?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("shop")); err != nil {
		t.Fatalf("ask: %v", err)
	}
	w.awaitTimer(daemon.PhonePushLinkWaitTimer)

	w.stop()
}

var phonePushFlows = []struct {
	name         string
	queue, quiet bool
}{
	{"queue flow", true, true},
	{"queue flow with quiet notifications off", true, false},
	{"queue flow off", false, true},
}

type pushedPhone struct {
	t     *testing.T
	cloud *testworld.Cloud
	phone *testworld.Phone
}

func (p *pushedPhone) nextFrame() (testworld.Push, testworld.PushNote) {
	p.t.Helper()
	select {
	case push := <-p.cloud.Pushes():
		note, err := p.phone.OpenPush(push)
		if err != nil {
			p.t.Fatalf("the phone could not open its push: %v", err)
		}
		return push, note
	case <-time.After(fakeagent.HangGuard):
		p.t.Fatalf("no push reached the Cloud Relay within fakeagent.HangGuard=%s", fakeagent.HangGuard)
		return testworld.Push{}, testworld.PushNote{}
	}
}

func (p *pushedPhone) next() testworld.PushNote {
	p.t.Helper()
	_, note := p.nextFrame()
	return note
}

func (p *pushedPhone) expect(kind, text string) {
	p.t.Helper()
	if note := p.next(); note.Kind != kind || note.Text != text {
		p.t.Fatalf("the next push is %s %q, want %s %q", note.Kind, note.Text, kind, text)
	}
}

func phonePushWorld(t *testing.T, queue, quiet bool) (*world, *testworld.Peer, *client.Client, *pushedPhone) {
	t.Helper()
	cloud := testworld.StartCloud(t)
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	t.Setenv(config.CloudURLEnv, cloud.HomeURL)
	w.start()
	app, cli := w.TrustedApp(), w.Client()
	if queue {
		setSetting(t, app, "queue_mode_enabled", "true")
	}
	if !quiet {
		setSetting(t, app, "queue_quiet_notifications", "false")
	}
	setSetting(t, app, "auto_approve_enabled", "false")
	setSetting(t, app, "phone_access_enabled", "true")
	testworld.Await(app, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	pairingCode := testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: "pair", ProfileID: app.SelectedProfile()},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == "pair" })
	if !pairingCode.Success {
		t.Fatalf("phone_pair_begin: %s", protocol.Deref(pairingCode.Error))
	}
	qr := testworld.ParsePhoneQR(t, pairingCode.PairingCode.Qr)
	phone := testworld.NewPhone(t, cloud, "iPhone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()
	socket.RegisterForPush()
	registerSessions(t, w, cli, "reviewer")
	return w, app, cli, &pushedPhone{t: t, cloud: cloud, phone: phone}
}

func notificationRunStops(t *testing.T, app *testworld.Peer, cli *client.Client, agent *fakeagent.Run, session string, before protocol.Session, body, reply string) protocol.Session {
	t.Helper()
	working, _ := notificationRunStarts(t, app, cli, agent, session, before, body)
	agent.Reply(reply)
	return testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
}

func TestAStopANotificationStartedSendsThePhoneNothing(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			t.Run("an ordinary agent", func(t *testing.T) {
				w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
				session, agent, owed := owingIdleAgent(t, w, app, cli)
				stopped := notificationRunStops(t, app, cli, agent, session, settleFromApp(app, owed), "the review is in", "Nothing for this plot. <!-- attn:state=waiting_input -->")
				stopped = notificationRunStops(t, app, cli, agent, session, stopped, "the second review is in", "Still nothing. <!-- attn:state=waiting_input -->")
				userRunStops(app, agent, stopped, "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
				phone.expect("waiting", "Should I land this?")
			})
			t.Run("the Chief member", func(t *testing.T) {
				w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
				profileChief(t, w)
				run := startConfiguredChief(t, w, cli)
				session := string(chiefSession(t, cli))
				greeted := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
					return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
				})
				stopped := notificationRunStops(t, app, cli, run, session, settleFromApp(app, greeted), "the delegate reported", "Noted in the journal. <!-- attn:state=waiting_input -->")
				userRunStops(app, run, stopped, "what is open?", "Two seeds. <!-- attn:state=waiting_input -->")
				phone.expect("waiting", "Two seeds.")
			})
		})
	}
}

func TestAStopThatAnswersTheUserPushesInEitherFlow(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			settled := settleFromApp(app, owed)

			sendQuickCapture(t, app, sessionMailbox(session), "what did the reviewer say?")
			if got := agent.Prompted(); !strings.Contains(got, "what did the reviewer say?") {
				t.Fatalf("the agent was prompted with %q, want the user's question", got)
			}
			working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			agent.Reply("They approved. <!-- attn:state=waiting_input -->")
			answered := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
			phone.expect("waiting", "They approved.")

			userRunStops(app, agent, settleFromApp(app, answered), "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
			phone.expect("waiting", "Should I land this?")
		})
	}
}

func TestANotificationRunThatNeedsApprovalPushesInEitherFlow(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			working, _ := notificationRunStarts(t, app, cli, agent, session, settleFromApp(app, owed), "rebase onto main")
			agent.AskApproval()
			testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
			phone.expect("needs_approval", "")
		})
	}
}

func TestARunThatDiesOnAnErrorPushesThatItFailedWithoutAnEarlierAnswer(t *testing.T) {
	type failingRun struct {
		agent    *fakeagent.Run
		cli      *client.Client
		session  string
		terminal protocol.TerminalID
	}
	starts := []struct {
		name string
		run  func(app *testworld.Peer, r failingRun, before protocol.Session) protocol.Session
	}{
		{"a notification's run", func(app *testworld.Peer, r failingRun, before protocol.Session) protocol.Session {
			working, _ := notificationRunStarts(t, app, r.cli, r.agent, r.session, before, "rebase onto main")
			return working
		}},
		{"the user's run", func(app *testworld.Peer, r failingRun, before protocol.Session) protocol.Session {
			app.TypeLine(r.session, "rebase onto main")
			r.agent.Prompted()
			return testworld.AwaitStateAfter(app, before, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		}},
	}
	failures := []struct {
		name string
		fail func(t *testing.T, r failingRun)
	}{
		{"terminal status", func(_ *testing.T, r failingRun) { r.agent.ProgramStatus("state=error:app=claude-code") }},
		{"harness hook", func(t *testing.T, r failingRun) {
			if err := r.cli.RecordStopFailure(r.terminal, "rate_limit", "usage limit reached"); err != nil {
				t.Fatalf("recording the stop failure: %v", err)
			}
		}},
	}
	for _, flow := range phonePushFlows {
		for _, start := range starts {
			for _, failure := range failures {
				t.Run(flow.name+"/"+start.name+"/"+failure.name, func(t *testing.T) {
					w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
					session, agent, owed := owingIdleAgent(t, w, app, cli)
					run := failingRun{agent: agent, cli: cli, session: session, terminal: protocol.TerminalID(w.Terminal(session))}
					working := start.run(app, run, settleFromApp(app, owed))
					failure.fail(t, run)
					failed := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
					phone.expect("run_failed", "")

					userRunStops(app, agent, settleFromApp(app, failed), "try again", "Rebased. <!-- attn:state=waiting_input -->")
					phone.expect("waiting", "Rebased.")
				})
			}
		}
	}
}

func TestAStopAfterAttnTurnOpenPushesThoughANotificationStartedTheRun(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			settled := settleFromApp(app, owed)
			for i, marker := range []string{"waiting_input", "idle"} {
				working, _ := notificationRunStarts(t, app, cli, agent, session, settled, fmt.Sprintf("migration %d failed", i+1))
				opened, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen)
				if err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
					t.Fatalf("attn turn open while working = %+v, %v; want it to open at the stop", opened, err)
				}
				text := fmt.Sprintf("Migration %d needs your call.", i+1)
				agent.Reply(text + " <!-- attn:state=" + marker + " -->")
				stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
				phone.expect("waiting", text)
				stopped = notificationRunStops(t, app, cli, agent, session, stopped, fmt.Sprintf("migration %d note", i+1), "Noted. <!-- attn:state="+marker+" -->")
				if closed, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionSettle); err != nil || closed.Outcome != protocol.AgentTurnOutcomeSettled {
					t.Fatalf("attn turn settle = %+v, %v; want settled", closed, err)
				}
				settled = testworld.AwaitSession(app, session, func(s protocol.Session) bool {
					return s.StateSince == stopped.StateSince && !protocol.Deref(s.TurnOwed)
				})
			}
		})
	}
}

func TestAnOpenTurnAnnouncedAfterTheUsersPromptDoesNotPushAgainForANotificationsStop(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			captureRun := func(before protocol.Session, capture string) protocol.Session {
				t.Helper()
				sendQuickCapture(t, app, sessionMailbox(session), capture)
				if got := agent.Prompted(); !strings.Contains(got, capture) {
					t.Fatalf("the agent was prompted with %q, want %q", got, capture)
				}
				return testworld.AwaitStateAfter(app, before, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			}
			stops := func(working protocol.Session, reply string) protocol.Session {
				t.Helper()
				agent.Reply(reply + " <!-- attn:state=waiting_input -->")
				return testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
			}

			working := captureRun(settleFromApp(app, owed), "run the migration")
			if opened, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
				t.Fatalf("attn turn open while working = %+v, %v; want it to open at the stop", opened, err)
			}
			stopped := stops(working, "The migration needs your call.")
			phone.expect("waiting", "The migration needs your call.")

			stopped = notificationRunStops(t, app, cli, agent, session, stopped, "the review is in", "Noted. <!-- attn:state=waiting_input -->")
			stopped = stops(captureRun(stopped, "still there?"), "Yes.")
			phone.expect("waiting", "Yes.")

			stopped = notificationRunStops(t, app, cli, agent, session, stopped, "the second review is in", "Noted again. <!-- attn:state=waiting_input -->")
			stops(captureRun(stopped, "and now?"), "Still here.")
			phone.expect("waiting", "Still here.")
		})
	}
}

func TestAnAgentANotificationStartedIsToldThePhoneStaysSilentWhenItsStopStillOpensATurn(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			w, app, cli, _ := phonePushWorld(t, flow.queue, flow.quiet)
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			_, batch := notificationRunStarts(t, app, cli, agent, session, settleFromApp(app, owed), "the review is in")
			quiet := flow.queue && flow.quiet
			if protocol.Deref(batch.QuietNotifications) != quiet || protocol.Deref(batch.PhoneStaysSilent) == quiet {
				t.Fatalf("the agent was told quiet=%v phone_silent=%v in %s", protocol.Deref(batch.QuietNotifications), protocol.Deref(batch.PhoneStaysSilent), flow.name)
			}
		})
	}
}

func TestAnAskFromASnoozedAgentSendsThePhoneNothing(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	registerSessions(t, w, cli, "snoozed")
	if err := cli.SnoozeSession("", "snoozed", time.Now().Add(time.Hour)); err != nil {
		t.Fatalf("snooze: %v", err)
	}
	testworld.AwaitSession(app, "snoozed", func(s protocol.Session) bool { return s.TurnSnoozedUntil != nil })

	ask := func(session, subject string) {
		t.Helper()
		if _, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\n"+subject+"\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path(session)); err != nil {
			t.Fatalf("%s asks: %v", session, err)
		}
	}
	ask("snoozed", "Ship while I sleep?")
	ask("reviewer", "Ship the review?")
	phone.expect("ask", "Ship the review?")
}

func TestASnoozedAgentStillWaitingPushesAgainWhenItWakes(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	session, agent, owed := owingIdleAgent(t, w, app, cli)
	userRunStops(app, agent, settleFromApp(app, owed), "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
	phone.expect("waiting", "Should I land this?")

	if err := cli.SnoozeSession("", protocol.SessionID(session), time.Now().Add(time.Hour)); err != nil {
		t.Fatalf("snooze: %v", err)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil != nil })
	app.Send(protocol.WakeTurnMessage{Cmd: protocol.CmdWakeTurn, SessionID: protocol.SessionID(session)})
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil == nil && protocol.Deref(s.TurnOwed) })
	phone.expect("waiting", "Should I land this?")
}

func TestAnAskPushShowsItsSubjectWithoutItsMarkdown(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	registerSessions(t, w, cli, "asker")
	if _, err := cli.AskOpen("asker", "", ":::question\nSigned in?\n- [ ] Yes\n- [ ] No\n:::\n", "Sign in to *Sigma* with `attn login`", w.Path("asker")); err != nil {
		t.Fatalf("ask: %v", err)
	}
	phone.expect("ask", "Sign in to Sigma with attn login")
	if _, err := cli.AskOpen("reviewer", "", ":::question\nOpen [the device page](https://auth.openai.com/codex/device) and enter **Z5RI-IDLV2**\n- [ ] Done\n:::\n", "", w.Path("reviewer")); err != nil {
		t.Fatalf("second ask: %v", err)
	}
	phone.expect("ask", "Open the device page and enter Z5RI-IDLV2")
}

func TestAnAmendedAskSendsThePhoneNoSecondPush(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	registerSessions(t, w, cli, "asker")
	asked, err := cli.AskOpen("asker", "", ":::question\nShip the cache?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("asker"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	phone.expect("ask", "Ship the cache?")
	if _, err := cli.AskAmend("asker", asked.ID, "The cache now holds sessions too.", w.Path("asker")); err != nil {
		t.Fatalf("amend: %v", err)
	}
	if _, err := cli.AskOpen("reviewer", "", ":::question\nShip the review?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer")); err != nil {
		t.Fatalf("second ask: %v", err)
	}
	phone.expect("ask", "Ship the review?")
}

func TestAnOvertakingAskDeliversTheCommittedPhonePush(t *testing.T) {
	for _, tc := range []struct {
		state      protocol.SessionState
		kind, text string
	}{
		{protocol.SessionStatePendingApproval, "needs_approval", ""},
		{protocol.SessionStateWaitingInput, "waiting", "Ready to land?"},
	} {
		t.Run(tc.kind, func(t *testing.T) {
			w, app, cli, phone := phonePushWorld(t, true, true)
			setSetting(t, app, "asks_enabled", "true")
			session, agent, owed := owingIdleAgent(t, w, app, cli)
			settled := settleFromApp(app, owed)
			if tc.state == protocol.SessionStatePendingApproval {
				notificationRunStarts(t, app, cli, agent, session, settled, "review the change")
			} else {
				app.TypeLine(session, "how did the review go?")
				agent.Prompted()
				testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			}

			applying := w.PauseAt(pausepoint.MonitorViewApplying + ":" + string(tc.state))
			if tc.state == protocol.SessionStatePendingApproval {
				agent.AskApproval()
			} else {
				agent.Reply(tc.text + " <!-- attn:state=waiting_input -->")
			}
			applying.Await()
			defer applying.Release()
			if _, err := cli.AskOpen("reviewer", "", ":::question\nShip the review?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer")); err != nil {
				t.Fatal(err)
			}
			phone.expect(tc.kind, tc.text)
			phone.expect("ask", "Ship the review?")
		})
	}
}

func TestPhonePushUsesStableEnvelopeIDsAndCollapseIDsAcrossTurns(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	session, agent, owed := owingIdleAgent(t, w, app, cli)
	settled := settleFromApp(app, owed)
	profileID := app.SelectedProfile()

	wantCollapse := func(id string) string {
		sum := sha256.Sum256([]byte(profileID + "\n" + id))
		return hex.EncodeToString(sum[:16])
	}

	stopped := userRunStops(app, agent, settled, "first check?", "Ready to land. <!-- attn:state=waiting_input -->")
	frame1, note1 := phone.nextFrame()
	if note1.Type != "note" || note1.ID != "s:"+session || note1.Time <= 0 || note1.Truncated {
		t.Fatalf("first waiting push = %+v, want type=note id=s:%s time>0 truncated=false", note1, session)
	}
	if frame1.CollapseID != wantCollapse("s:"+session) {
		t.Fatalf("first collapse_id = %q, want %q", frame1.CollapseID, wantCollapse("s:"+session))
	}

	app.TypeLine(session, "run the migration")
	agent.Prompted()
	working := testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.AskApproval()
	pending := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	frame2, note2 := phone.nextFrame()
	if note2.Kind != "needs_approval" || note2.Type != "note" || note2.ID != "s:"+session || note2.Time < note1.Time {
		t.Fatalf("approval push = %+v, want needs_approval for s:%s with time >= %d", note2, session, note1.Time)
	}
	if frame2.CollapseID != frame1.CollapseID {
		t.Fatalf("approval collapse_id = %q, want same slot %q as prior turn", frame2.CollapseID, frame1.CollapseID)
	}

	app.AwaitScreen(session, "Allow the command to run?")
	app.TypeLine(session, "1")
	agent.Answered()
	running := testworld.AwaitStateAfter(app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
	agent.Reply("Migration complete. <!-- attn:state=waiting_input -->")
	testworld.AwaitStateAfter(app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	frame3, note3 := phone.nextFrame()
	if note3.Kind != "waiting" || note3.Text != "Migration complete." || note3.ID != "s:"+session || note3.Time < note2.Time {
		t.Fatalf("second waiting push = %+v, want waiting for s:%s", note3, session)
	}
	if frame3.CollapseID != frame1.CollapseID {
		t.Fatalf("second waiting collapse_id = %q, want same slot %q", frame3.CollapseID, frame1.CollapseID)
	}

	asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nShip the migration?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path(session))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	askFrame, askNote := phone.nextFrame()
	if askNote.Kind != "ask" || askNote.Type != "note" || askNote.ID != "a:"+asked.ID || askNote.AskID != asked.ID || askNote.Time < note3.Time {
		t.Fatalf("ask push = %+v, want ask with id=a:%s", askNote, asked.ID)
	}
	if askFrame.CollapseID != wantCollapse("a:"+asked.ID) || askFrame.CollapseID == frame1.CollapseID {
		t.Fatalf("ask collapse_id = %q, want %q distinct from session slot %q", askFrame.CollapseID, wantCollapse("a:"+asked.ID), frame1.CollapseID)
	}
}

func automationsQueueRunAtWork(t *testing.T, w *world, app *testworld.Peer, cli *client.Client) (string, *fakeagent.Run, protocol.Session, string) {
	t.Helper()
	dir := w.Path("shop")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	def := applyAutomation(t, cli, automationJoiningQueue("Triage", "join_queue: false\n", dir))
	started := testworld.Request(app, protocol.AutomationRunMessage{Cmd: protocol.CmdAutomationRun, DefinitionID: def.ID, RequestID: "run-triage"},
		protocol.EventAutomationRunResult, automationAnswer[protocol.AutomationRunResultMessage]("run-triage"))
	if !started.Success || protocol.Deref(started.Run.SessionID) == "" {
		t.Fatalf("running automation: %+v", started)
	}
	session := string(protocol.Deref(started.Run.SessionID))
	agent := w.Launched(session)
	agent.Prompted()
	working := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWorking && protocol.Deref(s.AutomationsQueue)
	})
	return session, agent, working, dir
}

func TestAnAutomationsQueueAgentThatOpensItsTurnReachesThePhoneAtOnceOrAfterAHold(t *testing.T) {
	h := newHoldWorld(t)
	session, agent, working, _ := automationsQueueRunAtWork(t, h.world, h.app, h.cli)
	openTurn := func() {
		t.Helper()
		if opened, err := h.cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil || opened.Outcome != protocol.AgentTurnOutcomeOpensAtStop {
			t.Fatalf("attn turn open while working = %+v, %v; want it to open at the stop", opened, err)
		}
	}
	stops := func(working protocol.Session, reply string) protocol.Session {
		t.Helper()
		agent.Reply(reply + " <!-- attn:state=waiting_input -->")
		return testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	}

	openTurn()
	stopped := stops(working, "Triage needs your call.")
	h.phone.expect("waiting", "Triage needs your call.")
	stopped = userRunStops(h.app, agent, stopped, "go on", "Routine follow-up. <!-- attn:state=waiting_input -->")

	stopped = notificationRunStops(t, h.app, h.cli, agent, session, stopped, "the review is in", "Noted. <!-- attn:state=waiting_input -->")
	h.ask(session, "Still here?")
	h.phone.expect("ask", "Still here?")

	settled := settleFromApp(h.app, stopped)
	h.typeAtTheComputer()
	working, _ = notificationRunStarts(t, h.app, h.cli, agent, session, settled, "the build went red")
	openTurn()
	stops(working, "The build needs your call.")
	h.awaitHeld()
	h.releasesAtTheLimit("waiting", "The build needs your call.")
}

func TestPhonePushSuppressesAutomationsQueueWaitingButPushesAttentionKinds(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	session, agent, working, dir := automationsQueueRunAtWork(t, w, app, cli)

	agent.Reply("Routine triage finished. <!-- attn:state=waiting_input -->")
	stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	})

	app.TypeLine(session, "apply the fix")
	agent.Prompted()
	working = testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.AskApproval()
	pending := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if note := phone.next(); note.Kind != "needs_approval" || note.SessionID != session {
		t.Fatalf("first push for automations_queue session = %+v, want needs_approval (routine waiting must not push)", note)
	}

	app.AwaitScreen(session, "Allow the command to run?")
	app.TypeLine(session, "1")
	agent.Answered()
	running := testworld.AwaitStateAfter(app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
	agent.Reply("Applied. <!-- attn:state=waiting_input -->")
	stopped = testworld.AwaitStateAfter(app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })

	app.TypeLine(session, "verify build")
	agent.Prompted()
	working = testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.ProgramStatus("state=error:app=claude-code")
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if note := phone.next(); note.Kind != "run_failed" || note.SessionID != session {
		t.Fatalf("second push for automations_queue session = %+v, want run_failed (second waiting must not push)", note)
	}

	asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nApprove deploy?\n- [ ] Yes\n- [ ] No\n:::\n", "", dir)
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	if note := phone.next(); note.Kind != "ask" || note.AskID != asked.ID {
		t.Fatalf("third push for automations_queue session = %+v, want ask %s", note, asked.ID)
	}
}

func TestPhonePushTruncatesOversizedMultiBytePayloadsToFitAPNs(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")

	apnsLen := func(ciphertext string) int {
		return len(`{"aps":{"alert":{"title":"attn","body":"An agent is waiting"},"mutable-content":1,"sound":"default"},"attn":"` + ciphertext + `"}`)
	}

	t.Run("waiting soft excerpt under budget is not marked truncated", func(t *testing.T) {
		session, agent, owed := owingIdleAgent(t, w, app, cli)
		longReply := strings.Repeat("a", 500)
		userRunStops(app, agent, settleFromApp(app, owed), "summarize", longReply+" <!-- attn:state=waiting_input -->")
		frame, note := phone.nextFrame()
		if got := apnsLen(frame.Ciphertext); got > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", got)
		}
		if note.Truncated || note.ID != "s:"+session || note.SessionID != session {
			t.Fatalf("soft-excerpted waiting push = %+v, want s:%s with truncated=false", note, session)
		}
		if !strings.HasPrefix(note.Text, "…") {
			t.Fatalf("waiting text = %q, want soft-excerpted tail starting with ellipsis", note.Text)
		}
	})

	t.Run("oversized waiting drops waiting text before touching title", func(t *testing.T) {
		label := strings.Repeat("<", 300)
		session := w.Spawn(app, fakeagent.Claude, w.Path("drop-waiting"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(label) })
		agent := w.Launched(session)
		agent.Reply("Hi. <!-- attn:state=idle -->")
		owed := testworld.AwaitSession(app, session, func(s protocol.Session) bool {
			return s.State == protocol.SessionStateIdle && protocol.Deref(s.TurnOwed)
		})
		longReply := strings.Repeat("<", 300)
		userRunStops(app, agent, settleFromApp(app, owed), "check", longReply+" <!-- attn:state=waiting_input -->")
		frame, note := phone.nextFrame()
		if got := apnsLen(frame.Ciphertext); got > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", got)
		}
		if !note.Truncated || note.Text != "" || note.Title != label || note.ID != "s:"+session {
			t.Fatalf("oversized waiting push = %+v, want truncated=true, text empty, and title preserved", note)
		}
	})

	t.Run("oversized ask trims text with ellipsis while preserving title", func(t *testing.T) {
		label := strings.Repeat("<", 390)
		session := w.Spawn(app, fakeagent.Claude, w.Path("trim-ask"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(label) })
		w.Launched(session)
		subject := strings.Repeat("🔥<", 60)
		asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nPick one?\n- [ ] Yes\n:::\n", subject, w.Path("trim-ask"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		frame, note := phone.nextFrame()
		if got := apnsLen(frame.Ciphertext); got > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", got)
		}
		if !note.Truncated {
			t.Fatalf("oversized ask push had truncated=false: %+v", note)
		}
		if note.ID != "a:"+asked.ID || note.AskID != asked.ID || note.SessionID != session {
			t.Fatalf("oversized ask push lost core ids: %+v", note)
		}
		if note.Title != label {
			t.Fatalf("oversized ask trimmed title when trimming text was enough: got %d runes, want %d", len([]rune(note.Title)), len([]rune(label)))
		}
		if note.Text == "" || note.Text == "…" || !strings.HasSuffix(note.Text, "…") {
			t.Fatalf("oversized ask text = %q, want non-bare prefix ending in ellipsis", note.Text)
		}
	})

	t.Run("oversized title triggers hard fallback floor", func(t *testing.T) {
		label := strings.Repeat("🔥<", 600)
		session := w.Spawn(app, fakeagent.Claude, w.Path("floor-ask"), func(m *protocol.SpawnSessionMessage) { m.Label = protocol.Ptr(label) })
		w.Launched(session)
		asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nShip it?\n- [ ] Yes\n:::\n", "", w.Path("floor-ask"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		frame, note := phone.nextFrame()
		if got := apnsLen(frame.Ciphertext); got > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", got)
		}
		if !note.Truncated || note.Text != "" {
			t.Fatalf("fallback floor push = %+v, want truncated=true and text cleared", note)
		}
		if note.ID != "a:"+asked.ID || note.AskID != asked.ID || note.SessionID != session {
			t.Fatalf("fallback floor push lost core ids: %+v", note)
		}
		if note.Title == "" || note.Title == "…" || !strings.HasSuffix(note.Title, "…") || len(note.Title) > 64 {
			t.Fatalf("fallback floor title = %q (len=%d), want capped non-bare title ending in ellipsis", note.Title, len(note.Title))
		}
	})
}
