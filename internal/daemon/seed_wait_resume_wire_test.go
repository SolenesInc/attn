package daemon_test

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/claudemod"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/garden"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/sessionmonitor"
	"github.com/victorarias/attn/internal/testworld"
)

func TestSeedMailReopensAWaitingCodexTenderAsItselfWithItsNote(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	set, err := waitAs(t, cli, delegated, true)
	if err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	if set.Seed.Wait == nil || set.Seed.Wait.Note != waitNote {
		t.Fatalf("seed wait = %+v, want the seed waiting with its note", set)
	}
	endsTurnAndCloses(t, w, set, first)

	mark := len(app.Log())
	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	relaunched := w.Launched(string(session))
	if !relaunched.Resumed || relaunched.ConversationID != first.ConversationID {
		t.Fatalf("the wake ran %s %q, want it resuming conversation %s", relaunched.Harness, relaunched.Argv, first.ConversationID)
	}
	got := relaunched.DeliveredPrompt()
	if !strings.Contains(got, waitNote) || !strings.Contains(got, seed) {
		t.Fatalf("the woken tender received %q, want the wait note of %s", got, seed)
	}
	if mail := seedMail(t, cli, string(session), seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
		t.Fatalf("the woken tender's seed mailbox holds %+v, want the message", mail)
	}
	awaitWaitEnded(t, app, mark, seed)
	if reopened := showSession(t, cli, string(session)); protocol.Deref(reopened.ClosedAt) != "" {
		t.Errorf("the ledger still shows %s closed after the wake", session)
	}
}

func TestATenderClosedBeforeReadingItsSeedMailIsResumedAgainForIt(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	waitingAndClosed(t, w, cli, delegated, first)

	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	woken := w.Launched(string(session))
	if got := woken.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the woken tender received %q, want the wait note", got)
	}
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait once its mail rang, before the tender read it", seed)
	}

	closePane(app, sessionPane{session: string(session)})
	awaitClosed(app, string(session))
	again := w.Launched(string(session))
	if !again.Resumed || again.ConversationID != first.ConversationID {
		t.Fatalf("after the close the tender ran %s %q, want it resuming conversation %s", again.Harness, again.Argv, first.ConversationID)
	}
	if got := again.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender woken again received %q, want the wait note", got)
	}

	mark := len(app.Log())
	if mail := seedMail(t, cli, string(session), seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
		t.Fatalf("the tender woken again reads %+v, want the unread message", mail)
	}
	awaitWaitEnded(t, app, mark, seed)
}

func TestATenderResumedBeforeItsCloseReleasedTheConversationKeepsItUnarchived(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	releasing := w.PauseAt(pausepoint.SessionCloseReleasing)
	released := w.PauseAt(pausepoint.SessionCloseReleased)
	waitingAndClosed(t, w, cli, delegated, first)
	releasing.Await()

	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	woken := w.Launched(string(session))
	if !woken.Resumed || woken.ConversationID != first.ConversationID {
		t.Fatalf("the wake ran %s %q, want it resuming conversation %s", woken.Harness, woken.Argv, first.ConversationID)
	}
	if got := woken.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the woken tender received %q, want the wait note", got)
	}
	releasing.Release()
	released.Await()
	released.Release()
	if archivedInCodex(t, w, first.ConversationID) {
		t.Fatalf("the earlier close of %s archived conversation %s, which the resumed tender holds", session, first.ConversationID)
	}
}

func TestAResumedCodexTenderGetsItsMailOnlyOnceItHasBooted(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	first.Reply("Opened the pull request. Should I wait for its review? <!-- attn:state=waiting_input -->")
	closing := testworld.AwaitSession(app, string(session), func(s protocol.Session) bool { return s.State == protocol.SessionStateWaitingInput })
	if _, err := waitAs(t, cli, delegated, true); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	awaitClosed(app, string(session))

	boot := w.HoldNextBoot()
	mark := len(app.Log())
	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	boot.Await()
	if reopened := testworld.AwaitStateAfter(app, closing, func(protocol.Session) bool { return true }); sessionmonitor.PhaseAllows(sessionmonitor.WhenPromptReady, reopened.State) {
		t.Fatalf("the reopened tender shows %s before its agent booted, so attn would type its mail into a program not yet reading it", reopened.State)
	}
	boot.Release()
	relaunched := w.Launched(string(session))
	if got := relaunched.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the woken Codex took %q, want the wait note once it booted", got)
	}
	seedMail(t, cli, string(session), seed)
	awaitWaitEnded(t, app, mark, seed)
	relaunched.Reply("Reading it. <!-- attn:state=idle -->")
	nothingElsePrompted(t, app, relaunched, string(session))
}

func TestOnlyAWakeForAWaitingSeedReopensAClosedTender(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	idle := seedResumeDelegate(t, w, fakeagent.Codex, "idle")
	w.Launched(string(idle.SessionID)).Prompted()
	closePane(app, sessionPane{session: string(idle.SessionID)})
	if sent := sendAgentMessage(t, cli, "sender", idle.SeedID, "for a seed that is not waiting"); sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("mail for a closed tender whose seed is not waiting = %+v, want it queued", sent)
	}
	stillClosed(t, cli, idle, "mail for a seed that is not waiting")

	direct := seedResumeDelegate(t, w, fakeagent.Codex, "direct")
	working := w.Launched(string(direct.SessionID))
	working.Prompted()
	if _, err := waitAs(t, cli, direct, false); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	working.Reply("Waiting. <!-- attn:state=idle -->")
	app.TypeLine(string(direct.SessionID), "keep working")
	working.Prompted()
	if sent := sendAgentMessage(t, cli, "sender", string(direct.SessionID), "to the session, not the seed"); sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("a session: message to the working tender = %+v, want it queued", sent)
	}
	closePane(app, sessionPane{session: string(direct.SessionID)})
	stillClosed(t, cli, direct, "a session: message to a tender whose seed is waiting")

	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	closePane(app, sessionPane{session: string(session)})

	mark := len(app.Log())
	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	relaunched := w.Launched(string(session))
	if !relaunched.Resumed || relaunched.ConversationID != first.ConversationID {
		t.Fatalf("the wake ran %s %q, want it resuming conversation %s", relaunched.Harness, relaunched.Argv, first.ConversationID)
	}
	if got := relaunched.DeliveredPrompt(); !strings.Contains(got, waitNote) {
		t.Fatalf("the tender the user closed received %q, want the wait note", got)
	}
	seedMail(t, cli, string(session), seed)
	awaitWaitEnded(t, app, mark, seed)
	stillClosed(t, cli, idle, "mail for a seed that is not waiting")
	stillClosed(t, cli, direct, "a session: message to a tender whose seed is waiting")
}

func TestSeedMailReachesAResumedClaudeTenderThroughItsModAfterTheFirstPoll(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	waitingAndClosed(t, w, cli, delegated, first)

	boot := w.HoldNextBoot()
	mark := len(app.Log())
	sent := sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	boot.Await()
	if sent.Status != protocol.AgentMsgStatusQueued {
		t.Fatalf("mail for the reopening tender = %+v, want it queued until the mod polls", sent)
	}
	boot.Release()
	relaunched := w.Launched(string(session))
	if !relaunched.Resumed || relaunched.ConversationID != first.ConversationID {
		t.Fatalf("the wake ran %s %q, want it resuming conversation %s", relaunched.Harness, relaunched.Argv, first.ConversationID)
	}
	got := relaunched.Prompted()
	if !relaunched.ThroughMod || !strings.Contains(got, waitNote) {
		t.Fatalf("the woken Claude took %q (through the mod: %t), want the wait note through the mod", got, relaunched.ThroughMod)
	}
	seedMail(t, cli, string(session), seed)
	awaitWaitEnded(t, app, mark, seed)
	nothingElsePrompted(t, app, relaunched, string(session))
}

func TestAResumedClaudeTenderWhoseModMissesItsFirstPollGetsNoTypedMail(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	waitingAndClosed(t, w, cli, delegated, first)

	boot := w.HoldNextBoot()
	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	boot.Await()
	w.awaitTimer(claudemod.FirstPollTimer)
	beforeMiss := len(app.Log())
	w.clock.Fire(claudemod.FirstPollTimer)
	testworld.AwaitSince(app, beforeMiss, protocol.EventNotificationsUpdated, func(protocol.NotificationsUpdatedMessage) bool { return true })
	reason := "the mod in Claude Code " + fakeagent.ClaudeVersion + " never polled"
	resumeBlockedNotice(t, app, cli, seed, reason)
	if later := sendAgentMessage(t, cli, "sender", seed, "and the checks passed"); later.Status != protocol.AgentMsgStatusQueued || !strings.Contains(later.Detail, "first poll") {
		t.Fatalf("mail after the mod missed its first poll = %+v, want it queued for the mod", later)
	}

	mark := len(app.Log())
	boot.Release()
	relaunched := w.Launched(string(session))
	got := relaunched.Prompted()
	if !relaunched.ThroughMod || !strings.Contains(got, waitNote) {
		t.Fatalf("the woken Claude took %q (through the mod: %t), want the wait note through the mod once it polls", got, relaunched.ThroughMod)
	}
	seedMail(t, cli, string(session), seed)
	awaitWaitEnded(t, app, mark, seed)
	nothingElsePrompted(t, app, relaunched, string(session))
}

func TestAnAnswerTheModHoldsKeepsTheWaitOpenUntilClaudeTakesIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	run := w.Launched(session)
	run.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	workingOn(t, app, run, session, "write the essay")

	asked, err := cli.AskOpen(delegated.SessionID, seed, cacheAsk, "", w.Path("api"))
	if err != nil {
		t.Fatalf("ask about %s: %v", seed, err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	answerCacheAsk(t, app, asked.ID)
	modEvent(t, run, fakeagent.ModEventHeld, cacheAnswerText)
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait while the mod held its answer", seed)
	}

	stoppedByEsc(t, app, run, session)
	modEvent(t, run, fakeagent.ModEventRefusedStop, cacheAnswerText)
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait after Esc returned its answer unread", seed)
	}

	mark := len(app.Log())
	workingOn(t, app, run, session, "carry on")
	modEvent(t, run, fakeagent.ModEventHeld, cacheAnswerText)
	submittedAtTurnEnd(t, run, cacheAnswerText, true)
	awaitWaitEnded(t, app, mark, seed)
}

func TestAnAnswerThatResumesAClaudeTenderReachesItAsTheUserAfterTheResumeNote(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	first := w.Launched(session)
	first.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	asked, err := cli.AskOpen(delegated.SessionID, seed, cacheAsk, "", w.Path("api"))
	if err != nil {
		t.Fatalf("ask about %s: %v", seed, err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	closeSession(t, cli, session, "The user told me to close.")
	stillClosed(t, cli, delegated, "closing after wait --stay")

	mark := len(app.Log())
	answerCacheAsk(t, app, asked.ID)
	woken := w.Launched(session)
	if !woken.Resumed || woken.ConversationID != first.ConversationID {
		t.Fatalf("the answer ran %s %q, want it resuming conversation %s", woken.Harness, woken.Argv, first.ConversationID)
	}
	if got := woken.Prompted(); !strings.Contains(got, waitNote) || strings.Contains(got, cacheAnswerText) || !woken.ThroughMod || woken.AsUser {
		t.Fatalf("the woken Claude first took %q (through the mod: %t, as the user: %t), want the wait note alone in attn's voice", got, woken.ThroughMod, woken.AsUser)
	}
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait before its tender took the answer", seed)
	}
	modEvent(t, woken, fakeagent.ModEventHeld, cacheAnswerText)
	woken.Reply("Reading my mail. <!-- attn:state=waiting_input -->")
	if got := woken.Prompted(); !strings.Contains(got, cacheAnswerText) || strings.Contains(got, waitNote) || !woken.ThroughMod || !woken.AsUser {
		t.Fatalf("at the turn's end Claude took %q (through the mod: %t, as the user: %t), want the answer alone as the user", got, woken.ThroughMod, woken.AsUser)
	}
	awaitWaitEnded(t, app, mark, seed)
	nothingElsePrompted(t, app, woken, session)
}

func TestAnAnswerReturnedBeforeItsPlacementAnswersKeepsTheWaitOpen(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	run := w.Launched(session)
	run.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	workingOn(t, app, run, session, "write the essay")

	asked, err := cli.AskOpen(delegated.SessionID, seed, cacheAsk, "", w.Path("api"))
	if err != nil {
		t.Fatalf("ask about %s: %v", seed, err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	answering := w.PauseAt(pausepoint.RingPlacementAnswering)
	answerCacheAsk(t, app, asked.ID)
	answering.Await()
	modEvent(t, run, fakeagent.ModEventHeld, cacheAnswerText)
	stoppedByEsc(t, app, run, session)
	answering.Release()
	modEvent(t, run, fakeagent.ModEventRefusedStop, cacheAnswerText)
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait though the mod returned its answer before the placement answered", seed)
	}

	mark := len(app.Log())
	workingOn(t, app, run, session, "carry on")
	modEvent(t, run, fakeagent.ModEventHeld, cacheAnswerText)
	submittedAtTurnEnd(t, run, cacheAnswerText, true)
	awaitWaitEnded(t, app, mark, seed)
}

func TestAClaudeTenderWhoseModIsGoneWaitsAndItsResumeLoadsTheMod(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	run := w.Launched(string(delegated.SessionID))
	run.Prompted()
	typedClaude(w, run)

	set, err := waitAs(t, cli, delegated, true)
	if err != nil {
		t.Fatalf("seed wait from a Claude session whose mod is gone: %v", err)
	}
	if set.Close == nil || protocol.Deref(set.Close.PendingCompact) {
		t.Fatalf("seed wait from a Claude session that cannot compact = %+v, want it closed without a compact", set.Close)
	}
	stillClosed(t, cli, delegated, "seed wait without a compact")
	mark := len(app.Log())
	sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
	relaunched := w.Launched(string(delegated.SessionID))
	if got := relaunched.Prompted(); !relaunched.ThroughMod || !strings.Contains(got, waitNote) {
		t.Fatalf("the resumed Claude took %q (through the mod: %t), want the wait note through the mod", got, relaunched.ThroughMod)
	}
	seedMail(t, cli, string(delegated.SessionID), delegated.SeedID)
	awaitWaitEnded(t, app, mark, delegated.SeedID)
}

func TestAClosingWaitIsRefusedUntilTheTenderHasReadItsWakingMail(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := delegated.SessionID, delegated.SeedID
	tender := w.Launched(string(session))
	tender.Prompted()
	sendAgentMessage(t, cli, "sender", seed, "read me before you close")

	_, err := waitAs(t, cli, delegated, true)
	if err == nil || !strings.Contains(err.Error(), "attn agent inbox") {
		t.Fatalf("seed wait with unread seed mail = %v, want a refusal naming attn agent inbox", err)
	}
	if shown := lifeShow(t, cli, seed); waitOpen(shown.Seed) {
		t.Fatalf("the refused wait left %+v on the seed", shown.Seed.Wait)
	}
	if open := showSession(t, cli, string(session)); protocol.Deref(open.ClosedAt) != "" {
		t.Fatalf("the refused wait closed %s", session)
	}

	if mail := seedMail(t, cli, string(session), seed); len(mail) != 1 || mail[0].Content != "read me before you close" {
		t.Fatalf("the tender's seed mailbox holds %+v, want the message", mail)
	}
	set, err := waitAs(t, cli, delegated, true)
	if err != nil || set.Seed.Wait == nil {
		t.Fatalf("seed wait after reading = %+v, %v, want the seed waiting", set, err)
	}
	endsTurnAndCloses(t, w, set, tender)
}

func TestATenderWithAnOpenAskStaysOpenUnlessItWaitsWithStayAndClosesItself(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session, seed := string(delegated.SessionID), delegated.SeedID
	w.Launched(session).Prompted()
	asked, err := cli.AskOpen(delegated.SessionID, "", cacheAsk, "", w.Path("api"))
	if err != nil {
		t.Fatalf("ask about %s: %v", seed, err)
	}

	_, err = waitAs(t, cli, delegated, true)
	for _, want := range []string{asked.ID, asked.Subject, "end your turn", "attn seed wait " + seed + " -m", "--stay", "attn agent close --self"} {
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Fatalf("a closing wait with an open ask = %v, want a refusal naming %q", err, want)
		}
	}
	if shown := lifeShow(t, cli, seed); waitOpen(shown.Seed) {
		t.Fatalf("the refused wait left %+v on the seed", shown.Seed.Wait)
	}
	if open := showSession(t, cli, session); protocol.Deref(open.ClosedAt) != "" {
		t.Fatalf("the refused wait closed %s", session)
	}

	set, err := waitAs(t, cli, delegated, false)
	if err != nil || set.Close != nil || set.Seed.Wait == nil {
		t.Fatalf("wait --stay with an open ask = %+v, %v; want the seed waiting and the session open", set, err)
	}
	if open := showSession(t, cli, session); protocol.Deref(open.ClosedAt) != "" {
		t.Fatalf("wait --stay closed %s", session)
	}
	closeSession(t, cli, session, "The user told me to close.")
	stillClosed(t, cli, delegated, "closing after wait --stay")
	if shown := lifeShow(t, cli, seed); !waitOpen(shown.Seed) {
		t.Fatalf("%s ended its wait when its tender closed itself", seed)
	}

	unasked := seedResumeDelegate(t, w, fakeagent.Codex, "web")
	waitingAndClosed(t, w, cli, unasked, w.Launched(string(unasked.SessionID)))
}

func TestAClosingWaitRefusesWhileTheSessionHoldsAnOpenAskAboutAnotherSeedOrNoSeed(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	refusedAndOpen := func(session, seed string, asked *protocol.Ask, about string) {
		t.Helper()
		_, err := cli.WithGardenProfile("", protocol.SessionID(session)).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest})
		for _, want := range []string{asked.ID, asked.Subject, about, "end your turn", "attn seed wait " + seed + " -m", "--stay", "attn agent close --self"} {
			if err == nil || !strings.Contains(err.Error(), want) {
				t.Fatalf("a closing wait on %s while %s holds %s = %v, want a refusal naming %q", seed, session, asked.ID, err, want)
			}
		}
		if shown := lifeShow(t, cli, seed); waitOpen(shown.Seed) {
			t.Fatalf("the refused wait left %+v on %s", shown.Seed.Wait, seed)
		}
		if open := showSession(t, cli, session); protocol.Deref(open.ClosedAt) != "" {
			t.Fatalf("the refused wait closed %s", session)
		}
	}

	delegated := seedResumeDelegate(t, w, fakeagent.Claude, "api")
	delegate := string(delegated.SessionID)
	w.Launched(delegate).Prompted()
	aboutStake, err := cli.AskOpen(delegated.SessionID, "", cacheAsk, "", w.Path("api"))
	if err != nil || protocol.Deref(aboutStake.SeedID) != delegated.SeedID {
		t.Fatalf("the delegate asks about its stake = %+v, %v", aboutStake, err)
	}
	other := plantSeedAs(t, cli, delegate, "Tune the queue")
	moveDelegationSeed(t, cli, delegate, other, "tend", "")
	refusedAndOpen(delegate, other, aboutStake, "about "+delegated.SeedID)

	solo := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(solo)
	seedless, err := cli.AskOpen(protocol.SessionID(solo), "", cacheAsk, "", w.Path("shop"))
	if err != nil || seedless.SeedID != nil {
		t.Fatalf("a session with no stake asks %+v (%v), want an ask about no seed", seedless, err)
	}
	tended := plantSeedAs(t, cli, solo, "Pick the cache store")
	moveDelegationSeed(t, cli, solo, tended, "tend", "")
	refusedAndOpen(solo, tended, seedless, "open ask(s) to the user")
}

func resumeBlockedNotice(t *testing.T, app *testworld.Peer, cli *client.Client, seed, reason string) {
	t.Helper()
	notes := lifeShow(t, cli, seed).Notes
	if !slices.ContainsFunc(notes, func(n protocol.SeedNote) bool { return strings.Contains(n.Body, reason) }) {
		t.Errorf("the notes of %s are %+v, want one naming %q", seed, notes, reason)
	}
	listed := listNotifications(app).Notifications
	opens := slices.IndexFunc(listed, func(n protocol.Notification) bool {
		return n.Severity == protocol.NotificationSeverityCritical && strings.Contains(n.Body, reason) &&
			slices.ContainsFunc(n.Actions, func(a protocol.NotificationAction) bool { return a.Kind == "open_seed" && a.TargetID == seed })
	})
	if opens < 0 {
		t.Errorf("the notifications are %+v, want a critical one naming %q that opens %s", listed, reason, seed)
	}
}

func TestTheFortyNinthTenderResumeInADayIsRefusedLoudlyAndTheMailWaitsForTheWindow(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		writeCrewCharter(t, w, "trellis")
		w.restart()
		app, cli := w.App(), w.Client()
		giveImportedMemberAHarness(t, cli, "trellis")
		setSetting(t, app, "crew.heartbeat_enabled", "false")
		setSetting(t, app, "crew.away_close_enabled", "false")
		registerSessions(t, w, cli, "sender")
		seed := plantSeedAs(t, cli, "sender", "review the build")
		if _, err := cli.SeedTransition("", seed, "tend", "", false, client.SeedTransitionOptions{Assignee: "trellis"}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		first := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		w.bootBubbleClaude(t, string(first)).reply("Ready. <!-- attn:state=idle -->")
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}

		for wake := 1; wake <= 48; wake++ {
			sent := sendAgentMessage(t, cli, "sender", seed, fmt.Sprintf("update %d", wake))
			if sent.TargetSessionID == "" {
				t.Fatalf("wake %d of 48 = %+v, want the tender woken", wake, sent)
			}
			day := w.bootBubbleClaude(t, string(sent.TargetSessionID))
			day.reply("Ready. <!-- attn:state=idle -->")
			readInbox(t, cli, day.id, 0)
			if _, err := cli.CrewHandoff(sent.TargetSessionID, "Sleep until seed mail", false); err != nil {
				t.Fatal(err)
			}
			w.advance(5 * time.Minute)
		}

		refused := sendAgentMessage(t, cli, "sender", seed, "update 49")
		if refused.TargetSessionID != "" || !strings.Contains(refused.Detail, "tender_resume_tripwire") {
			t.Fatalf("the 49th wake within a day = %+v, want it refused by the tripwire", refused)
		}
		resumeBlockedNotice(t, app, cli, seed, "tender_resume_tripwire")
		if bound := crewRosterMember(t, cli, "trellis").BindingSession; bound != nil {
			t.Fatalf("the tripwire still woke %s", *bound)
		}

		w.advance(24*time.Hour - 48*5*time.Minute - time.Second)
		if bound := crewRosterMember(t, cli, "trellis").BindingSession; bound != nil {
			t.Fatalf("the mail woke %s a second before the window reopened", *bound)
		}
		w.advance(time.Second)
		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" {
			t.Fatal("the mail never woke the tender after the window reopened")
		}
		w.bootBubbleClaude(t, string(day)).reply("Ready. <!-- attn:state=idle -->")
		if mail := seedMail(t, cli, string(day), seed); len(mail) != 1 || mail[0].Content != "update 49" {
			t.Fatalf("after the window reopened the tender holds %+v, want update 49", mail)
		}
	})
}

func TestAWakeResumesAWaitingCrewMemberWithItsNote(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, seed, first := waitingCrewMember(t, w)
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}

		sent := sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
		if sent.TargetSessionID == "" || sent.TargetSessionID == first {
			t.Fatalf("seed send = %+v, want the member woken in a new day", sent)
		}
		day := w.bootBubbleClaude(t, string(sent.TargetSessionID))
		day.reply("Ready. <!-- attn:state=idle -->")
		if day.promptsContaining(waitNote) != 1 || day.promptsContaining(seed) == 0 {
			t.Fatalf("the woken member took %q, want the wait note of %s once", day.prompts(), seed)
		}
		if mail := seedMail(t, cli, day.id, seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
			t.Fatalf("the woken member's seed mailbox holds %+v, want the message", mail)
		}
		if wait := lifeShow(t, cli, seed).Seed.Wait; wait == nil || wait.Ended == nil {
			t.Errorf("after the woken member read its mail %s still shows wait %+v", seed, wait)
		}
	})
}

func crewMemberTending(t *testing.T, w *world) (*client.Client, string, protocol.SessionID) {
	t.Helper()
	writeCrewCharter(t, w, "trellis")
	w.restart()
	app, cli := w.App(), w.Client()
	giveImportedMemberAHarness(t, cli, "trellis")
	setSetting(t, app, "crew.heartbeat_enabled", "false")
	setSetting(t, app, "crew.away_close_enabled", "false")
	registerSessions(t, w, cli, "sender")
	seed := plantSeedAs(t, cli, "sender", "review the build")
	if _, err := cli.SeedTransition("", seed, "tend", "", false, client.SeedTransitionOptions{Assignee: "trellis"}); err != nil {
		t.Fatal(err)
	}
	synctest.Wait()
	first := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
	w.bootBubbleClaude(t, string(first)).reply("Ready. <!-- attn:state=idle -->")
	readInbox(t, cli, string(first), 0)
	return cli, seed, first
}

func memberWaits(t *testing.T, cli *client.Client, seed string, member protocol.SessionID) {
	t.Helper()
	set, err := cli.WithGardenProfile("", member).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest})
	if err != nil {
		t.Fatalf("the member puts %s waiting: %v", seed, err)
	}
	if set.Close != nil {
		t.Fatalf("seed wait as a crew member = %+v, want its session left open for its handoff", set)
	}
}

func waitingCrewMember(t *testing.T, w *world) (*client.Client, string, protocol.SessionID) {
	t.Helper()
	cli, seed, first := crewMemberTending(t, w)
	memberWaits(t, cli, seed, first)
	return cli, seed, first
}

func TestNewsAboutACrewMembersWaitingSeedWakesItOnceWithItsNote(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, seed, first := waitingCrewMember(t, w)
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()

		gardenNudgeNote(t, cli, "sender", seed, "Build is red on main", true)
		w.advance(time.Minute)
		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" || day == first {
			t.Fatalf("after news about %s the member is bound to %q, want a new day (first was %s)", seed, day, first)
		}
		woken := w.bootBubbleClaude(t, string(day))
		woken.reply("Ready. <!-- attn:state=idle -->")
		if woken.promptsContaining(waitNote) != 1 {
			t.Fatalf("the woken member took %q, want the wait note of %s once", woken.prompts(), seed)
		}
		if read := inboxContents(seedMail(t, cli, string(day), seed)); !strings.Contains(read, seed+" moved: note.added") {
			t.Fatalf("the woken member's seed mailbox holds %q, want the note on %s", read, seed)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseNews, true)

		if _, err := cli.CrewHandoff(day, "Done for now", false); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		deadline, err := time.ParseDuration(deadlineBeyondEveryResumeTest)
		if err != nil {
			t.Fatal(err)
		}
		w.advance(deadline + 2*time.Minute)
		if later := crewRosterMember(t, cli, "trellis").BindingSession; later != nil {
			t.Fatalf("the deadline of a wait that news ended started the member again in %s", *later)
		}
	})
}

func TestAGrandchildsHarvestLeavesAWaitingCrewMemberAsleepUntilNewsAboutAChildWakesIt(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, plot, first := crewMemberTending(t, w)
		child, err := cli.SeedPlant("sender", "Re-verify the fix", "", plot, "")
		if err != nil {
			t.Fatal(err)
		}
		grandchild, err := cli.SeedPlant("sender", "Check the second target", "", child.ID, "")
		if err != nil {
			t.Fatal(err)
		}
		if _, err := cli.SeedPlant("sender", "Check the third target", "", child.ID, ""); err != nil {
			t.Fatal(err)
		}
		w.advance(0)
		readInbox(t, cli, string(first), 0)
		memberWaits(t, cli, plot, first)
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()

		lifeMove(t, cli, "sender", grandchild.ID, "tend", "", "")
		lifeMove(t, cli, "sender", grandchild.ID, "harvest", "Holds", "")
		w.advance(time.Minute)
		if bound := crewRosterMember(t, cli, "trellis").BindingSession; bound != nil {
			t.Fatalf("a grandchild's harvest started the waiting member in %s", *bound)
		}
		if !waitOpen(lifeShow(t, cli, plot).Seed) {
			t.Fatalf("a grandchild's harvest ended the wait of %s", plot)
		}

		gardenNudgeNote(t, cli, "sender", child.ID, "Started the re-verification", true)
		w.advance(time.Minute)
		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" || day == first {
			t.Fatalf("after news about the child %s the member is bound to %q, want a new day (first was %s)", child.ID, day, first)
		}
		woken := w.bootBubbleClaude(t, string(day))
		woken.reply("Ready. <!-- attn:state=idle -->")
		if woken.promptsContaining(waitNote) != 1 {
			t.Fatalf("the woken member took %q, want the wait note of %s once", woken.prompts(), plot)
		}
		read := inboxContents(seedMail(t, cli, string(day), plot))
		for _, news := range []string{grandchild.ID + " moved: harvested", child.ID + " moved: note.added"} {
			if !strings.Contains(read, news) {
				t.Errorf("the woken member read %q, want %q", read, news)
			}
		}
		endedBy(t, cli, plot, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestUnderTenderResumeOffAWakeStillStartsAWaitingCrewMember(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, seed, first := waitingCrewMember(t, w)
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()

		setSetting(t, w.App(), "garden.tender_resume", "off")
		gardenNudgeNote(t, cli, "sender", seed, "Build is red on main", true)
		w.advance(time.Minute)
		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" || day == first {
			t.Fatalf("after news about %s under off the member is bound to %q, want a new day (first was %s)", seed, day, first)
		}
		woken := w.bootBubbleClaude(t, string(day))
		woken.reply("Ready. <!-- attn:state=idle -->")
		if woken.promptsContaining(waitNote) != 1 {
			t.Fatalf("the member started under off took %q, want the wait note of %s once", woken.prompts(), seed)
		}
		if read := inboxContents(seedMail(t, cli, string(day), seed)); !strings.Contains(read, seed+" moved: note.added") {
			t.Fatalf("the member started under off read %q, want the note on %s", read, seed)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseNews, true)
	})
}

func TestAnAnswerThatWakesAWaitingClaudeCrewMemberWaitsForItsStartupPromptAndMod(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	setSetting(t, app, "asks_enabled", "true")
	setSetting(t, app, "crew.heartbeat_enabled", "false")
	setSetting(t, app, "crew.away_close_enabled", "false")

	writeCrewCharter(t, w, "trellis")
	w.restart()
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	giveImportedMemberAHarness(t, cli, "trellis")

	firstDay := startCrew(t, cli, "trellis", "")
	firstRun := w.Launched(string(firstDay.SessionID))
	firstRun.Prompted()
	w.awaitTimer(claudemod.PollHoldTimer)
	firstRun.Reply("Ready. <!-- attn:state=idle -->")

	seed := plantSeedAs(t, cli, string(firstDay.SessionID), "Pick the cache store")
	lifeMove(t, cli, string(firstDay.SessionID), seed, "tend", "", "")
	asked, err := cli.AskOpen(firstDay.SessionID, seed, cacheAsk, "", w.Path("trellis"))
	if err != nil {
		t.Fatalf("ask about %s: %v", seed, err)
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool { return len(m.Asks) == 1 })
	if _, err := cli.WithGardenProfile("", firstDay.SessionID).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest, Stay: true}); err != nil {
		t.Fatalf("member seed wait: %v", err)
	}
	crewHandoff(t, cli, string(firstDay.SessionID), "Wait for the user's answer", false)

	boot := w.HoldNextBoot()
	mark := len(app.Log())
	answerCacheAsk(t, app, asked.ID)
	boot.Await()
	secondDay := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
	if secondDay == "" || secondDay == firstDay.SessionID {
		t.Fatalf("after the answer Trellis is bound to %q, want a new session (first was %s)", secondDay, firstDay.SessionID)
	}
	boot.Release()

	woken := w.Launched(string(secondDay))
	startup := woken.Prompted()
	if strings.Contains(startup, waitNote) || strings.Contains(startup, cacheAnswerText) {
		t.Fatalf("first prompt to freshly started member was %q, want its startup prompt before tender resume or ask answer", startup)
	}
	w.awaitTimer(claudemod.PollHoldTimer)
	woken.Reply("Charter loaded. <!-- attn:state=idle -->")

	resumePrompt := woken.Prompted()
	if !woken.ThroughMod || !strings.Contains(resumePrompt, waitNote) {
		t.Fatalf("second prompt to woken member was %q (through mod: %t), want the wait note through the mod after startup finished", resumePrompt, woken.ThroughMod)
	}
	woken.Reply("Checking the answer. <!-- attn:state=idle -->")

	answerPrompt := woken.Prompted()
	if !woken.ThroughMod || !woken.AsUser || !strings.Contains(answerPrompt, cacheAnswerText) {
		t.Fatalf("third prompt to woken member was %q (through mod: %t, as user: %t), want the ask answer after the wait note", answerPrompt, woken.ThroughMod, woken.AsUser)
	}
	awaitWaitEnded(t, app, mark, seed)
}

func TestACrewMemberStillOpenAfterItsWaitHearsNewsButNotItsOwnMoves(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, seed, first := waitingCrewMember(t, w)
		gardenNudgeNote(t, cli, string(first), seed, "Reran the build", true)
		w.advance(0)
		gardenNudgeInboxIsEmpty(t, cli, string(first), "after its own note on its waiting seed")
		if shown := lifeShow(t, cli, seed).Seed; !waitOpen(shown) {
			t.Fatalf("the member's own note ended the wait of %s: %+v", seed, shown.Wait)
		}

		gardenNudgeNote(t, cli, "sender", seed, "Build is red on main", true)
		w.advance(0)
		if read := inboxContents(readInbox(t, cli, string(first), 0).Items); !strings.Contains(read, seed+" moved: note.added") {
			t.Fatalf("the member read %q, want the news about %s", read, seed)
		}
		endedBy(t, cli, seed, protocol.SeedWaitEndCauseNews, true)
		if bound := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession); bound != first {
			t.Fatalf("news for a member whose session is open moved it to %q, want it still in %s", bound, first)
		}
	})
}

func TestNewsACrewMemberLeftUnreadBeforeItsWaitStillReachesItAfterItsHandoff(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		cli, seed, first := crewMemberTending(t, w)
		gardenNudgeNote(t, cli, "sender", seed, "Build is red on main", true)
		w.advance(0)
		memberWaits(t, cli, seed, first)
		if _, err := cli.CrewHandoff(first, "Sleep until seed mail", false); err != nil {
			t.Fatal(err)
		}
		w.advance(time.Minute)

		day := protocol.Deref(crewRosterMember(t, cli, "trellis").BindingSession)
		if day == "" || day == first {
			t.Fatalf("after handing off with unread news about %s the member is bound to %q, want a new day for the news", seed, day)
		}
		w.bootBubbleClaude(t, string(day)).reply("Ready. <!-- attn:state=idle -->")
		if read := inboxContents(readInbox(t, cli, string(day), 0).Items); !strings.Contains(read, seed+" moved: note.added") {
			t.Fatalf("the member's new day read %q, want the news it left unread about %s", read, seed)
		}
	})
}

func TestATenderResumeRefusedForARemovedWorktreeNotesAndNotifiesTheReason(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	tender := w.Launched(string(delegated.SessionID))
	tender.Prompted()
	waitingAndClosed(t, w, cli, delegated, tender)
	if err := os.RemoveAll(delegated.Directory); err != nil {
		t.Fatal(err)
	}

	reason := "the original directory no longer exists"
	mark := len(app.Log())
	if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved"); !strings.Contains(sent.Detail, reason) {
		t.Fatalf("mail for a tender whose worktree is gone = %+v, want it queued naming %q", sent, reason)
	}
	stillClosed(t, cli, delegated, "mail for a removed worktree")
	resumeBlockedNotice(t, app, cli, delegated.SeedID, reason)
	testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return slices.ContainsFunc(m.Seeds, func(s protocol.Seed) bool {
			return s.ID == delegated.SeedID && s.Wait != nil && strings.Contains(protocol.Deref(s.Wait.ResumeBlocked), reason)
		})
	})
	if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || !strings.Contains(protocol.Deref(wait.ResumeBlocked), reason) {
		t.Errorf("the seed's wait is %+v, want resume_blocked naming %q", wait, reason)
	}
}

func TestAClosedTenderHoldsOnlyItsWaitingSeed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "sender")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	tenderRun := w.Launched(string(delegated.SessionID))
	tenderRun.Prompted()
	seed, tender := delegated.SeedID, string(delegated.SessionID)
	planted, err := cli.SeedPlant(delegated.SessionID, "Follow-up the tender also tends", "", "", "")
	if err != nil {
		t.Fatalf("the tender plants a second seed: %v", err)
	}
	other := planted.ID
	lifeMove(t, cli, tender, other, "tend", "", "")
	waitingAndClosed(t, w, cli, delegated, tenderRun)

	ready, err := cli.SeedReady("sender", "", true)
	if err != nil {
		t.Fatalf("seed ready: %v", err)
	}
	listed := map[string]bool{}
	for _, row := range slices.Concat(ready.Seeds, ready.Plots) {
		listed[row.ID] = true
	}
	if listed[seed] {
		t.Fatalf("seed ready lists %s while it is waiting for its closed tender", seed)
	}
	if !listed[other] {
		t.Fatalf("seed ready leaves out %s, which its closed tender tends without wait", other)
	}
	if tended := lifeMove(t, cli, "sender", other, "tend", "", ""); tended.Tender == nil || !strings.Contains(string(tended.Tender.Ref), "sender") {
		t.Fatalf("after sender tends %s without --force it is tended by %+v, want sender", other, tended.Tender)
	}
	if _, err := cli.SeedTransition("sender", seed, "tend", "", false, client.SeedTransitionOptions{}); err == nil || !strings.Contains(err.Error(), tender) {
		t.Fatalf("an unrelated session tending %s got %v, want a refusal naming its tender %s", seed, err, tender)
	}
	if _, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), "sender").
		SeedWait(seed, client.SeedWaitOptions{Clear: true}); err == nil {
		t.Fatalf("an unrelated session cleared the wait of %s", seed)
	}
	if wait := lifeShow(t, cli, seed).Seed.Wait; wait == nil {
		t.Fatalf("the refused moves ended the wait of %s", seed)
	}

	if _, err := cli.SeedTransition("sender", seed, "tend", "", true, client.SeedTransitionOptions{}); err != nil {
		t.Fatalf("an unrelated session tending %s with --force: %v", seed, err)
	}
	shown := lifeShow(t, cli, seed).Seed
	if waitOpen(shown) {
		t.Errorf("after a forced takeover %s still shows wait %+v", seed, shown.Wait)
	}
	if shown.Tender == nil || !strings.Contains(string(shown.Tender.Ref), "sender") {
		t.Errorf("after a forced takeover %s is tended by %+v, want sender", seed, shown.Tender)
	}
}

func TestTheSessionAboveAClosedWaitingTenderMovesItsSeedWithoutForce(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	cli := w.Client()
	registerSessions(t, w, cli, "parent")
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	request := brief(cwd, "Investigate the tracked task.")
	request.Agent = protocol.Ptr(string(fakeagent.Codex))
	request.SourceSessionID = protocol.Ptr(protocol.SessionID("parent"))
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("parent delegates: %v", err)
	}
	tender := w.Launched(string(delegated.SessionID))
	tender.Prompted()
	waitingAndClosed(t, w, cli, delegated, tender)

	parked := lifeMove(t, cli, "parent", delegated.SeedID, "park", "", "")
	if parked.Status != garden.StatusParked {
		t.Fatalf("the parent parked %s into %q", delegated.SeedID, parked.Status)
	}
}

func waitPullRequests(m protocol.GardenSeedsChangedMessage, seed string, want func([]protocol.SeedWatchedPullRequest) bool) bool {
	for _, s := range m.Seeds {
		if s.ID == seed && s.Wait != nil && want(s.Wait.PullRequests) {
			return true
		}
	}
	return false
}

func TestWaitingSeedsListWithTheirPullRequestWatchesAndTheGardenFollowsTheWatch(t *testing.T) {
	gh := serveWatchedPullRequest(t, watchedPullRequestGitHub{state: "OPEN", mergeStateStatus: "BLOCKED"})
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "garden.tender_resume", "off")
		watcher := w.Spawn(app, fakeagent.Codex, w.Path("watcher"))
		tender := w.Spawn(app, fakeagent.Codex, w.Path("tender"))
		waiting := plantSeedAs(t, cli, tender, "Merge the readiness check once approved")
		moveDelegationSeed(t, cli, tender, waiting, "tend", "")
		growing := plantSeedAs(t, cli, watcher, "Ship the readiness check")
		moveDelegationSeed(t, cli, watcher, growing, "tend", "")
		asTender := cli.WithGardenProfile("", protocol.SessionID(tender))
		if _, err := asTender.SeedWait(waiting, client.SeedWaitOptions{Note: waitNote, In: "20m", Stay: true}); err != nil {
			t.Fatalf("seed wait %s: %v", waiting, err)
		}
		watchPullRequestAs(t, cli, watcher, growing, protocol.PullRequestWatchModeGreen, "")
		readiness := func() string { return protocol.Deref(onlySeedPullRequest(t, cli, watcher, waiting).ReadinessState) }

		mark := len(app.Log())
		watchPullRequestAs(t, cli, watcher, waiting, protocol.PullRequestWatchModeGreen, "")
		testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return waitPullRequests(m, waiting, func(prs []protocol.SeedWatchedPullRequest) bool {
				return len(prs) == 1 && prs[0].URL == watchedPullRequestURL
			})
		})
		w.advance(time.Second)
		if got := readiness(); got != "blocked" {
			t.Fatalf("the watch of %s reads %q, want the pull request blocked", waiting, got)
		}

		mark = len(app.Log())
		gh.set(func(gh *watchedPullRequestGitHub) { gh.mergeStateStatus = "CLEAN" })
		w.advance(protocol.HeatHotInterval)
		if got := readiness(); got != "ready" {
			t.Fatalf("the watch of %s reads %q after the pull request cleared, want it ready", waiting, got)
		}
		testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return waitPullRequests(m, waiting, func(prs []protocol.SeedWatchedPullRequest) bool {
				return len(prs) == 1 && prs[0].ReadinessState == "ready"
			})
		})

		listed, err := cli.SeedListWaiting(protocol.SessionID(watcher))
		if err != nil {
			t.Fatalf("seed ls --waiting: %v", err)
		}
		if len(listed.Seeds) != 1 || listed.Total != 1 || listed.Seeds[0].ID != waiting {
			t.Fatalf("seed ls --waiting = %+v, want only %s and not %s, whose pull request watch does not put it waiting", listed.Seeds, waiting, growing)
		}
		row := listed.Seeds[0]
		if row.Wait == nil || row.Wait.Note != waitNote {
			t.Fatalf("the wait row of %s = %+v, want its note", row.ID, row.Wait)
		}
		if prs := row.Wait.PullRequests; len(prs) != 1 || prs[0].PRID == "" || prs[0].URL != watchedPullRequestURL || prs[0].State != "open" || prs[0].ReadinessState != "ready" {
			t.Fatalf("the wait row of %s watches %+v, want the open pull request read ready", row.ID, prs)
		}
		if deadline, err := time.Parse(time.RFC3339, row.Wait.Deadline); err != nil || !deadline.After(time.Now()) {
			t.Fatalf("the wait row of %s has deadline %q, want its deadline 20 minutes after it was set", row.ID, row.Wait.Deadline)
		}

		mark = len(app.Log())
		if err := cli.UnwatchSessionPullRequest(protocol.SessionID(watcher), waiting, watchedPullRequestURL); err != nil {
			t.Fatalf("unwatch the pull request for %s: %v", waiting, err)
		}
		testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
			return waitPullRequests(m, waiting, func(prs []protocol.SeedWatchedPullRequest) bool { return len(prs) == 0 })
		})

		synctest.Wait()
		mark = len(app.Log())
		gh.set(func(gh *watchedPullRequestGitHub) { gh.mergeStateStatus = "BLOCKED" })
		w.advance(protocol.HeatHotInterval)
		if got := protocol.Deref(onlySeedPullRequest(t, cli, watcher, growing).ReadinessState); got != "blocked" {
			t.Fatalf("the watch of %s reads %q after the pull request was blocked again, want it blocked", growing, got)
		}
		synctest.Wait()
		if pushes := gardenPushesSince(app, mark); pushes != 0 {
			t.Fatalf("a pull request watched only by %s, which is not waiting, pushed the Garden %d times while %s is waiting", growing, pushes, waiting)
		}
	})
}

func gardenPushesSince(app *testworld.Peer, mark int) int {
	pushes := 0
	for _, raw := range app.Log()[mark:] {
		var event protocol.WebSocketEvent
		if json.Unmarshal(raw, &event) == nil && event.Event == protocol.EventGardenSeedsChanged {
			pushes++
		}
	}
	return pushes
}

type resumeStorage struct {
	stalled   atomic.Bool
	available atomic.Bool
	stall     chan struct{}
}

func serveResumeStorage(t *testing.T, driver *driverPeer) *resumeStorage {
	t.Helper()
	storage := &resumeStorage{stall: make(chan struct{}, 1)}
	storage.available.Store(true)
	done := make(chan struct{})
	t.Cleanup(func() { close(done) })
	go func() {
		for {
			select {
			case <-done:
				return
			case request := <-driver.requests:
				if storage.stalled.Load() {
					storage.stall <- struct{}{}
					continue
				}
				var check resumeInspection
				if err := json.Unmarshal(request.Params, &check); err != nil {
					t.Error(err)
					return
				}
				available := storage.available.Load()
				answerResumeInspection(driver, request.ID, check, func(string, string) bool { return available }, "the plugin's storage lost it")
			}
		}
	}()
	return storage
}

func noResumeBlocked(t *testing.T, app *testworld.Peer, cli *client.Client, seed string) {
	t.Helper()
	if wait := lifeShow(t, cli, seed).Seed.Wait; wait == nil || protocol.Deref(wait.ResumeBlocked) != "" {
		t.Fatalf("the wait of %s is %+v, want it waiting with no blocked wake", seed, wait)
	}
	if slices.ContainsFunc(listNotifications(app).Notifications, func(n protocol.Notification) bool { return n.Severity == protocol.NotificationSeverityCritical }) {
		t.Fatal("a failure that can fix itself raised a critical notification")
	}
}

func retriedResumeDeliversTheOriginalMail(t *testing.T, w *world, driver *driverPeer, delegated *protocol.DelegateResult, retried driverLaunch) {
	t.Helper()
	session, seed := string(delegated.SessionID), delegated.SeedID
	if retried.Method != "driver.resume" || retried.ResumeSessionID != "saved-conversation" {
		t.Fatalf("the retry was %+v, want it resuming saved-conversation", retried)
	}
	if err := driver.state(retried, 1, "waiting_input"); err != nil {
		t.Fatal(err)
	}
	synctest.Wait()
	if typed := strings.Join(w.terminal(session).Submitted(), "\n"); !strings.Contains(typed, waitNote) {
		t.Fatalf("the woken tender received %q, want the wait note", typed)
	}
	if mail := seedMail(t, w.Client(), session, seed); len(mail) != 1 || mail[0].Content != "the pull request is approved" {
		t.Fatalf("the woken tender reads %+v, want the original mail", mail)
	}
}

func TestATenderResumeThatFailsToLaunchRetriesAndDeliversTheOriginalMail(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true})
		waitingAndClosed(t, w, cli, delegated, nil)

		w.terms.RefuseNextSpawn(errors.New("PTY temporarily unavailable"))
		sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
		if !strings.Contains(sent.Detail, "PTY temporarily unavailable") {
			t.Fatalf("mail during the outage = %+v, want it queued naming the outage", sent)
		}
		driver.launched()
		synctest.Wait()
		stillClosed(t, cli, delegated, "a failed launch")
		noResumeBlocked(t, app, cli, delegated.SeedID)

		w.advance(5 * time.Minute)
		retriedResumeDeliversTheOriginalMail(t, w, driver, delegated, driver.launched())
	})
}

func TestATenderResumeWhoseInspectionFailsRetriesAndDeliversTheOriginalMail(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "resume_availability": true, "initial_prompt": true, "state_reporting": true})
		storage := serveResumeStorage(t, driver)
		waitingAndClosed(t, w, cli, delegated, nil)

		storage.stalled.Store(true)
		sending := make(chan *protocol.AgentMsgResult, 1)
		go func() {
			sending <- sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
		}()
		<-storage.stall
		w.advance(10 * time.Second)
		if sent := <-sending; !strings.Contains(sent.Detail, "resume_availability_timeout") {
			t.Fatalf("mail during the outage = %+v, want it queued naming the timeout", sent)
		}
		storage.stalled.Store(false)
		synctest.Wait()
		stillClosed(t, cli, delegated, "a failed inspection")
		noResumeBlocked(t, app, cli, delegated.SeedID)

		w.advance(5 * time.Minute)
		retriedResumeDeliversTheOriginalMail(t, w, driver, delegated, driver.launched())
	})
}

func TestATenderResumeForAConversationThePluginReportsGoneStaysBlockedWithoutRetrying(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "resume_availability": true, "initial_prompt": true, "state_reporting": true})
		storage := serveResumeStorage(t, driver)
		waitingAndClosed(t, w, cli, delegated, nil)

		storage.available.Store(false)
		reason := "the plugin's storage lost it"
		if sent := sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved"); !strings.Contains(sent.Detail, reason) {
			t.Fatalf("mail for a lost conversation = %+v, want it queued naming %q", sent, reason)
		}
		resumeBlockedNotice(t, app, cli, delegated.SeedID, reason)

		w.advance(5 * time.Minute)
		synctest.Wait()
		select {
		case launch := <-driver.launches:
			t.Fatalf("a blocked wake launched %+v", launch)
		default:
		}
		stillClosed(t, cli, delegated, "a blocked wake")
		if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || !strings.Contains(protocol.Deref(wait.ResumeBlocked), reason) {
			t.Fatalf("the wait of %s is %+v, want resume_blocked naming %q", delegated.SeedID, wait, reason)
		}
	})
}

func TestAnAnswerWaitsForTheRetryOfATenderResumeThatFailedToLaunch(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true})
		asked, err := cli.AskOpen(delegated.SessionID, "", cacheAsk, "", w.Path("tender"))
		if err != nil {
			t.Fatalf("ask: %v", err)
		}
		if _, err := waitAs(t, cli, delegated, false); err != nil {
			t.Fatalf("seed wait --stay: %v", err)
		}
		closeSession(t, cli, string(delegated.SessionID), "The user told me to close.")

		w.terms.RefuseNextSpawn(errors.New("PTY temporarily unavailable"))
		requestID := uuid.NewString()
		answered := testworld.Request(app, protocol.AskAnswerMessage{
			Cmd: protocol.CmdAskAnswer, RequestID: requestID, AskID: asked.ID,
			Answers: []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
		}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool { return r.RequestID == requestID })
		if !answered.Success {
			t.Fatalf("answer: %s", protocol.Deref(answered.Error))
		}
		driver.launched()
		synctest.Wait()
		select {
		case launch := <-driver.launches:
			t.Fatalf("the failed wake retried at once with %+v, want it to wait for the retry", launch)
		default:
		}
		stillClosed(t, cli, delegated, "a failed launch")

		w.advance(5 * time.Minute)
		retried := driver.launched()
		if err := driver.state(retried, 1, "waiting_input"); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		if typed := strings.Join(w.terminal(string(delegated.SessionID)).Submitted(), "\n"); !strings.Contains(typed, waitNote) || !strings.Contains(typed, "Postgres") {
			t.Fatalf("the woken tender received %q, want the wait note and the answer", typed)
		}
	})
}

func TestATenderResumeThatFailsOnItsLastAttemptIsBlockedUntilNewMailResumesIt(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true})
		waitingAndClosed(t, w, cli, delegated, nil)

		reason := "PTY temporarily unavailable"
		w.terms.RefuseNextSpawn(errors.New(reason))
		sendAgentMessage(t, cli, "sender", delegated.SeedID, "the pull request is approved")
		driver.launched()
		synctest.Wait()
		noResumeBlocked(t, app, cli, delegated.SeedID)
		w.terms.RefuseNextSpawn(errors.New(reason))
		w.advance(5 * time.Minute)
		driver.launched()
		synctest.Wait()
		noResumeBlocked(t, app, cli, delegated.SeedID)
		w.terms.RefuseNextSpawn(errors.New(reason))
		w.advance(5 * time.Minute)
		driver.launched()
		synctest.Wait()
		stillClosed(t, cli, delegated, "the last failed attempt")
		resumeBlockedNotice(t, app, cli, delegated.SeedID, reason)
		if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || !strings.Contains(protocol.Deref(wait.ResumeBlocked), reason) {
			t.Fatalf("the wait of %s is %+v, want resume_blocked naming %q", delegated.SeedID, wait, reason)
		}

		sendAgentMessage(t, cli, "sender", delegated.SeedID, "the checks passed too")
		w.advance(5 * time.Minute)
		retried := driver.launched()
		if err := driver.state(retried, 1, "waiting_input"); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		if wait := lifeShow(t, cli, delegated.SeedID).Seed.Wait; wait == nil || protocol.Deref(wait.ResumeBlocked) != "" {
			t.Fatalf("after new mail woke the tender the wait is %+v, want no blocked wake", wait)
		}
		if mail := seedMail(t, cli, string(delegated.SessionID), delegated.SeedID); len(mail) != 2 {
			t.Fatalf("the woken tender reads %+v, want both messages", mail)
		}
	})
}

func TestAnAnswerResumesAWaitingTenderAtOnceAfterAnEarlierAnswerResumedIt(t *testing.T) {
	inBubbleWithAgents(t, func(t *testing.T, w *world) {
		app, cli := w.App(), w.Client()
		setSetting(t, app, "asks_enabled", "true")
		driver, delegated := pluginTender(t, w, map[string]bool{"resume": true, "initial_prompt": true, "state_reporting": true})
		session := string(delegated.SessionID)
		asksThenWaitsClosed := func() string {
			t.Helper()
			asked, err := cli.AskOpen(delegated.SessionID, delegated.SeedID, cacheAsk, "", w.Path("tender"))
			if err != nil {
				t.Fatalf("ask about %s: %v", delegated.SeedID, err)
			}
			if _, err := waitAs(t, cli, delegated, false); err != nil {
				t.Fatalf("seed wait: %v", err)
			}
			if _, err := cli.AgentClose(session, delegated.SessionID, "the user told me to close"); err != nil {
				t.Fatalf("close the tender: %v", err)
			}
			synctest.Wait()
			stillClosed(t, cli, delegated, "the close")
			return asked.ID
		}
		resumedAndTypedTheAnswer := func(what string) {
			t.Helper()
			synctest.Wait()
			var resumed driverLaunch
			select {
			case resumed = <-driver.launches:
			default:
				t.Fatalf("%s did not resume the tender waiting at once", what)
			}
			if err := driver.state(resumed, 1, "waiting_input"); err != nil {
				t.Fatal(err)
			}
			synctest.Wait()
			if typed := strings.Join(w.terminal(session).Submitted(), "\n"); !strings.Contains(typed, "Postgres") {
				t.Fatalf("after %s the tender received %q, want the answer", what, typed)
			}
		}

		answerCacheAsk(t, app, asksThenWaitsClosed())
		resumedAndTypedTheAnswer("the first answer")

		second := asksThenWaitsClosed()
		w.advance(2 * time.Minute)
		answerCacheAsk(t, app, second)
		resumedAndTypedTheAnswer("the answer 2 minutes after the first resume")
	})
}

func waitTenderIn(m protocol.GardenSeedsChangedMessage, seed string, want func(*protocol.WaitTender) bool) bool {
	for _, s := range m.Seeds {
		if s.ID == seed && s.Wait != nil && want(s.Wait.Tender) {
			return true
		}
	}
	return false
}

func TestTheWaitViewNamesItsTenderWithItsDispatcherOnlyWhileTheTenderIsClosed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "parent")
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	request := brief(cwd, "Investigate the tracked task.")
	request.Agent = protocol.Ptr(string(fakeagent.Codex))
	request.SourceSessionID = protocol.Ptr(protocol.SessionID("parent"))
	delegated, err := cli.Delegate(request)
	if err != nil {
		t.Fatalf("parent delegates: %v", err)
	}
	session, seed := delegated.SessionID, delegated.SeedID
	first := w.Launched(string(session))
	first.Prompted()

	if _, err := waitAs(t, cli, delegated, false); err != nil {
		t.Fatalf("seed wait --stay: %v", err)
	}
	if wait := lifeShow(t, cli, seed).Seed.Wait; wait == nil || wait.Tender != nil {
		t.Fatalf("the wait of %s while its tender's session is open = %+v, want it waiting with no tender", seed, wait)
	}

	mark := len(app.Log())
	waitingAndClosed(t, w, cli, delegated, first)
	testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return waitTenderIn(m, seed, func(tender *protocol.WaitTender) bool { return tender != nil })
	})
	tender := lifeShow(t, cli, seed).Seed.Wait.Tender
	if tender == nil || tender.SessionID != session || tender.Agent != string(fakeagent.Codex) || tender.Label == "" {
		t.Fatalf("the wait tender of %s = %+v, want closed session %s running codex, with its label", seed, tender, session)
	}
	if protocol.Deref(tender.DispatcherSessionID) != "parent" || tender.Dispatcher == nil || !strings.Contains(string(tender.Dispatcher.Ref), "parent") {
		t.Fatalf("the wait tender of %s is dispatched by %+v (session %q), want the live session parent", seed, tender.Dispatcher, protocol.Deref(tender.DispatcherSessionID))
	}

	mark = len(app.Log())
	registerSessions(t, w, cli, "sender")
	sendAgentMessage(t, cli, "sender", seed, "the pull request is approved")
	w.Launched(string(session))
	testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return waitTenderIn(m, seed, func(tender *protocol.WaitTender) bool { return tender == nil })
	})
	if wait := lifeShow(t, cli, seed).Seed.Wait; wait == nil || wait.Tender != nil {
		t.Fatalf("the wait of %s after its tender resumed = %+v, want it waiting with no tender until the tender reads its mail", seed, wait)
	}
}

func TestALiveDelegateNamesItsDispatcherWhileThatDispatcherIsAClosedWaitingTender(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "parent")
	cwd := w.Path("api")
	if err := os.MkdirAll(cwd, 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(cwd, "trusted")
	delegate := func(from protocol.SessionID, text string) (*protocol.DelegateResult, *fakeagent.Run) {
		t.Helper()
		request := brief(cwd, text)
		request.Agent = protocol.Ptr(string(fakeagent.Codex))
		request.SourceSessionID = protocol.Ptr(from)
		delegated, err := cli.Delegate(request)
		if err != nil {
			t.Fatalf("%s delegates: %v", from, err)
		}
		run := w.Launched(string(delegated.SessionID))
		run.Prompted()
		return delegated, run
	}
	middle, middleRun := delegate("parent", "Investigate the tracked task.")
	leaf, _ := delegate(middle.SessionID, "Fix the parser the investigation found.")
	namesMiddle := func(s protocol.Session) bool { return protocol.Deref(s.DispatcherSessionID) == middle.SessionID }
	testworld.AwaitSession(app, string(leaf.SessionID), namesMiddle)

	mark := len(app.Log())
	waitingAndClosed(t, w, cli, middle, middleRun)
	testworld.AwaitSince(app, mark, protocol.EventGardenSeedsChanged, func(m protocol.GardenSeedsChangedMessage) bool {
		return waitTenderIn(m, middle.SeedID, func(tender *protocol.WaitTender) bool { return tender != nil })
	})
	testworld.AwaitSessionSince(app, mark, string(leaf.SessionID), namesMiddle)

	fresh := w.ConnectApp()
	for _, s := range fresh.Initial.Sessions {
		if s.ID == leaf.SessionID && !namesMiddle(s) {
			t.Fatalf("a client connecting while %s is waiting sees %s dispatched by session %q, want %s", middle.SessionID, leaf.SessionID, protocol.Deref(s.DispatcherSessionID), middle.SessionID)
		}
	}
	tender := lifeShow(t, cli, middle.SeedID).Seed.Wait.Tender
	if tender == nil || tender.SessionID != middle.SessionID || protocol.Deref(tender.DispatcherSessionID) != "parent" {
		t.Fatalf("the wait tender of %s = %+v, want closed session %s under parent", middle.SeedID, tender, middle.SessionID)
	}

	if closed := closeFromApp(app, "parent"); !closed.Accepted {
		t.Fatalf("close parent: %s", protocol.Deref(closed.Error))
	}
	awaitClosed(app, "parent")
	tender = lifeShow(t, cli, middle.SeedID).Seed.Wait.Tender
	if tender == nil || protocol.Deref(tender.DispatcherSessionID) != "parent" || len(tender.ClosedDispatchers) != 1 || tender.ClosedDispatchers[0].Entry.ID != "parent" {
		t.Fatalf("once parent closed, the wait tender of %s = %+v, want it under closed parent", middle.SeedID, tender)
	}
}
