package daemon_test

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/cloudlink"
	"github.com/victorarias/attn/internal/command"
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

func assertPhonePushSentLog(t *testing.T, logText, kind, sessionID, phoneID string, wantTruncated, wantInlineReply bool) {
	t.Helper()
	marker := fmt.Sprintf("INFO: phone push: sent %s %s to phone %s bytes=", kind, sessionID, phoneID)
	tail := fmt.Sprintf(" truncated=%t inline_reply=%t", wantTruncated, wantInlineReply)
	for _, line := range strings.Split(logText, "\n") {
		_, after, ok := strings.Cut(line, marker)
		if !ok {
			continue
		}
		bytesStr, ok := strings.CutSuffix(after, tail)
		if !ok {
			continue
		}
		n, err := strconv.Atoi(bytesStr)
		if err == nil && n > 0 && n <= cloudlink.MaxPushPlaintextBytes {
			return
		}
	}
	t.Fatalf("daemon.log missing %q<1..%d>%q", marker, cloudlink.MaxPushPlaintextBytes, tail)
}

func assertPhonePushSuppressedLog(t *testing.T, logText, kind, sessionID, phoneID, reason string) {
	t.Helper()
	want := fmt.Sprintf("INFO: phone push: suppressed %s %s for phone %s reason=%s", kind, sessionID, phoneID, reason)
	for _, line := range strings.Split(logText, "\n") {
		if strings.HasSuffix(line, want) {
			return
		}
	}
	t.Fatalf("daemon.log missing %q", want)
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
				agent.Reply("Noted. <!-- attn:state=" + marker + " -->")
				stopped = testworld.AwaitStateAfter(app, notifWorking, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
				if closed, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionSettle); err != nil || closed.Outcome != protocol.AgentTurnOutcomeSettled {
					t.Fatalf("attn turn settle = %+v, %v; want settled", closed, err)
				}
				settled = testworld.AwaitSession(app, session, func(s protocol.Session) bool {
					return s.StateSince == stopped.StateSince && !protocol.Deref(s.TurnOwed)
				})
				phone.expectClear(app.SelectedProfile(), "s:"+session)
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
			stopped = stops(notifWorking, "Noted.")
			stopped = stops(captureRun(stopped, "still there?"), "Yes.")
			phone.expectClear(app.SelectedProfile(), "s:"+session)
			phone.expect("waiting", "Yes.")

			notifWorking, _ = notificationRunStarts(t, app, cli, agent, session, stopped, "the second review is in")
			stopped = stops(notifWorking, "Noted again.")
			stops(captureRun(stopped, "and now?"), "Still here.")
			phone.expectClear(app.SelectedProfile(), "s:"+session)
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
	asked, err := cli.AskOpen("asker", "", ":::question\nShip the cache?\n- [ ] Yes\n- [ ] No\n:::\n\n:::question\nAnd the index?\n- [ ] Yes\n- [ ] No\n:::\n", "Ship the cache and the index?", w.Path("asker"))
	if err != nil {
		t.Fatalf("ask: %v", err)
	}
	phone.expect("ask", "Ship the cache and the index?")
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
	stopped = stops(notifWorking, "Noted.")
	h.ask(session, "Still here?")
	h.phone.expect("ask", "Still here?")

	settled := settleFromApp(h.app, stopped)
	h.phone.expectClear(h.app.SelectedProfile(), "s:"+session)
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
	barrier, err := cli.AskOpen("reviewer", "", ":::question\nBarrier?\n- [ ] Yes\n:::\n", "", w.Path("reviewer"))
	if err != nil {
		t.Fatalf("barrier ask: %v", err)
	}
	phone.expect("ask", "Barrier?")
	assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), "automations_queue")
	if err := cli.AskClose("reviewer", barrier.ID, ""); err != nil {
		t.Fatalf("close barrier ask: %v", err)
	}
	phone.expectClear(app.SelectedProfile(), "a:"+barrier.ID)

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
	assertPhonePushSentLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), false, true)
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
		stopped := userRunStops(app, agent, settleFromApp(app, owed), "summarize", longReply+" <!-- attn:state=waiting_input -->")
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
		settleFromApp(app, stopped)
		phone.expectClear(app.SelectedProfile(), "s:"+session)
		assertPhonePushSentLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), false, true)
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
		stopped := userRunStops(app, agent, settleFromApp(app, owed), "check", longReply+" <!-- attn:state=waiting_input -->")
		frame, note := phone.nextFrame()
		if got := apnsLen(frame.Ciphertext); got > 4096 {
			t.Fatalf("APNs payload = %d bytes, want <= 4096", got)
		}
		if !note.Truncated || note.Text != "" || note.Title != label || note.ID != "s:"+session {
			t.Fatalf("oversized waiting push = %+v, want truncated=true, text empty, and title preserved", note)
		}
		settleFromApp(app, stopped)
		phone.expectClear(app.SelectedProfile(), "s:"+session)
		assertPhonePushSentLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), true, false)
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

func TestPhonePushSendsNoSilentClearToAPhoneThatSpeaksAnOlderApi(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	profileID := app.SelectedProfile()
	reconnectAt := func(api int) {
		t.Helper()
		resumed, err := phone.phone.Dial(phone.qr)
		if err != nil {
			t.Fatal(err)
		}
		if err := resumed.Resume(phone.qr); err != nil {
			t.Fatal(err)
		}
		resumed.HelloAt(api)
	}
	openAsk := func(subject string) *protocol.Ask {
		t.Helper()
		opened, err := cli.AskOpen("reviewer", "", ":::question\n"+subject+"\n- [ ] Yes\n:::\n", "", w.Path("reviewer"))
		if err != nil {
			t.Fatal(err)
		}
		phone.expect("ask", subject)
		return opened
	}

	reconnectAt(16)
	first := openAsk("First?")
	if err := cli.AskClose("reviewer", first.ID, ""); err != nil {
		t.Fatal(err)
	}
	second := openAsk("Second?")

	reconnectAt(17)
	if err := cli.AskClose("reviewer", second.ID, ""); err != nil {
		t.Fatal(err)
	}
	phone.expectClear(profileID, "a:"+second.ID)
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

func awaitPhoneEvent[T any](t *testing.T, sock *testworld.PhoneSocket, event string, match func(T) bool) T {
	t.Helper()
	for {
		raw, err := sock.Next()
		if err != nil {
			t.Fatalf("waiting for phone event %s: %v", event, err)
		}
		var head struct {
			Event string `json:"event"`
		}
		if err := json.Unmarshal(raw, &head); err != nil || head.Event != event {
			continue
		}
		var msg T
		if err := json.Unmarshal(raw, &msg); err != nil {
			t.Fatalf("decoding %s: %v (%s)", event, err, raw)
		}
		if match == nil || match(msg) {
			return msg
		}
	}
}

// The home sends the result and the push_prefs event from different paths, so either can come first.
func awaitPushPrefsSet(t *testing.T, sock *testworld.PhoneSocket, requestID string, announced func(homegateway.HomeGatewayPushPrefsEvent) bool) {
	t.Helper()
	var answered, announcedSeen bool
	for !answered || !announcedSeen {
		raw, err := sock.Next()
		if err != nil {
			t.Fatalf("waiting for push_prefs_set %s and its push_prefs event: %v", requestID, err)
		}
		var head struct {
			Event     string `json:"event"`
			RequestID string `json:"request_id"`
		}
		if err := json.Unmarshal(raw, &head); err != nil {
			continue
		}
		switch {
		case head.Event == "push_prefs_set_result" && head.RequestID == requestID:
			var result homegateway.HomeGatewayPushPrefsSetResult
			if err := json.Unmarshal(raw, &result); err != nil {
				t.Fatalf("decoding push_prefs_set_result: %v (%s)", err, raw)
			}
			if result.Error != nil {
				t.Fatalf("push_prefs_set %s: %s", requestID, *result.Error)
			}
			answered = true
		case head.Event == "push_prefs":
			var event homegateway.HomeGatewayPushPrefsEvent
			if err := json.Unmarshal(raw, &event); err != nil {
				t.Fatalf("decoding push_prefs: %v (%s)", err, raw)
			}
			announcedSeen = announcedSeen || announced(event)
		}
	}
}

func openPushFrom(t *testing.T, push testworld.Push, phones map[string]*testworld.Phone) (string, testworld.PushNote) {
	t.Helper()
	for name, phone := range phones {
		if note, err := phone.OpenPush(push); err == nil {
			return name, note
		}
	}
	t.Fatalf("push for unexpected device %s could not be opened by any test phone", push.Device)
	return "", testworld.PushNote{}
}

func awaitNextNonSilentPush(t *testing.T, cloud *testworld.Cloud, phones map[string]*testworld.Phone) (string, testworld.PushNote) {
	t.Helper()
	timer := time.NewTimer(fakeagent.HangGuard)
	defer timer.Stop()
	for {
		select {
		case push := <-cloud.Pushes():
			if push.Silent {
				continue
			}
			return openPushFrom(t, push, phones)
		case <-timer.C:
			t.Fatalf("no non-silent push arrived within fakeagent.HangGuard=%s", fakeagent.HangGuard)
			return "", testworld.PushNote{}
		}
	}
}

func assertNoPendingNonSilentPush(t *testing.T, cloud *testworld.Cloud, phones map[string]*testworld.Phone) {
	t.Helper()
	for {
		select {
		case push := <-cloud.Pushes():
			if push.Silent {
				continue
			}
			name, note := openPushFrom(t, push, phones)
			t.Fatalf("unexpected push to %s: %s %q", name, note.Kind, note.Text)
		default:
			return
		}
	}
}

func TestPhonePushBellPrecedenceProfileIsolationAndHomeGatewayAPI(t *testing.T) {
	cloud := testworld.StartCloud(t)
	w := &world{World: prepareWorld(t, fakeagent.Claude)}
	t.Setenv(config.CloudURLEnv, cloud.HomeURL)
	w.start()
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "queue_mode_enabled", "true")
	setSetting(t, app, "auto_approve_enabled", "false")
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "phone_access_enabled", "true")
	testworld.Await(app, protocol.EventPhonesUpdated, func(m protocol.PhonesUpdatedMessage) bool {
		return m.Link.State == protocol.PhoneLinkStateConnected
	})

	phoneA := &pushedPhone{t: t, cloud: cloud, phone: testworld.NewPhone(t, cloud, "iPhone A")}
	sockA := phoneA.pair(app, pairHybrid)
	sockA.RegisterForPush()
	if phoneA.welcome.PushPrefs == nil || phoneA.welcome.PushPrefs.DefaultLevel != homegateway.HomeGatewayPushLevelAll || protocol.Deref(phoneA.welcome.PushPrefs.Paused) {
		t.Fatalf("api 16 welcome.push_prefs = %+v, want default_level=all unpaused", phoneA.welcome.PushPrefs)
	}

	phoneB := &pushedPhone{t: t, cloud: cloud, phone: testworld.NewPhone(t, cloud, "iPhone B")}
	sockB := phoneB.pair(app, pairHybrid)
	sockB.RegisterForPush()

	oldPhone := testworld.NewPhone(t, cloud, "Old iPhone")
	oldQR := phonePairingQR(t, app)
	oldSock, err := oldPhone.DialToPair(oldQR)
	if err != nil {
		t.Fatal(err)
	}
	if err := oldSock.Pair(oldQR); err != nil {
		t.Fatal(err)
	}
	oldSock.Send(homegateway.HomeGatewayHello{Cmd: "hello", API: 15, DeviceID: oldPhone.PhoneID()})
	oldWelcomeRaw, err := oldSock.Next()
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(oldWelcomeRaw), `"push_prefs"`) {
		t.Fatalf("api 15 welcome unexpectedly carried push_prefs: %s", oldWelcomeRaw)
	}
	// Revoke oldPhone after verifying api 15 welcome, OR keep connected as api 15 without push token so pushes only target A/B.
	// Note: oldPhone did not register for push, so check we exclude it cleanly by revoking after checking api 15 sessions gating.

	phones := map[string]*testworld.Phone{
		phoneA.phone.PhoneID(): phoneA.phone,
		phoneB.phone.PhoneID(): phoneB.phone,
		oldPhone.PhoneID():     oldPhone,
	}
	profileID := app.SelectedProfile()

	session, agent, owed := owingIdleAgent(t, w, app, cli)
	settled := settleFromApp(app, owed)

	// Cross-profile isolation: create a second profile and confirm phoneA cannot set/clear its session bell.
	workApp := w.AppOn(createProfile(app, "Work").ID)
	workSession := w.Spawn(workApp, fakeagent.Claude, w.Path("work-repo"))
	w.Launched(workSession)

	sockA.Send(homegateway.HomeGatewayPushBellSet{
		Cmd: "push_bell_set", RequestID: "xprof-set", SessionID: workSession,
		Level: homegateway.HomeGatewayPushLevelNone, Scope: homegateway.HomeGatewayPushBellScopeSession,
	})
	xSet := awaitPhoneEvent(t, sockA, "push_bell_set_result", func(m homegateway.HomeGatewayPushBellSetResult) bool { return m.RequestID == "xprof-set" })
	if xSet.Error == nil {
		t.Fatal("phoneA set push bell on another profile's session without error")
	}
	sockA.Send(homegateway.HomeGatewayPushBellClear{
		Cmd: "push_bell_clear", RequestID: "xprof-clear", SessionID: workSession,
		Scope: homegateway.HomeGatewayPushBellScopeSession,
	})
	xClear := awaitPhoneEvent(t, sockA, "push_bell_clear_result", func(m homegateway.HomeGatewayPushBellClearResult) bool { return m.RequestID == "xprof-clear" })
	if xClear.Error == nil {
		t.Fatal("phoneA cleared push bell on another profile's session without error")
	}

	// Set phoneA default=attention via Home Gateway, phoneB default=none via desktop WS.
	attnLevel := homegateway.HomeGatewayPushLevelAttention
	sockA.Send(homegateway.HomeGatewayPushPrefsSet{Cmd: "push_prefs_set", RequestID: "prefs-a", DefaultLevel: &attnLevel})
	awaitPushPrefsSet(t, sockA, "prefs-a", func(m homegateway.HomeGatewayPushPrefsEvent) bool {
		return m.PushPrefs.DefaultLevel == homegateway.HomeGatewayPushLevelAttention
	})

	noneLevel := protocol.PhonePushLevelNone
	prefsBRes := testworld.Request(app, protocol.PhonePairingPushPrefsSetMessage{
		Cmd: protocol.CmdPhonePairingPushPrefsSet, RequestID: "prefs-b",
		DeviceID: phoneB.phone.PhoneID(), ProfileID: profileID, DefaultLevel: &noneLevel,
	}, protocol.EventPhonePairingPushPrefsSetResult, func(m protocol.PhonePairingPushPrefsSetResultMessage) bool { return m.RequestID == "prefs-b" })
	if !prefsBRes.Success {
		t.Fatalf("phone_pairing_push_prefs_set B: %s", protocol.Deref(prefsBRes.Error))
	}
	awaitPhoneEvent(t, sockB, "push_prefs", func(m homegateway.HomeGatewayPushPrefsEvent) bool {
		return m.PushPrefs.DefaultLevel == homegateway.HomeGatewayPushLevelNone
	})

	// Set oldPhone default=none too so it never receives unexpected pushes during A/B assertions,
	// and verify api 15 phone gets neither push_prefs event nor push_bell field on sessions.
	oldPrefsRes := testworld.Request(app, protocol.PhonePairingPushPrefsSetMessage{
		Cmd: protocol.CmdPhonePairingPushPrefsSet, RequestID: "prefs-old",
		DeviceID: oldPhone.PhoneID(), ProfileID: profileID, DefaultLevel: &noneLevel,
	}, protocol.EventPhonePairingPushPrefsSetResult, func(m protocol.PhonePairingPushPrefsSetResultMessage) bool { return m.RequestID == "prefs-old" })
	if !oldPrefsRes.Success {
		t.Fatalf("phone_pairing_push_prefs_set old: %s", protocol.Deref(oldPrefsRes.Error))
	}

	// Set all-phones session bell = all via desktop WS; confirm desktop, api 16 phones see it, api 15 omits it.
	beforeBell := len(app.Log())
	bellSet := testworld.Request(app, protocol.SessionPushBellSetMessage{
		Cmd: protocol.CmdSessionPushBellSet, RequestID: "bell-all",
		SessionID: protocol.SessionID(session), Level: protocol.PhonePushLevelAll,
	}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "bell-all" })
	if !bellSet.Success {
		t.Fatalf("session_push_bell_set: %s", protocol.Deref(bellSet.Error))
	}
	testworld.AwaitSince(app, beforeBell, protocol.EventSessionStateChanged, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && string(e.Session.ID) == session && e.Session.PushBell != nil && e.Session.PushBell.Level == protocol.PhonePushLevelAll
	})
	awaitPhoneEvent(t, sockA, "sessions", func(m homegateway.HomeGatewaySessions) bool {
		for _, s := range m.Sessions {
			if s.ID == session && s.PushBell != nil && s.PushBell.Level == homegateway.HomeGatewayPushLevelAll && s.PushBell.Scope == homegateway.HomeGatewayPushBellScopeSession {
				return true
			}
		}
		return false
	})
	awaitPhoneEvent(t, sockB, "sessions", func(m homegateway.HomeGatewaySessions) bool {
		for _, s := range m.Sessions {
			if s.ID == session && s.PushBell != nil && s.PushBell.Level == homegateway.HomeGatewayPushLevelAll && s.PushBell.Scope == homegateway.HomeGatewayPushBellScopeSession {
				return true
			}
		}
		return false
	})
	oldSock.Send(homegateway.HomeGatewayPing{Cmd: "ping"})
	for {
		raw, err := oldSock.Next()
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(raw), `"push_prefs"`) || strings.Contains(string(raw), `"push_bell"`) {
			t.Fatalf("api 15 phone received api 16 push fields/event: %s", raw)
		}
		if strings.Contains(string(raw), `"event":"pong"`) {
			break
		}
	}
	// Revoke oldPhone so subsequent pushes only target phoneA and phoneB.
	revokeOld := testworld.Request(app, protocol.PhonePairingRevokeMessage{
		Cmd: protocol.CmdPhonePairingRevoke, RequestID: "rev-old",
		DeviceID: oldPhone.PhoneID(), ProfileID: profileID,
	}, protocol.EventPhonePairingRevokeResult, func(m protocol.PhonePairingRevokeResultMessage) bool { return m.RequestID == "rev-old" })
	if !revokeOld.Success {
		t.Fatalf("revoke oldPhone: %s", protocol.Deref(revokeOld.Error))
	}

	// Override phoneA per-phone bell = none (beats session bell = all).
	sockA.Send(homegateway.HomeGatewayPushBellSet{
		Cmd: "push_bell_set", RequestID: "bell-a-none", SessionID: session,
		Level: homegateway.HomeGatewayPushLevelNone, Scope: homegateway.HomeGatewayPushBellScopePhone,
	})
	if res := awaitPhoneEvent(t, sockA, "push_bell_set_result", func(m homegateway.HomeGatewayPushBellSetResult) bool { return m.RequestID == "bell-a-none" }); res.Error != nil {
		t.Fatalf("push_bell_set phoneA: %s", *res.Error)
	}
	awaitPhoneEvent(t, sockA, "sessions", func(m homegateway.HomeGatewaySessions) bool {
		for _, s := range m.Sessions {
			if s.ID == session && s.PushBell != nil && s.PushBell.Level == homegateway.HomeGatewayPushLevelNone && s.PushBell.Scope == homegateway.HomeGatewayPushBellScopePhone {
				return true
			}
		}
		return false
	})

	// Routine waiting stop: phoneB (session:all > default:none) gets it; phoneA (phone:none > session:all) does not.
	stopped := userRunStops(app, agent, settled, "status?", "Done with patch. <!-- attn:state=waiting_input -->")
	dev, note := awaitNextNonSilentPush(t, cloud, phones)
	if dev != phoneB.phone.PhoneID() || note.Kind != "waiting" || note.Text != "Done with patch." {
		t.Fatalf("got push to %s (%+v), want phoneB waiting", dev, note)
	}
	assertNoPendingNonSilentPush(t, cloud, phones)
	settled = settleFromApp(app, stopped)

	// Pause phoneB: pause beats session:all and per-phone:all!
	pausedTrue := true
	sockB.Send(homegateway.HomeGatewayPushPrefsSet{Cmd: "push_prefs_set", RequestID: "pause-b", Paused: &pausedTrue})
	awaitPushPrefsSet(t, sockB, "pause-b", func(m homegateway.HomeGatewayPushPrefsEvent) bool {
		return protocol.Deref(m.PushPrefs.Paused)
	})

	// Clear phoneA's phone bell -> falls back to session:all, then clear session bell -> falls back to phoneA default:attention!
	sockA.Send(homegateway.HomeGatewayPushBellClear{
		Cmd: "push_bell_clear", RequestID: "clear-a", SessionID: session, Scope: homegateway.HomeGatewayPushBellScopePhone,
	})
	awaitPhoneEvent(t, sockA, "push_bell_clear_result", func(m homegateway.HomeGatewayPushBellClearResult) bool { return m.RequestID == "clear-a" })
	awaitPhoneEvent(t, sockA, "sessions", func(m homegateway.HomeGatewaySessions) bool {
		for _, s := range m.Sessions {
			if s.ID == session && s.PushBell != nil && s.PushBell.Level == homegateway.HomeGatewayPushLevelAll && s.PushBell.Scope == homegateway.HomeGatewayPushBellScopeSession {
				return true
			}
		}
		return false
	})
	beforeClear := len(app.Log())
	cleared := testworld.Request(app, protocol.SessionPushBellClearMessage{
		Cmd: protocol.CmdSessionPushBellClear, RequestID: "clear-sess", SessionID: protocol.SessionID(session),
	}, protocol.EventSessionPushBellClearResult, func(m protocol.SessionPushBellClearResultMessage) bool { return m.RequestID == "clear-sess" })
	if !cleared.Success {
		t.Fatalf("session_push_bell_clear: %s", protocol.Deref(cleared.Error))
	}
	testworld.AwaitSince(app, beforeClear, protocol.EventSessionStateChanged, func(e protocol.WebSocketEvent) bool {
		return e.Session != nil && string(e.Session.ID) == session && e.Session.PushBell == nil
	})

	// phoneA is default:attention, phoneB is paused.
	// 1) Routine waiting stop -> neither phone gets it.
	stopped = userRunStops(app, agent, settled, "check lint", "Lint clean. <!-- attn:state=waiting_input -->")
	// 2) Open an ask -> phoneA gets it (proving routine waiting before it was dropped!), phoneB stays paused.
	asked, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nDeploy?\n- [ ] Yes\n:::\n", "", w.Path(session))
	if err != nil {
		t.Fatal(err)
	}
	dev, note = awaitNextNonSilentPush(t, cloud, phones)
	if dev != phoneA.phone.PhoneID() || note.Kind != "ask" || note.AskID != asked.ID {
		t.Fatalf("got push to %s (%+v), want phoneA ask (routine waiting must be skipped)", dev, note)
	}
	assertNoPendingNonSilentPush(t, cloud, phones)
	daemonLog := daemonLogOf(t, w)
	assertPhonePushSuppressedLog(t, daemonLog, "waiting", session, phoneA.phone.PhoneID(), "bell_phone=none")
	assertPhonePushSentLog(t, daemonLog, "waiting", session, phoneB.phone.PhoneID(), false, true)
	assertPhonePushSuppressedLog(t, daemonLog, "waiting", session, phoneA.phone.PhoneID(), "default=attention")
	assertPhonePushSuppressedLog(t, daemonLog, "waiting", session, phoneB.phone.PhoneID(), "paused")
	_ = cli.AskClose(protocol.SessionID(session), asked.ID, "")
	settled = settleFromApp(app, stopped)

	// 3) Agent-opened turn (attn turn open) counts as attention:true for waiting!
	app.TypeLine(session, "watch release")
	agent.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	if _, err := cli.AgentTurn(protocol.SessionID(session), protocol.AgentTurnActionOpen); err != nil {
		t.Fatal(err)
	}
	agent.Reply("Need your decision. <!-- attn:state=waiting_input -->")
	stopped = testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	dev, note = awaitNextNonSilentPush(t, cloud, phones)
	if dev != phoneA.phone.PhoneID() || note.Kind != "waiting" || note.Text != "Need your decision." {
		t.Fatalf("got push to %s (%+v), want phoneA agent-opened waiting", dev, note)
	}
	settled = settleFromApp(app, stopped)

	// 4) Approval and run_failed count as attention:true.
	app.TypeLine(session, "run migrate")
	agent.Prompted()
	working = testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.AskApproval()
	pending := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	dev, note = awaitNextNonSilentPush(t, cloud, phones)
	if dev != phoneA.phone.PhoneID() || note.Kind != "needs_approval" {
		t.Fatalf("got push to %s (%+v), want phoneA needs_approval", dev, note)
	}
	app.TypeLine(session, "y")
	running := testworld.AwaitStateAfter(app, pending, func(s protocol.Session) bool { return s.State != protocol.SessionStatePendingApproval })
	agent.ProgramStatus("state=error:app=claude-code")
	testworld.AwaitStateAfter(app, running, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	dev, note = awaitNextNonSilentPush(t, cloud, phones)
	if dev != phoneA.phone.PhoneID() || note.Kind != "run_failed" {
		t.Fatalf("got push to %s (%+v), want phoneA run_failed", dev, note)
	}

	// Verify CLI command `session bell` (show, set with --until, show active, clear).
	var out string
	if err := cli.RunCommand("session bell", "", map[string]any{"target": session}, &out); err != nil || !strings.HasSuffix(out, "bell default") {
		t.Fatalf("session bell show default = %q, %v", out, err)
	}
	if err := cli.RunCommand("session bell", "", map[string]any{"target": session, "level": "none", "until": "1h"}, &out); err != nil || !strings.Contains(out, "bell none until ") {
		t.Fatalf("session bell set = %q, %v", out, err)
	}
	if err := cli.RunCommand("session bell", "", map[string]any{"target": session}, &out); err != nil || !strings.Contains(out, "bell none until ") {
		t.Fatalf("session bell show active = %q, %v", out, err)
	}
	if err := cli.RunCommand("session bell", "", map[string]any{"target": session, "clear": true}, &out); err != nil || !strings.HasSuffix(out, "bell cleared") {
		t.Fatalf("session bell clear = %q, %v", out, err)
	}
}

func TestPhonePushBellExpiryHeldPushSnoozeQuietAndAutomationsQueue(t *testing.T) {
	t.Run("timed bell expiry never retroactively pushes old turns", func(t *testing.T) {
		w, app, cli, phone := phonePushWorld(t, true, true)
		setSetting(t, app, "asks_enabled", "true")
		session, agent, owed := owingIdleAgent(t, w, app, cli)
		settled := settleFromApp(app, owed)
		sentinel, _ := mailIdleAgent(w, app, "sentinel-exp")

		until := w.clock.Now().Add(30 * time.Second).UTC().Format(time.RFC3339Nano)
		res := testworld.Request(app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "mute-30s",
			SessionID: protocol.SessionID(session), Level: protocol.PhonePushLevelNone, Until: &until,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "mute-30s" })
		if !res.Success {
			t.Fatalf("set timed mute: %s", protocol.Deref(res.Error))
		}
		stopped := userRunStops(app, agent, settled, "first", "Muted turn. <!-- attn:state=waiting_input -->")
		// Flush phone_push consumer in FIFO order before advancing clock past expiry.
		marker, err := cli.AskOpen(protocol.SessionID(sentinel), "", ":::question\nBarrier?\n- [ ] Yes\n:::\n", "", w.Path("sentinel-exp"))
		if err != nil {
			t.Fatal(err)
		}
		if note := phone.next(); note.Kind != "ask" || note.AskID != marker.ID {
			t.Fatalf("got push %+v while muted, want barrier ask %s", note, marker.ID)
		}
		assertPhonePushSuppressedLog(t, daemonLogOf(t, w), "waiting", session, phone.phone.PhoneID(), "bell_session=none")
		w.advance(31 * time.Second)
		settled = settleFromApp(app, stopped)
		// Next turn after expiry pushes normally (and proves the muted turn was never retroactively pushed).
		userRunStops(app, agent, settled, "second", "After expiry. <!-- attn:state=waiting_input -->")
		phone.expect("waiting", "After expiry.")
	})

	t.Run("held push evaluates bell at release time", func(t *testing.T) {
		h := newHoldWorld(t)
		stopped, agent := h.stoppedAgent()
		h.awaitHeld()

		// Muting while held suppresses release.
		res := testworld.Request(h.app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "mute-held",
			SessionID: stopped.ID, Level: protocol.PhonePushLevelNone,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "mute-held" })
		if !res.Success {
			t.Fatalf("mute held: %s", protocol.Deref(res.Error))
		}
		h.advance(holdIdleLimit + time.Second)

		// Now set a short timed mute (30s) on a second held push (held for 90s): expiry lets it release!
		settled := settleFromApp(h.app, stopped)
		shortUntil := h.clock.Now().Add(30 * time.Second).UTC().Format(time.RFC3339Nano)
		res = testworld.Request(h.app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "mute-short",
			SessionID: stopped.ID, Level: protocol.PhonePushLevelNone, Until: &shortUntil,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "mute-short" })
		if !res.Success {
			t.Fatalf("short mute: %s", protocol.Deref(res.Error))
		}
		h.typeAtTheComputer()
		userRunStops(h.app, agent, settled, "next", "Released after mute expired. <!-- attn:state=waiting_input -->")
		h.awaitHeld()
		h.advance(holdIdleLimit + time.Second)
		h.phone.expect("waiting", "Released after mute expired.")
	})

	t.Run("snooze and quiet notifications win over Bell all", func(t *testing.T) {
		w, app, cli, phone := phonePushWorld(t, true, true)
		setSetting(t, app, "asks_enabled", "true")
		session, agent, owed := owingIdleAgent(t, w, app, cli)
		settled := settleFromApp(app, owed)

		res := testworld.Request(app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "bell-all",
			SessionID: protocol.SessionID(session), Level: protocol.PhonePushLevelAll,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "bell-all" })
		if !res.Success {
			t.Fatalf("set bell all: %s", protocol.Deref(res.Error))
		}

		// Quiet notification stop must stay silent even with Bell: all.
		notificationRunStops(t, app, cli, agent, session, settled, "review update", "Quiet note. <!-- attn:state=waiting_input -->")

		// Snoozing suppresses asks even with Bell: all.
		snoozeBase := time.Now()
		if w.clock.Now().After(snoozeBase) {
			snoozeBase = w.clock.Now()
		}
		snoozeUntil := snoozeBase.Add(time.Hour).UTC().Format(time.RFC3339Nano)
		app.Send(protocol.SnoozeTurnMessage{Cmd: protocol.CmdSnoozeTurn, SessionID: protocol.SessionID(session), Until: snoozeUntil})
		testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.TurnSnoozedUntil != nil })
		if _, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nWhile snoozed?\n- [ ] Yes\n:::\n", "", w.Path(session)); err != nil {
			t.Fatal(err)
		}

		// Another unsnoozed session pushes immediately, proving neither quiet note nor snoozed ask pushed first.
		other, _ := mailIdleAgent(w, app, "other")
		asked, err := cli.AskOpen(protocol.SessionID(other), "", ":::question\nLive ask?\n- [ ] Yes\n:::\n", "", w.Path("other"))
		if err != nil {
			t.Fatal(err)
		}
		note := phone.next()
		if note.Kind != "ask" || note.AskID != asked.ID {
			t.Fatalf("got push %+v, want only unsnoozed ask %s", note, asked.ID)
		}
	})

	t.Run("automations_queue explicit Bell all opts in and Bell none mutes attention", func(t *testing.T) {
		w, app, cli, phone := phonePushWorld(t, true, true)
		setSetting(t, app, "asks_enabled", "true")
		session, agent, working, dir := automationsQueueRunAtWork(t, w, app, cli)

		// Set explicit Bell: all -> routine automated waiting stop pushes!
		res := testworld.Request(app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "auto-all",
			SessionID: protocol.SessionID(session), Level: protocol.PhonePushLevelAll,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "auto-all" })
		if !res.Success {
			t.Fatalf("auto bell all: %s", protocol.Deref(res.Error))
		}
		agent.Reply("Routine triage done. <!-- attn:state=waiting_input -->")
		stopped := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
		phone.expect("waiting", "Routine triage done.")
		settled := settleFromApp(app, stopped)
		phone.expectClear(app.SelectedProfile(), "s:"+session)

		// Set explicit Bell: none -> even needs_approval and ask are muted!
		res = testworld.Request(app, protocol.SessionPushBellSetMessage{
			Cmd: protocol.CmdSessionPushBellSet, RequestID: "auto-none",
			SessionID: protocol.SessionID(session), Level: protocol.PhonePushLevelNone,
		}, protocol.EventSessionPushBellSetResult, func(m protocol.SessionPushBellSetResultMessage) bool { return m.RequestID == "auto-none" })
		if !res.Success {
			t.Fatalf("auto bell none: %s", protocol.Deref(res.Error))
		}
		app.TypeLine(session, "apply fix")
		agent.Prompted()
		working = testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
		agent.AskApproval()
		testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
		if _, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nMuted ask?\n- [ ] Yes\n:::\n", "", dir); err != nil {
			t.Fatal(err)
		}
		// Sentinel ask on another session proves both muted approval and muted ask were dropped.
		other, _ := mailIdleAgent(w, app, "sentinel")
		sentinel, err := cli.AskOpen(protocol.SessionID(other), "", ":::question\nSentinel?\n- [ ] Yes\n:::\n", "", w.Path("sentinel"))
		if err != nil {
			t.Fatal(err)
		}
		note := phone.next()
		if note.Kind != "ask" || note.AskID != sentinel.ID {
			t.Fatalf("got push %+v, want only sentinel ask %s", note, sentinel.ID)
		}
	})
}

func TestPhonePushInlineReplyEligibilityAndMetadata(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	session, agent, owed := owingIdleAgent(t, w, app, cli)
	dir := w.Path(session)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	settled := settleFromApp(app, owed)

	// Online waiting session with live terminal is eligible.
	stopped := userRunStops(app, agent, settled, "check status", "Ready to ship. <!-- attn:state=waiting_input -->")
	waitNote := phone.next()
	if waitNote.Kind != "waiting" || !waitNote.InlineReply || waitNote.Truncated || waitNote.Ask != nil {
		t.Fatalf("waiting push = %+v, want inline_reply=true truncated=false ask=nil", waitNote)
	}
	settled = settleFromApp(app, stopped)
	phone.expectClear(app.SelectedProfile(), "s:"+session)

	// needs_approval is never eligible.
	app.TypeLine(session, "run migration")
	agent.Prompted()
	working := testworld.AwaitStateAfter(app, settled, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	agent.AskApproval()
	testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	if note := phone.next(); note.Kind != "needs_approval" || note.InlineReply {
		t.Fatalf("needs_approval push = %+v, want inline_reply=false", note)
	}

	// run_failed is never eligible.
	agent.ProgramStatus("state=error:app=claude-code")
	failed := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if note := phone.next(); note.Kind != "run_failed" || note.InlineReply {
		t.Fatalf("run_failed push = %+v, want inline_reply=false", note)
	}
	settleFromApp(app, failed)
	phone.expectClear(app.SelectedProfile(), "s:"+session)

	// Clean single yes/no one ask is eligible and carries canonical metadata.
	yesNo, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nDeploy to staging?\n- [ ] Yes\n- [ ] No\n:::\n", "", dir)
	if err != nil {
		t.Fatal(err)
	}
	yesNoNote := phone.next()
	if !yesNoNote.InlineReply || yesNoNote.Truncated || yesNoNote.Ask == nil || !yesNoNote.Ask.InlineReply ||
		yesNoNote.Ask.QuestionCount != 1 || yesNoNote.Ask.QuestionKey != "q1" || yesNoNote.Ask.QuestionKind != "one" ||
		yesNoNote.Ask.Prompt != "Deploy to staging?" || len(yesNoNote.Ask.Choices) != 2 ||
		yesNoNote.Ask.Choices[0].Label != "Yes" || yesNoNote.Ask.Choices[1].Label != "No" {
		t.Fatalf("yes/no ask push = %+v (ask=%+v), want eligible one ask metadata", yesNoNote, yesNoNote.Ask)
	}

	// Clean single one ask with 3 choices, descriptions, and Recommended is eligible.
	recAsk, err := cli.AskOpen(protocol.SessionID(session), "", ":::question store\nWhich cache store?\n- [ ] Postgres — Reuse primary DB\n- [ ] Redis\n- [ ] SQLite\nRecommended: Postgres\n:::\n", "", dir)
	if err != nil {
		t.Fatal(err)
	}
	recNote := phone.next()
	if !recNote.InlineReply || recNote.Ask == nil || !recNote.Ask.InlineReply ||
		recNote.Ask.QuestionKey != "store" || recNote.Ask.Recommended != "Postgres" ||
		len(recNote.Ask.Choices) != 3 || recNote.Ask.Choices[0].Description != "Reuse primary DB" {
		t.Fatalf("recommended ask push = %+v (ask=%+v), want eligible 3-choice ask with recommendation", recNote, recNote.Ask)
	}

	// Clean single text ask is eligible.
	if _, err := cli.AskOpen(protocol.SessionID(session), "", ":::question-text tag\nWhat release tag?\n:::\n", "", dir); err != nil {
		t.Fatal(err)
	}
	textNote := phone.next()
	if !textNote.InlineReply || textNote.Ask == nil || !textNote.Ask.InlineReply ||
		textNote.Ask.QuestionKey != "tag" || textNote.Ask.QuestionKind != "text" || textNote.Ask.QuestionCount != 1 {
		t.Fatalf("text ask push = %+v (ask=%+v), want eligible text ask", textNote, textNote.Ask)
	}

	// Ineligible asks: multi-question, >3 choices, long choice label, non-one/text kinds, hidden markdown,
	// question context, file reference, local image, follow-up thread, and over-budget payload.
	if err := os.WriteFile(dir+"/shot.png", []byte("png"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(dir+"/notes.md", []byte("hi"), 0o644); err != nil {
		t.Fatal(err)
	}
	ineligible := []struct {
		name      string
		markdown  string
		wantCount int
		wantTrunc bool
	}{
		{"two questions", ":::question\nFirst?\n- [ ] Yes\n- [ ] No\n:::\n\n:::question\nSecond?\n- [ ] Yes\n- [ ] No\n:::\n", 2, false},
		{"four choices", ":::question\nPick?\n- [ ] A\n- [ ] B\n- [ ] C\n- [ ] D\n:::\n", 1, false},
		{"long choice label", ":::question\nPick?\n- [ ] " + strings.Repeat("x", 41) + "\n- [ ] No\n:::\n", 1, false},
		{"multi-select kind", ":::question-multi\nPick any?\n- [ ] A\n- [ ] B\n:::\n", 1, false},
		{"number kind", ":::question-int\nHow many?\n:::\n", 1, false},
		{"file kind", ":::question-file\nAttach log\n:::\n", 1, false},
		{"hidden markdown prose", "Migration lock held on primary.\n\n:::question\nProceed?\n- [ ] Yes\n- [ ] No\n:::\n", 1, false},
		{"question context", ":::question\nProceed?\nDrops staging tables.\n- [ ] Yes\n- [ ] No\n:::\n", 1, false},
		{"file reference", ":::question\nApprove [notes.md](notes.md)?\n- [ ] Yes\n- [ ] No\n:::\n", 1, false},
		{"local image", "![shot](shot.png)\n\n:::question\nLooks good?\n- [ ] Yes\n- [ ] No\n:::\n", 1, false},
		{"oversized prompt drops inline_reply", ":::question\n" + strings.Repeat("Long question text ", 220) + "?\n- [ ] Yes\n- [ ] No\n:::\n", 1, true},
	}
	for _, tc := range ineligible {
		if _, err := cli.AskOpen(protocol.SessionID(session), "", tc.markdown, "", dir); err != nil {
			t.Fatalf("%s: AskOpen: %v", tc.name, err)
		}
		note := phone.next()
		if note.InlineReply || (note.Ask != nil && note.Ask.InlineReply) {
			t.Fatalf("%s: push = %+v (ask=%+v), want inline_reply=false", tc.name, note, note.Ask)
		}
		if note.Truncated != tc.wantTrunc {
			t.Fatalf("%s: truncated = %v, want %v", tc.name, note.Truncated, tc.wantTrunc)
		}
		if !tc.wantTrunc && (note.Ask == nil || note.Ask.QuestionCount != tc.wantCount) {
			t.Fatalf("%s: ask = %+v, want question_count=%d", tc.name, note.Ask, tc.wantCount)
		}
	}

	// Follow-up ask (--re) has prior thread context, so never eligible.
	var followUp protocol.Ask
	if err := cli.RunCommand("ask", protocol.SessionID(session), command.AskArgs{
		Markdown: ":::question\nConfirm again?\n- [ ] Yes\n- [ ] No\n:::\n",
		Re:       yesNo.ID,
		BaseDir:  dir,
	}, &followUp); err != nil {
		t.Fatalf("follow-up ask: %v", err)
	}
	if note := phone.next(); note.AskID != followUp.ID || note.InlineReply || (note.Ask != nil && note.Ask.InlineReply) {
		t.Fatalf("follow-up ask push = %+v, want inline_reply=false", note)
	}
	daemonLog := daemonLogOf(t, w)
	assertPhonePushSentLog(t, daemonLog, "waiting", session, phone.phone.PhoneID(), false, true)
	assertPhonePushSentLog(t, daemonLog, "ask", session, phone.phone.PhoneID(), false, true)
	assertPhonePushSentLog(t, daemonLog, "ask", session, phone.phone.PhoneID(), true, false)

	// Answering via Home Gateway using the push metadata succeeds, and a duplicate answer reports gone: true.
	gw := connectPhone(t, w, "phone-inline", app.SelectedProfile())
	gw.welcomed()
	if res := gw.answer(yesNoNote.AskID, []homegateway.HomeGatewayAskAnswer{{Key: yesNoNote.Ask.QuestionKey, Picked: []string{yesNoNote.Ask.Choices[0].Label}}}, ""); res.Error != nil || res.Gone != nil {
		t.Fatalf("inline answer = %+v, want success without gone", res)
	}
	phone.expectClear(app.SelectedProfile(), "a:"+yesNo.ID)
	if dup := gw.answer(yesNoNote.AskID, []homegateway.HomeGatewayAskAnswer{{Key: yesNoNote.Ask.QuestionKey, Picked: []string{"No"}}}, ""); dup.Error == nil || !protocol.Deref(dup.Gone) {
		t.Fatalf("duplicate answer = %+v, want error with gone=true", dup)
	}
	// Invalid choice on an open ask refuses without gone: true.
	if bad := gw.answer(recAsk.ID, []homegateway.HomeGatewayAskAnswer{{Key: "store", Picked: []string{"Memcached"}}}, ""); bad.Error == nil || protocol.Deref(bad.Gone) {
		t.Fatalf("invalid choice answer = %+v, want error with gone=false", bad)
	}
}

func TestPhonePushHeldAskAmendedOrStrandedDisablesInlineReply(t *testing.T) {
	h := newHoldWorld(t)
	setSetting(t, h.app, "asks_enabled", "true")
	session, _ := mailIdleAgent(h.world, h.app, "holder")
	seed := plantSeedAs(t, h.cli, session, "Release check")
	moveDelegationSeed(t, h.cli, session, seed, "tend", "")

	h.typeAtTheComputer()
	amendedID := h.ask(session, "Ship patch?")
	h.awaitHeld()
	if _, err := h.cli.AskAmend(protocol.SessionID(session), amendedID, "Wait for smoke tests first.", h.Path(session)); err != nil {
		t.Fatal(err)
	}
	h.advance(holdIdleLimit + time.Second)
	amendedNote := h.phone.next()
	if amendedNote.AskID != amendedID || amendedNote.InlineReply || (amendedNote.Ask != nil && amendedNote.Ask.InlineReply) {
		t.Fatalf("amended held ask = %+v (ask=%+v), want inline_reply=false", amendedNote, amendedNote.Ask)
	}

	h.typeAtTheComputer()
	stranded, err := h.cli.AskOpen(protocol.SessionID(session), seed, ":::question\nProceed with cut?\n- [ ] Yes\n- [ ] No\n:::\n", "", h.Path(session))
	if err != nil {
		t.Fatal(err)
	}
	h.awaitHeld()
	if closed := closeFromApp(h.app, session); !closed.Accepted {
		t.Fatalf("close holder: %+v", closed)
	}
	h.phone.expectClear(h.app.SelectedProfile(), "a:"+amendedID)
	h.advance(holdIdleLimit + time.Second)
	strandedNote := h.phone.next()
	if strandedNote.AskID != stranded.ID || strandedNote.InlineReply || (strandedNote.Ask != nil && strandedNote.Ask.InlineReply) {
		t.Fatalf("stranded held ask = %+v (ask=%+v), want inline_reply=false", strandedNote, strandedNote.Ask)
	}
}

func TestPhonePushAmendingAnAskClearsItsInlineReplyNotification(t *testing.T) {
	w, app, cli, phone := phonePushWorld(t, true, true)
	setSetting(t, app, "asks_enabled", "true")
	session, _, owed := owingIdleAgent(t, w, app, cli)
	dir := w.Path(session)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	settleFromApp(app, owed)

	opened, err := cli.AskOpen(protocol.SessionID(session), "", ":::question\nDeploy to staging?\n- [ ] Yes\n- [ ] No\n:::\n", "", dir)
	if err != nil {
		t.Fatal(err)
	}
	if note := phone.next(); note.AskID != opened.ID || !note.InlineReply {
		t.Fatalf("ask push = %+v, want inline_reply=true", note)
	}
	if _, err := cli.AskAmend(protocol.SessionID(session), opened.ID, "The migration lock changed; do not deploy yet.", dir); err != nil {
		t.Fatal(err)
	}
	phone.expectClear(app.SelectedProfile(), "a:"+opened.ID)
}
