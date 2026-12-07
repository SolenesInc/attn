package daemon_test

import (
	"fmt"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	peerHeader      = "This message is from another agent, not from your user."
	steerLine       = "The sender chose not to stop your turn."
	interruptLine   = "Your work so far is in this conversation."
	interruptOrigin = "who stopped your turn to send this"
)

func sendPeerMessage(t *testing.T, cli *client.Client, from, to, body string, flags ...string) *protocol.AgentMsgResult {
	t.Helper()
	result, err := peerMessage(cli, from, to, body, flags...)
	if err != nil {
		t.Fatalf("%s messages %s with %v: %v", from, to, flags, err)
	}
	return result
}

func peerMessage(cli *client.Client, from, to, body string, flags ...string) (*protocol.AgentMsgResult, error) {
	args := map[string]any{"target": to, "text": body}
	for _, flag := range flags {
		args[flag] = true
	}
	var result protocol.AgentMsgResult
	err := cli.RunCommand("agent msg", protocol.SessionID(from), args, &result)
	return &result, err
}

func peerMessageStatus(t *testing.T, cli *client.Client, from, id string) *protocol.AgentPeerMessage {
	t.Helper()
	status, err := cli.AgentMsgStatus(id, protocol.SessionID(from))
	if err != nil {
		t.Fatalf("%s asks for the status of %s: %v", from, id, err)
	}
	return status
}

func leadAndWorkingClaude(t *testing.T) (*world, *testworld.Peer, *client.Client, string, *fakeagent.Run) {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, run := moddedClaude(t, w, app)
	workingOn(t, app, run, session, "refactor the cache")
	return w, app, cli, session, run
}

func TestASteerReachesAWorkingModdedClaudeAtItsNextToolCallWithoutStoppingTheTurn(t *testing.T) {
	w, _, cli, session, run := leadAndWorkingClaude(t)
	settled := w.PauseAt(pausepoint.InboxRingSettled)

	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusSteered || !strings.Contains(sent.Detail, "its turn goes on") {
		t.Fatalf("a steer to a working agent = %+v, want steered", sent)
	}
	modEvent(t, run, fakeagent.ModEventHeld, "slog")
	appended := run.ModToolBoundary()
	if len(appended) != 1 || !strings.Contains(appended[0], "New code logs through slog") || !strings.Contains(appended[0], peerHeader) || !strings.Contains(appended[0], steerLine) {
		t.Fatalf("at the next tool call the mod appended %q, want the steer under the peer header", appended)
	}
	settled.Await()
	settled.Release()
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnSteer {
		t.Fatalf("the steer's status = %+v, want delivered as a steer", status)
	}
	run.Reply("Refactored with slog. <!-- attn:state=waiting_input -->")
	nothingElsePrompted(t, w.App(), run, session)
}

func TestASteerToAClaudeShownWorkingSteersBeforeTheDaemonAppliesItsWorkingState(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, run := moddedClaude(t, w, app)
	applying := w.PauseEvery(pausepoint.MonitorViewApplying + ":" + string(protocol.SessionStateWorking))
	app.TypeLine(session, "refactor the cache")
	applying.Await()
	app.Send(protocol.MuteAuthorMessage{Cmd: protocol.CmdMuteAuthor, Author: "octocat"})
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

	enqueuing := w.PauseAt(pausepoint.ClaudeModEnqueuing)
	sent := make(chan *protocol.AgentMsgResult, 1)
	done := make(chan struct{})
	go func() {
		defer close(done)
		result, err := peerMessage(cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
		if err != nil {
			t.Errorf("lead's steer: %v", err)
		}
		sent <- result
	}()
	if enqueuing.AwaitBefore(done) {
		w.pauses.Close()
	}
	if got := <-sent; got.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to an agent the app shows working = %+v, want steered", got)
	}
	modEvent(t, run, fakeagent.ModEventHeld, "slog")
}

func TestASteerOrInterruptAnotherMessagesRingPlacesReportsHowTheTurnTookIt(t *testing.T) {
	for flag, want := range map[string]protocol.AgentMsgStatus{"steer": protocol.AgentMsgStatusSteered, "interrupt": protocol.AgentMsgStatusInterrupted} {
		t.Run(flag, func(t *testing.T) {
			w, _, cli, session, run := leadAndWorkingClaude(t)
			registerSessions(t, w, cli, "reviewer")
			saved := w.PauseAt(pausepoint.PeerMessageSaved)

			result := make(chan *protocol.AgentMsgResult, 1)
			go func() {
				sent, err := peerMessage(cli, "lead", session, "Rename the flag to ttl_seconds.", flag)
				if err != nil {
					t.Errorf("lead's %s: %v", flag, err)
				}
				result <- sent
			}()
			saved.Await()
			sendPeerMessage(t, cli, "reviewer", session, "The cache tests pass on my side.")
			modEvent(t, run, fakeagent.ModEventHeld, "ttl_seconds")
			saved.Release()
			if sent := <-result; sent.Status != want {
				t.Fatalf("the %s that the reviewer's message placed = %+v, want %s", flag, sent, want)
			}
		})
	}
}

func TestAnInterruptStopsAWorkingModdedClaudeAndStartsItsNextTurn(t *testing.T) {
	w, app, cli, session, run := leadAndWorkingClaude(t)
	settled := w.PauseAt(pausepoint.InboxRingSettled)

	shownBefore := len(sessionUpdatesOf(app, session))
	sent := sendPeerMessage(t, cli, "lead", session, "Stop the CacheLayer refactor; the seed asks only for the TTL line.", "interrupt")
	if sent.Status != protocol.AgentMsgStatusInterrupted || !strings.Contains(sent.Detail, "turn stopped") {
		t.Fatalf("an interrupt to a working agent = %+v, want interrupted", sent)
	}
	modEvent(t, run, fakeagent.ModEventHeld, "CacheLayer")
	run.ModAbortLands()
	got := run.Prompted()
	if !strings.Contains(got, "Stop the CacheLayer refactor") || !strings.Contains(got, interruptOrigin) || !strings.Contains(got, peerHeader) || !strings.Contains(got, interruptLine) || !run.ThroughMod || run.AsUser {
		t.Fatalf("after the abort the agent took %q (through the mod: %t, as the user: %t), want the interrupt under the peer header in attn's voice", got, run.ThroughMod, run.AsUser)
	}
	settled.Await()
	settled.Release()
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
		t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
	}

	later := sendPeerMessage(t, cli, "lead", session, "The TTL lives in config/cache.yaml.")
	if later.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message during the interrupt's turn = %+v, want queued", later)
	}
	updates := sessionUpdatesOf(app, session)
	for _, shown := range updates[shownBefore:] {
		if shown.State != protocol.SessionStateWorking || protocol.Deref(shown.TurnOpenedAt) != protocol.Deref(updates[shownBefore-1].TurnOpenedAt) {
			t.Fatalf("across the mod's own abort the app was shown %s (%s) with its turn opened at %q, want it working on its next turn with no turn opened", shown.State, protocol.Deref(shown.StateReason), protocol.Deref(shown.TurnOpenedAt))
		}
	}
	run.Reply("Only the TTL line changed. <!-- attn:state=waiting_input -->")
	if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || !run.ThroughMod {
		t.Fatalf("after the interrupt's turn the agent took %q (through the mod: %t), want the later message's doorbell", got, run.ThroughMod)
	}
}

func TestAHeldSteerOrInterruptGivenBackWaitsAsAQueuedMessage(t *testing.T) {
	for _, flag := range []string{"steer", "interrupt"} {
		for _, back := range []string{"esc", "reload"} {
			t.Run(flag+" at "+back, func(t *testing.T) {
				_, app, cli, session, run := leadAndWorkingClaude(t)
				sent := sendPeerMessage(t, cli, "lead", session, "Rename the flag to ttl_seconds.", flag)
				if sent.Status == protocol.AgentMsgStatusQueued {
					t.Fatalf("the %s to a working agent = %+v, want the mod to hold it", flag, sent)
				}
				modEvent(t, run, fakeagent.ModEventHeld, "ttl_seconds")
				if back == "esc" {
					stoppedByEsc(t, app, run, session)
					workingOn(t, app, run, session, "carry on with the cache")
				} else {
					run.ModReload()
				}
				run.Reply("Carried on. <!-- attn:state=waiting_input -->")
				if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || strings.Contains(got, "ttl_seconds") || !run.ThroughMod || run.AsUser {
					t.Fatalf("after the give-back the agent took %q (through the mod: %t, as the user: %t), want the doorbell at the turn's end", got, run.ThroughMod, run.AsUser)
				}
				if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.DeliveredAs != nil {
					t.Fatalf("the given-back %s's status = %+v, want no turn use", flag, status)
				}
			})
		}
	}
}

func TestASteerOrInterruptToAClaudeWhoseModIsNotConnectedWaitsForTheModAndIsNeverTyped(t *testing.T) {
	for _, flag := range []string{"steer", "interrupt"} {
		t.Run(flag, func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, run := moddedClaude(t, w, app)
			modLost(w, run)
			workingOn(t, app, run, session, "refactor the cache")

			sent := sendPeerMessage(t, cli, "lead", session, "Rename the flag to ttl_seconds.", flag)
			if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, claudeModNotConnectedDetail) {
				t.Fatalf("the %s to a Claude whose mod is not connected = %+v, want queued for the mod", flag, sent)
			}
			run.Reply("Refactored. <!-- attn:state=waiting_input -->")
			nothingElsePrompted(t, app, run, session)
			run.Reply("Noted. <!-- attn:state=waiting_input -->")

			run.ModReload()
			if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || strings.Contains(got, "ttl_seconds") || !run.ThroughMod {
				t.Fatalf("once the mod polled again the agent took %q (through the mod: %t), want the doorbell through the mod", got, run.ThroughMod)
			}
		})
	}
}

func TestAMessageSentAsTheUserReachesAWorkingModdedClaudeBareAndAsTheUser(t *testing.T) {
	const words = "Stop now and don't reset staging; I'm resetting it myself tonight."
	t.Run("held until the turn ends", func(t *testing.T) {
		_, _, cli, session, run := leadAndWorkingClaude(t)
		sent := sendPeerMessage(t, cli, "lead", session, words, "as_user")
		notifiedAsTheUser(t, sent)
		modEvent(t, run, fakeagent.ModEventHeld, words)
		run.Reply("Refactored. <!-- attn:state=waiting_input -->")
		if got := run.Prompted(); got != words || !run.ThroughMod || !run.AsUser {
			t.Fatalf("at the turn's end the agent took %q (through the mod: %t, as the user: %t), want the bare words as the user", got, run.ThroughMod, run.AsUser)
		}
		status := peerMessageStatus(t, cli, "lead", sent.MessageID)
		if !protocol.Deref(status.AsUser) || status.Sender.Ref != "session:lead" {
			t.Fatalf("the status of a message sent as the user = %+v, want its sender and as_user", status)
		}
	})
	t.Run("interrupt", func(t *testing.T) {
		_, _, cli, session, run := leadAndWorkingClaude(t)
		sent := sendPeerMessage(t, cli, "lead", session, words, "interrupt", "as_user")
		if sent.Status != protocol.AgentMsgStatusInterrupted || !strings.Contains(sent.Detail, "as the user's words") {
			t.Fatalf("an interrupt as the user = %+v, want interrupted as the user", sent)
		}
		modEvent(t, run, fakeagent.ModEventHeld, "staging")
		run.ModAbortLands()
		if got := run.Prompted(); got != words || !run.ThroughMod || !run.AsUser {
			t.Fatalf("after the abort the agent took %q (through the mod: %t, as the user: %t), want the bare words as the user", got, run.ThroughMod, run.AsUser)
		}
	})
	t.Run("steer is refused", func(t *testing.T) {
		w := newWorld(t, fakeagent.Claude)
		cli := w.Client()
		registerSessions(t, w, cli, "lead", "builder")
		if _, err := peerMessage(cli, "lead", "builder", words, "steer", "as_user"); client.ErrorCode(err) != "as_user_with_steer" {
			t.Fatalf("a steer as the user = %v, want as_user_with_steer", err)
		}
		if _, err := peerMessage(cli, "lead", "builder", words, "steer", "interrupt"); client.ErrorCode(err) != "steer_and_interrupt" {
			t.Fatalf("a steer that also interrupts = %v, want steer_and_interrupt", err)
		}
	})
}

func notifiedAsTheUser(t *testing.T, sent *protocol.AgentMsgResult) {
	t.Helper()
	if sent.Status != protocol.AgentMsgStatusNotified || !protocol.Deref(sent.AsUser) {
		t.Fatalf("a message as the user to a working agent = %+v, want it notified as the user", sent)
	}
}

func TestAMessageSentAsTheUserReachesAWorkingAgentBeforeItsTurnEnds(t *testing.T) {
	const words = "Leave the staging database alone; I am resetting it myself tonight."
	for _, tc := range []struct {
		name  string
		reach func(t *testing.T)
	}{
		{"claude types it once the grace period ends", func(t *testing.T) {
			w, _, cli, session, run := leadAndWorkingClaude(t)
			w.awaitArmed(claudemod.GraceTimer)
			notifiedAsTheUser(t, sendPeerMessage(t, cli, "lead", session, words, "as_user"))
			modEvent(t, run, fakeagent.ModEventHeld, words)
			advanceWhileTheModPolls(w, usersWordsGrace)
			typedIntoTheRunningTurn(t, run, words)
		}},
		{"shared codex takes it, and a Quick Capture after it, into the running turn", func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, run := sharedCodexInATurn(t, w, app)
			before := shownNow(app, session)
			notifiedAsTheUser(t, sendPeerMessage(t, cli, "lead", session, words, "as_user"))
			if got := w.CodexServer().Prompted(run.ConversationID); got != words {
				t.Fatalf("the running turn took %q, want the user's words", got)
			}
			sendQuickCapture(t, w.TrustedApp(), sessionMailbox(session), "and check the totals")
			if got := w.CodexServer().Prompted(run.ConversationID); !strings.Contains(got, "and check the totals") || strings.Contains(got, words) {
				t.Fatalf("the running turn took %q next, want the Quick Capture alone", got)
			}
			stayedWorkingOnOneTurn(t, app, session, before, func() { run.Reply("Left staging alone and checked the totals. <!-- attn:state=idle -->") })
		}},
		{"sigma takes it into the running turn from the user", func(t *testing.T) {
			w := newWorld(t, fakeagent.Sigma)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
			notifiedAsTheUser(t, sendPeerMessage(t, cli, "lead", session, words, "as_user"))
			if got := server.Prompted(session); !got.Steer || got.Author == "attn" || got.Text != words {
				t.Fatalf("Sigma took %+v, want the user's words from the user steered into the running turn", got)
			}
		}},
		{"a plugin driver is asked to deliver it in the user's voice", func(t *testing.T) {
			inBubbleWithAgents(t, func(t *testing.T, w *world) {
				w.finishStartupWork()
				app, cli := w.App(), w.Client()
				driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true, "message_delivery": true, "attributed_input": true})
				awaitDriverAvailable(app, "snipe")
				author, _ := spawnDriven(w, app, driver, w.Path("author"))
				recipient, run := spawnDriven(w, app, driver, w.Path("recipient"))
				reportDriverConversation(driver, run, 1, "native-conversation")
				if err := driver.state(run, 2, protocol.StateWorking); err != nil {
					t.Fatal(err)
				}
				testworld.AwaitSession(app, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				sent := make(chan *protocol.AgentMsgResult, 1)
				go func() { sent <- sendPeerMessage(t, cli, author, recipient, words, "as_user") }()
				var input deliveredMessage
				driver.answer(driver.asked("driver.deliver_message", &input), map[string]bool{"ok": true})
				if input.Voice != "user" || input.Text != words {
					t.Fatalf("the driver was asked to deliver %+v, want the user's words in the user's voice", input)
				}
				notifiedAsTheUser(t, <-sent)
			})
		}},
		{"a terminal-only agent has it typed", func(t *testing.T) {
			inBubbleWithAgents(t, func(t *testing.T, w *world) {
				w.finishStartupWork()
				app, cli := w.App(), w.Client()
				agent := w.typedAgent(t, app)
				registerSessions(t, w, cli, "lead")
				agent.reports(protocol.StateWorking)
				testworld.AwaitSession(app, agent.id, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
				notifiedAsTheUser(t, sendPeerMessage(t, cli, "lead", agent.id, words, "as_user"))
				if pasted := agent.term.Pasted(); len(pasted) != 1 || pasted[0] != words {
					t.Fatalf("the terminal was pasted %q, want the user's words", pasted)
				}
			})
		}},
	} {
		t.Run(tc.name, tc.reach)
	}
}

func TestAgentInboxSkipsAMessageSentAsTheUserWhichStillReachesTheAgentAsTheUsersWords(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, run := moddedClaude(t, w, app)
	modLost(w, run)

	const words = "Leave the staging database alone."
	if sent := sendPeerMessage(t, cli, "lead", session, words, "as_user"); sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a message as the user to a Claude whose mod is lost = %+v, want it queued for the mod", sent)
	}
	sendAgentMessage(t, cli, "lead", session, "the schema changed")
	if read := readInbox(t, cli, session, 0); inboxContents(read.Items) != "the schema changed" || read.Remaining != 0 {
		t.Fatalf("attn agent inbox read %q with %d remaining, want the agent's message alone and nothing left to read", inboxContents(read.Items), read.Remaining)
	}

	run.ModReload()
	if got := run.Prompted(); got != words || !run.ThroughMod || !run.AsUser {
		t.Fatalf("once the mod polled again the agent took %q (through the mod: %t, as the user: %t), want the bare words as the user", got, run.ThroughMod, run.AsUser)
	}
}

type shownSince struct{ log, updates int }

func shownNow(app *testworld.Peer, session string) shownSince {
	return shownSince{log: len(app.Log()), updates: len(sessionUpdatesOf(app, session))}
}

func stayedWorkingOnOneTurn(t *testing.T, app *testworld.Peer, session string, before shownSince, endTurn func()) {
	t.Helper()
	endTurn()
	testworld.AwaitSessionSince(app, before.log, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	updates := sessionUpdatesOf(app, session)
	opened := protocol.Deref(updates[before.updates-1].TurnOpenedAt)
	for _, shown := range updates[before.updates : len(updates)-1] {
		if shown.State != protocol.SessionStateWorking || protocol.Deref(shown.TurnOpenedAt) != opened {
			t.Fatalf("across attn's interrupt the app was shown %s (%s) with its turn opened at %q, want it working on the turn opened at %q", shown.State, protocol.Deref(shown.StateReason), protocol.Deref(shown.TurnOpenedAt), opened)
		}
	}
	if last := updates[len(updates)-1]; protocol.Deref(last.StateReason) == "turn_aborted" {
		t.Fatalf("the turn after attn's interrupt ended as %s (%s), want it to end on its own", last.State, protocol.Deref(last.StateReason))
	}
}

func TestASteerReachesAWorkingSharedCodexInItsRunningTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, run := sharedCodexInATurn(t, w, app)

	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to a working Codex = %+v, want steered", sent)
	}
	if got := w.CodexServer().Prompted(run.ConversationID); !strings.Contains(got, "New code logs through slog") || !strings.Contains(got, peerHeader) || !strings.Contains(got, steerLine) {
		t.Fatalf("the running turn took %q, want the steer under the peer header", got)
	}
	run.Reply("Refactored with slog. <!-- attn:state=idle -->")
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnSteer {
		t.Fatalf("the steer's status = %+v, want delivered as a steer", status)
	}
}

func TestAnInterruptStopsAWorkingSharedCodexAndStartsItsNextTurnWithTheMessage(t *testing.T) {
	const words = "Leave the migration for tonight."
	for _, asUser := range []bool{false, true} {
		t.Run(fmt.Sprintf("as the user %t", asUser), func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, run := sharedCodexInATurn(t, w, app)
			flags := []string{"interrupt"}
			if asUser {
				flags = append(flags, "as_user")
			}

			before := shownNow(app, session)
			sent := sendPeerMessage(t, cli, "lead", session, words, flags...)
			if sent.Status != protocol.AgentMsgStatusInterrupted {
				t.Fatalf("an interrupt to a working Codex = %+v, want interrupted", sent)
			}
			got := w.CodexServer().Prompted(run.ConversationID)
			if asUser && got != words || !asUser && (!strings.Contains(got, words) || !strings.Contains(got, interruptOrigin) || !strings.Contains(got, peerHeader)) {
				t.Fatalf("the next turn started with %q, want the interrupt (as the user: %t)", got, asUser)
			}
			stayedWorkingOnOneTurn(t, app, session, before, func() { w.CodexServer().Reply(run.ConversationID, "Left it. <!-- attn:state=idle -->") })
			if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
				t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
			}
		})
	}
}

func TestASteerOrInterruptToAnAgentThatIsNotWorkingRingsAtOnceAsAPlainMessage(t *testing.T) {
	const words = "Use the TTL line only."
	for _, flag := range []string{"steer", "interrupt"} {
		t.Run(flag+" to Claude", func(t *testing.T) {
			w := newWorld(t, fakeagent.Claude)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, run := moddedClaude(t, w, app)
			sent := sendPeerMessage(t, cli, "lead", session, words, flag)
			if sent.Status != protocol.AgentMsgStatusNotified {
				t.Fatalf("a %s to an idle agent = %+v, want it notified at once", flag, sent)
			}
			if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || strings.Contains(got, words) || !run.ThroughMod || run.AsUser {
				t.Fatalf("the idle agent took %q (through the mod: %t, as the user: %t), want the doorbell, in attn's voice through the mod", got, run.ThroughMod, run.AsUser)
			}
			if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.DeliveredAs != nil {
				t.Fatalf("msg-status says a running turn took the message as %s, but no turn was running", *status.DeliveredAs)
			}
		})
		t.Run(flag+" to an app server", func(t *testing.T) {
			eachAppServer(t, func(t *testing.T, h fakeagent.Harness) {
				w := newWorld(t, h)
				app, cli := w.App(), w.Client()
				registerSessions(t, w, cli, "lead")
				session, view, server := appServerSession(t, w, app, h)
				testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
				sent := sendPeerMessage(t, cli, "lead", session, words, flag)
				if sent.Status != protocol.AgentMsgStatusNotified {
					t.Fatalf("a %s to an idle %s = %+v, want it notified at once", flag, h, sent)
				}
				if submitted := server.Prompted(view.ConversationID); !strings.Contains(submitted.Text, cliInboxDoorbell) {
					t.Fatalf("the idle %s took %+v, want the doorbell", h, submitted)
				}
			})
		})
	}
}

func TestAnInterruptSentAfterTheUserStoppedClaudeNeverStopsTheUsersNextTurn(t *testing.T) {
	_, app, cli, session, run := leadAndWorkingClaude(t)
	stoppedByEsc(t, app, run, session)

	sent := sendPeerMessage(t, cli, "lead", session, "Rename the flag to ttl_seconds.", "interrupt")
	if sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("an interrupt to a session the user stopped = %+v, want queued", sent)
	}
	workingOn(t, app, run, session, "carry on with the cache")
	run.Reply("Carried on. <!-- attn:state=waiting_input -->")
	if got := run.Prompted(); !strings.Contains(got, inboxDoorbell) || strings.Contains(got, "ttl_seconds") || !run.ThroughMod || run.AsUser {
		t.Fatalf("after the user's turn the agent took %q (through the mod: %t, as the user: %t), want the doorbell, with the user's turn left to end on its own", got, run.ThroughMod, run.AsUser)
	}
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.DeliveredAs != nil {
		t.Fatalf("the interrupt's status = %+v, want no turn use", status)
	}
}

func TestASteerReachesAWorkingSigmaInItsRunningTurn(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")

	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to a working Sigma = %+v, want steered", sent)
	}
	got := server.Prompted(session)
	if !got.Steer || got.Author != "attn" || !strings.Contains(got.Text, "New code logs through slog") || !strings.Contains(got.Text, steerLine) {
		t.Fatalf("Sigma took %+v, want the steer under the peer header, from attn, into the running turn", got)
	}
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnSteer {
		t.Fatalf("the steer's status = %+v, want delivered as a steer", status)
	}
}

func TestAnAgentsSteerThatTheUsersStopWithdrewWaitsUnreadUntilTheyRunTheChatAgainAndReachesTheAgentAfterThatRun(t *testing.T) {
	for _, tc := range []struct{ name, again string }{
		{name: "their words", again: "words"},
		{name: "continue", again: "continue"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w := newWorld(t, fakeagent.Sigma)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
			sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
			if sent.Status != protocol.AgentMsgStatusSteered {
				t.Fatalf("a steer to a working Sigma = %+v, want steered", sent)
			}
			server.Prompted(session)

			chat := protocol.SessionID(session)
			settled := w.PauseAt(pausepoint.InboxRingSettled)
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
			server.AwaitInterrupted(session)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			settled.Await()
			settled.Release()
			if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.ReadAt != nil || status.DeliveredAs != nil {
				t.Fatalf("the withdrawn steer reads %+v, want it unread with no turn use", status)
			}

			mark := len(app.Log())
			if tc.again == "words" {
				requireTalked(t, "the user's next prompt", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: chat, Text: "carry on with the cache"}))
				if got := server.Prompted(session); got.Text != "carry on with the cache" {
					t.Fatalf("after the stop Sigma took %+v first, want the user's next prompt", got)
				}
			} else {
				requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: chat}))
			}
			testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
			server.Reply(session, "Carried on. <!-- attn:state=idle -->")
			if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, cliInboxDoorbell) || strings.Contains(got.Text, "slog") {
				t.Fatalf("after the user's run Sigma took %+v, want the doorbell for the withdrawn steer", got)
			}
		})
	}
}

func TestAttnsMailToASigmaChatTheUserStoppedWaitsOutTheStopHoldThenReachesTheChat(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	chat := protocol.SessionID(session)
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
	server.AwaitInterrupted(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	sent := sendAgentMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.")
	if want := "or in " + harness.StopHold.String() + " at most"; !strings.Contains(sent.Detail, want) {
		t.Fatalf("the sender was told %q, want it to say the message lands after the user's next prompt %s", sent.Detail, want)
	}

	w.awaitTimer(daemon.StopHoldTimer)
	w.advance(harness.StopHold)
	if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, cliInboxDoorbell) {
		t.Fatalf("once the stop's hold ended Sigma took %+v, want the doorbell from attn", got)
	}
}

func TestASteerTheUsersStopWithdrewReachesSigmaAfterAContinuedRunThatEndsBeforeAttnResolvesIt(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "state_replay_enabled", "true")
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	sent := sendPeerMessage(t, cli, "lead", session, "New code logs through slog, not log.Printf.", "steer")
	if sent.Status != protocol.AgentMsgStatusSteered {
		t.Fatalf("a steer to a working Sigma = %+v, want steered", sent)
	}
	server.Prompted(session)

	chat := protocol.SessionID(session)
	mark := len(app.Log())
	requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: chat}))
	server.AwaitInterrupted(session)
	testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	resolving := w.PauseAt(pausepoint.SessionResolverPass)
	verdict := w.PauseAt(pausepoint.ClassifierVerdictApplied)
	requireTalked(t, "continue", talkToChat(app, "continue-1", protocol.ChatContinueMessage{Cmd: protocol.CmdChatContinue, RequestID: "continue-1", SessionID: chat}))
	resolving.Await()
	server.Reply(session, "The provider refused the request. <!-- attn:state=idle -->")
	verdict.Await()
	verdict.Release()
	resolving.Release()

	if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, cliInboxDoorbell) || strings.Contains(got.Text, "slog") {
		t.Fatalf("after a continued run that ended before attn resolved it, Sigma took %+v, want the doorbell for the withdrawn steer", got)
	}
}

func TestAnInterruptStopsAWorkingSigmaAndStartsItsNextRunWithTheMessage(t *testing.T) {
	const words = "Leave the migration for tonight."
	for _, asUser := range []bool{false, true} {
		t.Run(fmt.Sprintf("as the user %t", asUser), func(t *testing.T) {
			w := newWorld(t, fakeagent.Sigma)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
			flags := []string{"interrupt"}
			if asUser {
				flags = append(flags, "as_user")
			}

			before := shownNow(app, session)
			sent := sendPeerMessage(t, cli, "lead", session, words, flags...)
			if sent.Status != protocol.AgentMsgStatusInterrupted {
				t.Fatalf("an interrupt to a working Sigma = %+v, want interrupted", sent)
			}
			server.AwaitInterrupted(session)
			got := server.Prompted(session)
			if got.Steer || got.AuthorID != "attn" || asUser && (got.Text != words || got.Author == "attn") || !asUser && (got.Author != "attn" || !strings.Contains(got.Text, words) || !strings.Contains(got.Text, interruptOrigin)) {
				t.Fatalf("after the interrupt Sigma took %+v, want the message as its next run (as the user: %t)", got, asUser)
			}
			stayedWorkingOnOneTurn(t, app, session, before, func() { server.Reply(session, "Left it. <!-- attn:state=idle -->") })
			if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
				t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
			}
		})
	}
}

func TestAnInterruptToSigmaKeepsTheUsersQueuedPromptsForAfterItsMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	server.QueueFromTile(session, "Then bump the cache TTL.")
	queued := server.Prompted(session)

	sent := sendPeerMessage(t, cli, "lead", session, "Leave the migration for tonight.", "interrupt")
	if sent.Status != protocol.AgentMsgStatusInterrupted {
		t.Fatalf("an interrupt to a working Sigma = %+v, want interrupted", sent)
	}
	server.AwaitInterrupted(session)
	if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, "Leave the migration for tonight.") {
		t.Fatalf("after the interrupt Sigma took %+v first, want the interrupt's message to start the next run", got)
	}
	again := server.Prompted(session)
	if again.Text != queued.Text || again.Author != queued.Author || again.AuthorID != queued.AuthorID || again.Steer || again.RequestID == queued.RequestID {
		t.Fatalf("after the message Sigma took %+v, want the user's withdrawn prompt %+v submitted again as theirs, without steer, under a new request id", again, queued)
	}
}

func TestAnInterruptWhoseMessageSigmaRefusesEndsTheRunAndQueuesTheMessage(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	server.RefuseNextSubmit(session, "TargetUnavailable")

	sent := sendPeerMessage(t, cli, "lead", session, "Leave the migration for tonight.", "interrupt")
	if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "TargetUnavailable") {
		t.Fatalf("an interrupt whose message Sigma refused = %+v, want it queued with the refusal", sent)
	}
	server.AwaitInterrupted(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State != protocol.SessionStateWorking })
	if got := server.Prompted(session); got.Author != "attn" || !strings.Contains(got.Text, cliInboxDoorbell) {
		t.Fatalf("once the interrupted run ended Sigma took %+v, want the inbox doorbell for the queued message", got)
	}
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); status.DeliveredAs != nil {
		t.Fatalf("the interrupt's status = %+v, want it queued with no turn use", status)
	}
}

func TestASteerOrInterruptToAWorkingPluginDriverQueuesWithTheReason(t *testing.T) {
	for _, flag := range []string{"steer", "interrupt"} {
		t.Run(flag, func(t *testing.T) {
			inBubbleWithAgents(t, func(t *testing.T, w *world) {
				w.finishStartupWork()
				app := w.App()
				driver := connectDriver(t, w, "snipe-plugin", "snipe", map[string]bool{"state_reporting": true, "message_delivery": true})
				awaitDriverAvailable(app, "snipe")
				author, _ := spawnDriven(w, app, driver, w.Path("author"))
				recipient, run := spawnDriven(w, app, driver, w.Path("recipient"))
				if err := driver.state(run, 1, protocol.StateWorking); err != nil {
					t.Fatal(err)
				}
				testworld.AwaitSession(app, recipient, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

				sent := sendPeerMessage(t, w.Client(), author, recipient, "Rename the flag to ttl_seconds.", flag)
				if sent.Status != protocol.AgentMsgStatusQueued || !strings.HasSuffix(sent.Detail, "the message waits for the turn to end)") {
					t.Fatalf("a %s to a working plugin session = %+v, want queued with the reason", flag, sent)
				}
				if err := driver.state(run, 2, protocol.StateIdle); err != nil {
					t.Fatal(err)
				}
				var ring map[string]any
				held := driver.asked("driver.deliver_message", &ring)
				if text := fmt.Sprint(ring); !strings.Contains(text, "attn agent inbox") || strings.Contains(text, "ttl_seconds") {
					t.Fatalf("at the turn's end the driver was asked to deliver %s, want the doorbell", text)
				}
				driver.answer(held, map[string]bool{"ok": true})
			})
		})
	}
}

func TestASteerOrInterruptSentDuringAPermissionQuestionWaitsForItAndTheTurnGoesOnToTakeIt(t *testing.T) {
	approve := func(t *testing.T, w *world, app *testworld.Peer, session string) {
		t.Helper()
		mark := len(app.Log())
		if err := w.Client().UpdateState(protocol.TerminalID(w.Terminal(session)), protocol.StateWorking); err != nil {
			t.Fatalf("approve: %v", err)
		}
		testworld.AwaitSessionSince(app, mark, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	}

	t.Run("steer", func(t *testing.T) {
		w, app, cli, session, run := leadAndWorkingClaude(t)
		settled := w.PauseAt(pausepoint.InboxRingSettled)
		permissionQuestion(t, w, app, session)

		sent := sendPeerMessage(t, cli, "lead", session, "Use the existing cache helper.", "steer")
		if sent.Status != protocol.AgentMsgStatusSteered {
			t.Fatalf("a steer during the turn's permission question = %+v, want the mod to hold it for the turn", sent)
		}
		modEvent(t, run, fakeagent.ModEventHeld, "existing cache helper")
		approve(t, w, app, session)
		appended := run.ModToolBoundary()
		if len(appended) != 1 || !strings.Contains(appended[0], "Use the existing cache helper.") || !strings.Contains(appended[0], steerLine) {
			t.Fatalf("at the first tool call after the approval the mod appended %q, want the steer", appended)
		}
		settled.Await()
		settled.Release()
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnSteer {
			t.Fatalf("the steer's status = %+v, want delivered as a steer", status)
		}
	})

	t.Run("interrupt", func(t *testing.T) {
		w, app, cli, session, run := leadAndWorkingClaude(t)
		settled := w.PauseAt(pausepoint.InboxRingSettled)
		permissionQuestion(t, w, app, session)

		sent := sendPeerMessage(t, cli, "lead", session, "Stop: the cache helper is being removed.", "interrupt")
		if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "approval") || !strings.Contains(sent.Detail, "interrupt") {
			t.Fatalf("an interrupt during the turn's permission question = %+v, want it kept back until the question closes", sent)
		}
		approve(t, w, app, session)
		modEvent(t, run, fakeagent.ModEventHeld, "cache helper is being removed")
		run.ModAbortLands()
		if got := run.Prompted(); !strings.Contains(got, "Stop: the cache helper is being removed.") || !strings.Contains(got, interruptOrigin) || !run.ThroughMod || run.AsUser {
			t.Fatalf("after the approval the interrupt's abort started a turn with %q (through the mod: %t, as the user: %t), want the interrupt", got, run.ThroughMod, run.AsUser)
		}
		settled.Await()
		settled.Release()
		if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
			t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
		}
	})
}

func TestASteerOrInterruptHeldUntilTheTurnEndsOnItsOwnArrivesAsTheNextPrompt(t *testing.T) {
	for _, flag := range []string{"steer", "interrupt"} {
		t.Run(flag, func(t *testing.T) {
			w, _, cli, session, run := leadAndWorkingClaude(t)
			settled := w.PauseAt(pausepoint.InboxRingSettled)
			sent := sendPeerMessage(t, cli, "lead", session, "Keep the cache key unchanged.", flag)
			if sent.Status == protocol.AgentMsgStatusQueued {
				t.Fatalf("the %s to a working agent = %+v, want the mod to hold it", flag, sent)
			}
			modEvent(t, run, fakeagent.ModEventHeld, "cache key unchanged")
			if held := peerMessageStatus(t, cli, "lead", sent.MessageID); held.State != protocol.AgentMessageStateNotified || held.ReadAt != nil || held.DeliveredAs != nil {
				t.Fatalf("while the mod holds the %s its status = %+v, want notified: the running turn has not taken it", flag, held)
			}
			run.Reply("Checked the cache. <!-- attn:state=waiting_input -->")
			if got := run.Prompted(); !strings.Contains(got, "Keep the cache key unchanged.") || !run.ThroughMod {
				t.Fatalf("after the turn ended on its own the agent took %q (through the mod: %t), want the held %s as its next prompt", got, run.ThroughMod, flag)
			}
			settled.Await()
			settled.Release()
			status := peerMessageStatus(t, cli, "lead", sent.MessageID)
			if status.State != protocol.AgentMessageStateRead || status.DeliveredAs != nil || protocol.Deref(status.Turn) != protocol.PeerTurn(flag) {
				t.Fatalf("the %s's status = %+v, want it read, asked as a %s and taken as the next prompt, not by the running turn", flag, status, flag)
			}
		})
	}
}

func TestASteerOrInterruptToACodexWhoseTurnEndedFirstStartsItsNextTurnAndSaysSo(t *testing.T) {
	for _, flag := range []string{"steer", "interrupt"} {
		t.Run(flag, func(t *testing.T) {
			w := newWorld(t, fakeagent.Codex)
			app, cli := w.App(), w.Client()
			registerSessions(t, w, cli, "lead")
			session, run := sharedCodexInATurn(t, w, app)
			starting := w.PauseAt(pausepoint.CodexTurnStarting)

			type answer struct {
				sent *protocol.AgentMsgResult
				err  error
			}
			answered := make(chan answer, 1)
			go func() {
				sent, err := peerMessage(cli, "lead", session, "Keep the cache key unchanged.", flag)
				answered <- answer{sent, err}
			}()
			starting.Await()
			run.Reply("Checked the cache. <!-- attn:state=idle -->")
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			starting.Release()
			got := <-answered
			if got.err != nil {
				t.Fatalf("the %s: %v", flag, got.err)
			}
			if got.sent.Status != protocol.AgentMsgStatusNotified {
				t.Fatalf("a %s that reached Codex after its turn ended = %+v, want notified, not %s", flag, got.sent, flag)
			}
			if prompt := w.CodexServer().Prompted(run.ConversationID); !strings.Contains(prompt, "Keep the cache key unchanged.") {
				t.Fatalf("Codex's next turn started with %q, want the %s", prompt, flag)
			}
			status := peerMessageStatus(t, cli, "lead", got.sent.MessageID)
			if status.DeliveredAs != nil || protocol.Deref(status.Turn) != protocol.PeerTurn(flag) {
				t.Fatalf("the %s's status = %+v, want it asked as a %s and taken as the next prompt", flag, status, flag)
			}
		})
	}
}

func TestAnInterruptToSigmaDuringAnApprovalWaitsForTheApprovalAndThenStopsTheRun(t *testing.T) {
	w := newWorld(t, fakeagent.Sigma)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "lead")
	session, server := workingSigmaChat(t, w, app, "find the flaky checkout test")
	server.AskApproval(session)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	submitted := server.Submissions(session)

	sent := sendPeerMessage(t, cli, "lead", session, "Leave the migration for tonight.", "interrupt")
	if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "approval") {
		t.Fatalf("an interrupt while Sigma waits on an approval = %+v, want it kept back until the approval closes", sent)
	}
	if got := server.Submissions(session); got != submitted {
		t.Fatalf("Sigma took %d submissions during its approval, want none", got-submitted)
	}
	server.Work(session)
	server.AwaitInterrupted(session)
	if got := server.Prompted(session); got.Steer || !strings.Contains(got.Text, "Leave the migration for tonight.") || !strings.Contains(got.Text, interruptOrigin) {
		t.Fatalf("after the approval Sigma took %+v, want the interrupt as its next run", got)
	}
	sendPeerMessage(t, cli, "lead", session, "The TTL lives in config/cache.yaml.")
	if status := peerMessageStatus(t, cli, "lead", sent.MessageID); protocol.Deref(status.DeliveredAs) != protocol.PeerTurnInterrupt {
		t.Fatalf("the interrupt's status = %+v, want delivered as an interrupt", status)
	}
}
