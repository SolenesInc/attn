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
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

var phonePushFlows = []struct {
	name         string
	queue, quiet bool
}{
	{"queue flow", true, true},
	{"queue flow with quiet notifications off", true, false},
	{"queue flow off", false, true},
}

type pushedPhone struct {
	t       *testing.T
	cloud   *testworld.Cloud
	phone   *testworld.Phone
	qr      testworld.PhoneQR
	welcome homegateway.HomeGatewayWelcome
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
	push, note := p.nextFrame()
	if push.Silent || note.Kind != kind || note.Text != text {
		p.t.Fatalf("the next push is silent=%t type=%s %s %q, want silent=false %s %q", push.Silent, note.Type, note.Kind, note.Text, kind, text)
	}
}

func (p *pushedPhone) expectClear(profileID, id string) testworld.PushClear {
	p.t.Helper()
	select {
	case push := <-p.cloud.Pushes():
		if !push.Silent {
			note, _ := p.phone.OpenPush(push)
			p.t.Fatalf("the next push is non-silent %+v, want silent clear for %s", note, id)
		}
		clear, err := p.phone.OpenPushClear(push)
		if err != nil {
			p.t.Fatalf("the phone could not open its clear push: %v", err)
		}
		sum := sha256.Sum256([]byte(profileID + "\n" + "clear:" + id))
		wantCollapse := hex.EncodeToString(sum[:16])
		if clear.V != 1 || clear.Type != "clear" || clear.HomeID == "" || clear.ProfileID != profileID || clear.Time <= 0 || len(clear.IDs) != 1 || clear.IDs[0] != id {
			p.t.Fatalf("clear push = %+v, want v=1 type=clear profile=%s ids=[%s] time>0", clear, profileID, id)
		}
		if push.CollapseID != wantCollapse {
			p.t.Fatalf("clear collapse_id = %q, want %q", push.CollapseID, wantCollapse)
		}
		return clear
	case <-time.After(fakeagent.HangGuard):
		p.t.Fatalf("no clear push for %s reached the Cloud Relay within fakeagent.HangGuard=%s", id, fakeagent.HangGuard)
		return testworld.PushClear{}
	}
}

type phonePairing func(*testworld.PhoneSocket, testworld.PhoneQR) error

func pairHybrid(s *testworld.PhoneSocket, qr testworld.PhoneQR) error { return s.Pair(qr) }

func phonePushWorld(t *testing.T, queue, quiet bool) (*world, *testworld.Peer, *client.Client, *pushedPhone) {
	t.Helper()
	return phonePushWorldPairing(t, queue, quiet, pairHybrid)
}

func phonePushWorldPairing(t *testing.T, queue, quiet bool, pair phonePairing) (*world, *testworld.Peer, *client.Client, *pushedPhone) {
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
	phone := &pushedPhone{t: t, cloud: cloud, phone: testworld.NewPhone(t, cloud, "iPhone")}
	phone.pair(app, pair).RegisterForPush()
	registerSessions(t, w, cli, "reviewer")
	return w, app, cli, phone
}

func phonePairingQR(t *testing.T, app *testworld.Peer) testworld.PhoneQR {
	t.Helper()
	requestID := fmt.Sprintf("pair-%d", time.Now().UnixNano())
	pairingCode := testworld.Request(app, protocol.PhonePairBeginMessage{Cmd: protocol.CmdPhonePairBegin, RequestID: requestID, ProfileID: app.SelectedProfile()},
		protocol.EventPhonePairBeginResult, func(m protocol.PhonePairBeginResultMessage) bool { return m.RequestID == requestID })
	if !pairingCode.Success {
		t.Fatalf("phone_pair_begin: %s", protocol.Deref(pairingCode.Error))
	}
	return testworld.ParsePhoneQR(t, pairingCode.PairingCode.Qr)
}

func (p *pushedPhone) pair(app *testworld.Peer, pair phonePairing) *testworld.PhoneSocket {
	p.t.Helper()
	p.qr = phonePairingQR(p.t, app)
	socket, err := p.phone.DialToPair(p.qr)
	if err != nil {
		p.t.Fatal(err)
	}
	if err := pair(socket, p.qr); err != nil {
		p.t.Fatal(err)
	}
	p.welcome = socket.Hello()
	return socket
}

func notificationRunStops(t *testing.T, app *testworld.Peer, cli *client.Client, agent *fakeagent.Run, session string, before protocol.Session, body, reply string) protocol.Session {
	t.Helper()
	working, _ := notificationRunStarts(t, app, cli, agent, session, before, body)
	agent.Reply(reply)
	return testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
}

func TestARunANotificationStartedPushesItsApprovalButNotItsStop(t *testing.T) {
	for _, flow := range phonePushFlows {
		t.Run(flow.name, func(t *testing.T) {
			t.Run("an ordinary agent", func(t *testing.T) {
				w, app, cli, phone := phonePushWorld(t, flow.queue, flow.quiet)
				session, agent, owed := owingIdleAgent(t, w, app, cli)
				working, batch := notificationRunStarts(t, app, cli, agent, session, settleFromApp(app, owed), "the review is in")
				quiet := flow.queue && flow.quiet
				if protocol.Deref(batch.QuietNotifications) != quiet || protocol.Deref(batch.PhoneStaysSilent) == quiet {
					t.Fatalf("the agent was told quiet=%v phone_silent=%v in %s", protocol.Deref(batch.QuietNotifications), protocol.Deref(batch.PhoneStaysSilent), flow.name)
				}
				agent.Reply("Nothing for this plot. <!-- attn:state=waiting_input -->")
				stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
				stopped = notificationRunStops(t, app, cli, agent, session, stopped, "the second review is in", "Still nothing. <!-- attn:state=waiting_input -->")
				landing := userRunStops(app, agent, stopped, "anything to land?", "Should I land this? <!-- attn:state=waiting_input -->")
				phone.expect("waiting", "Should I land this?")
				settledLanding := settleFromApp(app, landing)
				phone.expectClear(app.SelectedProfile(), "s:"+session)
				working, _ = notificationRunStarts(t, app, cli, agent, session, settledLanding, "rebase onto main")
				agent.AskApproval()
				testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
				phone.expect("needs_approval", "")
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

					settledFailed := settleFromApp(app, failed)
					phone.expectClear(app.SelectedProfile(), "s:"+session)
					userRunStops(app, agent, settledFailed, "try again", "Rebased. <!-- attn:state=waiting_input -->")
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
				notifWorking, _ := notificationRunStarts(t, app, cli, agent, session, stopped, fmt.Sprintf("migration %d note", i+1))
				phone.expectClear(app.SelectedProfile(), "s:"+session)
				agent.Reply("Noted. <!-- attn:state=" + marker + " -->")
				stopped = testworld.AwaitStateAfter(app, notifWorking, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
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

			notifWorking, _ := notificationRunStarts(t, app, cli, agent, session, stopped, "the review is in")
			phone.expectClear(app.SelectedProfile(), "s:"+session)
			stopped = stops(notifWorking, "Noted.")
			stopped = stops(captureRun(stopped, "still there?"), "Yes.")
			phone.expect("waiting", "Yes.")

			notifWorking, _ = notificationRunStarts(t, app, cli, agent, session, stopped, "the second review is in")
			phone.expectClear(app.SelectedProfile(), "s:"+session)
			stopped = stops(notifWorking, "Noted again.")
			stops(captureRun(stopped, "and now?"), "Still here.")
			phone.expect("waiting", "Still here.")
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
	phone.expectClear(app.SelectedProfile(), "s:"+session)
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
	phone.expectClear(profileID, "s:"+session)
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
	phone.expectClear(profileID, "s:"+session)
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

	notifWorking, _ := notificationRunStarts(t, h.app, h.cli, agent, session, stopped, "the review is in")
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
	stopped = stops(notifWorking, "Noted.")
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

func TestAnAutomationsQueueAgentThatStopsAfterThePromptReachesThePhoneAtOnceOrAfterAHold(t *testing.T) {
	h := newHoldWorld(t)
	session, agent, working, _ := automationsQueueRunAtWork(t, h.world, h.app, h.cli)
	agent.AskApproval()
	pending := testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	h.phone.expect("needs_approval", "")
	h.app.AwaitScreen(session, "Allow the command to run?")
	h.app.TypeLine(session, "1")
	agent.Answered()
	running := testworld.AwaitStateAfter(h.app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
	agent.Reply("Routine triage finished. <!-- attn:state=waiting_input -->")
	stopped := testworld.AwaitStateAfter(h.app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })

	stopped = userRunStops(h.app, agent, stopped, "what did you find?", "Two stale branches. <!-- attn:state=waiting_input -->")
	h.phone.expect("waiting", "Two stale branches.")

	h.app.TypeLine(session, "delete them")
	agent.Prompted()
	working = testworld.AwaitStateAfter(h.app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
	agent.AskApproval()
	pending = testworld.AwaitStateAfter(h.app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	h.phone.expect("needs_approval", "")
	h.app.AwaitScreen(session, "Allow the command to run?")
	h.app.TypeLine(session, "1")
	agent.Answered()
	running = testworld.AwaitStateAfter(h.app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
	agent.Reply("Deleted. <!-- attn:state=waiting_input -->")
	stopped = testworld.AwaitStateAfter(h.app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	h.phone.expect("waiting", "Deleted.")

	settled := settleFromApp(h.app, stopped)
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
	h.typeAtTheComputer()
	userRunStops(h.app, agent, settled, "anything else?", "Nothing more. <!-- attn:state=waiting_input -->")
	h.awaitHeld()
	h.releasesAtTheLimit("waiting", "Nothing more.")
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
	phone.expectClear(app.SelectedProfile(), "s:"+session)
	agent.Reply("Applied. <!-- attn:state=waiting_input -->")
	stopped = testworld.AwaitStateAfter(app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if note := phone.next(); note.Kind != "waiting" || note.SessionID != session {
		t.Fatalf("second push for automations_queue session = %+v, want the waiting stop of the run the user prompted", note)
	}

	app.TypeLine(session, "verify build")
	agent.Prompted()
	working = testworld.AwaitStateAfter(app, stopped, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	phone.expectClear(app.SelectedProfile(), "s:"+session)
	agent.ProgramStatus("state=error:app=claude-code")
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if note := phone.next(); note.Kind != "run_failed" || note.SessionID != session {
		t.Fatalf("third push for automations_queue session = %+v, want run_failed", note)
	}

	asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nApprove deploy?\n- [ ] Yes\n- [ ] No\n:::\n", "", dir)
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	if note := phone.next(); note.Kind != "ask" || note.AskID != asked.ID {
		t.Fatalf("fourth push for automations_queue session = %+v, want ask %s", note, asked.ID)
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

func TestPhonePushSilentClearsOnAskCloseTurnSettleAndDoesNotClearOnDesktopFocus(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	profileID := app.SelectedProfile()

	session, agent, owed := owingIdleAgent(t, w, app, cli)
	stopped := userRunStops(app, agent, settleFromApp(app, owed), "check status", "Ready for review. <!-- attn:state=waiting_input -->")
	phone.expect("waiting", "Ready for review.")

	app.Send(protocol.SetClientPresenceMessage{Cmd: protocol.CmdSetClientPresence, Visible: true, SystemIdleSeconds: protocol.Ptr(0.0)})
	setSetting(t, app, "phone_hold_at_computer", "false")
	answeredAsk, err := cli.AskOpen("reviewer", "", ":::question\nShip step one?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer"))
	if err != nil {
		t.Fatalf("ask 1: %v", err)
	}
	phone.expect("ask", "Ship step one?")

	res := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "ans-1", AskID: answeredAsk.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "ans-1" })
	if res.Error != nil {
		t.Fatalf("ask_answer: %s", *res.Error)
	}
	phone.expectClear(profileID, "a:"+answeredAsk.ID)

	withdrawnAsk, err := cli.AskOpen("reviewer", "", ":::question\nShip step two?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path("reviewer"))
	if err != nil {
		t.Fatalf("ask 2: %v", err)
	}
	phone.expect("ask", "Ship step two?")
	if err := cli.AskClose("reviewer", withdrawnAsk.ID, ""); err != nil {
		t.Fatalf("ask close: %v", err)
	}
	phone.expectClear(profileID, "a:"+withdrawnAsk.ID)

	settleFromApp(app, stopped)
	phone.expectClear(profileID, "s:"+session)
}

func TestPhonePushSessionCloseClearsSessionButLeavesOpenSeedAsk(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	profileID := app.SelectedProfile()

	session, agent, owed := owingIdleAgent(t, w, app, cli)
	userRunStops(app, agent, settleFromApp(app, owed), "check migration", "Ready. <!-- attn:state=waiting_input -->")
	phone.expect("waiting", "Ready.")

	planted, err := cli.SeedPlant(protocol.SessionID(session), "Keep open ask", "Seed ask survives session close.", "", "")
	if err != nil {
		t.Fatalf("seed plant: %v", err)
	}
	if _, err := cli.SeedTransition(protocol.SessionID(session), planted.ID, "tend", "", true, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("seed tend: %v", err)
	}
	seedAsk, err := cli.AskOpen(protocol.SessionID(session), planted.ID, ":::question\nProceed after close?\n- [ ] Yes\n- [ ] No\n:::\n", "", w.Path(session))
	if err != nil {
		t.Fatalf("seed ask: %v", err)
	}
	phone.expect("ask", "Proceed after close?")

	app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session)})
	testworld.Await(app, protocol.EventSessionUnregistered, func(m protocol.SessionUnregisteredMessage) bool {
		return string(m.Session.ID) == session
	})
	phone.expectClear(profileID, "s:"+session)

	if _, err := cli.AskOpen("reviewer", "", ":::question\nSentinel?\n- [ ] Yes\n:::\n", "", w.Path("reviewer")); err != nil {
		t.Fatalf("sentinel ask: %v", err)
	}
	phone.expect("ask", "Sentinel?")

	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "ans-seed", AskID: seedAsk.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "ans-seed" })
	if answered.Error != nil {
		t.Fatalf("answering seed ask: %s", *answered.Error)
	}
	phone.expectClear(profileID, "a:"+seedAsk.ID)
}

func TestPhonePushSkipsSilentClearsWhenRelayLacksCapability(t *testing.T) {
	cloud := testworld.StartCloud(t)
	cloud.SetPushSilent(false)
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	t.Setenv(config.CloudURLEnv, cloud.HomeURL)
	w.start()
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	testworld.Await(app, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	phone := &pushedPhone{t: t, cloud: cloud, phone: testworld.NewPhone(t, cloud, "iPhone")}
	phone.pair(app, pairHybrid).RegisterForPush()
	registerSessions(t, w, cli, "reviewer")
	profileID := app.SelectedProfile()

	first, err := cli.AskOpen("reviewer", "", ":::question\nFirst?\n- [ ] Yes\n:::\n", "", w.Path("reviewer"))
	if err != nil {
		t.Fatal(err)
	}
	phone.expect("ask", "First?")
	if err := cli.AskClose("reviewer", first.ID, ""); err != nil {
		t.Fatal(err)
	}

	second, err := cli.AskOpen("reviewer", "", ":::question\nSecond?\n- [ ] Yes\n:::\n", "", w.Path("reviewer"))
	if err != nil {
		t.Fatal(err)
	}
	phone.expect("ask", "Second?")

	cloud.SetPushSilent(true)
	before := len(app.Log())
	cloud.Cut()
	testworld.AwaitSince(app, before, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State != protocol.PhoneLinkStateConnected
	})
	down := len(app.Log())
	testworld.AwaitSince(app, down, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})
	if err := cli.AskClose("reviewer", second.ID, ""); err != nil {
		t.Fatal(err)
	}
	phone.expectClear(profileID, "a:"+second.ID)
}

func TestPhonePushSentLedgerSurvivesRestart(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	profileID := app.SelectedProfile()

	asker, _ := mailIdleAgent(w, app, "docs")
	asked, err := cli.AskOpen(protocol.SessionID(asker), "", ":::question\nSurvives restart?\n- [ ] Yes\n:::\n", "", w.Path("docs"))
	if err != nil {
		t.Fatal(err)
	}
	phone.expect("ask", "Survives restart?")

	w.restart()
	app = w.TrustedApp()

	answered := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd: protocol.CmdAskAnswer, RequestID: "ans-restart", AskID: asked.ID, Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Yes"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == "ans-restart" })
	if answered.Error != nil {
		t.Fatalf("ask_answer after restart: %s", *answered.Error)
	}
	phone.expectClear(profileID, "a:"+asked.ID)
}
