package daemon_test

import (
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const compactReason = "the checkout fix landed"

func sharedCodexInATurn(t *testing.T, w *world, app *testworld.Peer) (string, *fakeagent.Run) {
	t.Helper()
	session := w.Spawn(app, fakeagent.Codex, w.Path("shop"))
	codex := w.Launched(session)
	app.TypeLine(session, "fix the flaky checkout test")
	if got := codex.Prompted(); got != "fix the flaky checkout test" {
		t.Fatalf("codex received %q", got)
	}
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	return session, codex
}

func closeCompacting(t *testing.T, cli *client.Client, session string) {
	t.Helper()
	pending, err := cli.AgentCloseCompacting(protocol.SessionID(session), compactReason)
	if err != nil {
		t.Fatalf("agent close --self --compact: %v", err)
	}
	if !protocol.Deref(pending.PendingCompact) || string(pending.TargetSessionID) != session {
		t.Fatalf("agent close --self --compact = %+v, want %s pending its compact", pending, session)
	}
}

func stillOpen(t *testing.T, cli *client.Client, session, what string) {
	t.Helper()
	if !slices.Contains(queriedIDs(t, cli, ""), session) {
		t.Fatalf("%s: session %s closed, want it open", what, session)
	}
}

func TestASharedCodexSessionThatClosesCompactingCompactsOnceItsTurnEndsAndThenCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID

	closeCompacting(t, cli, session)
	if got := w.CodexServer().Compactions(conversation); got != 0 {
		t.Fatalf("the conversation compacted %d times during the turn that ran the close", got)
	}
	stillOpen(t, cli, session, "during the turn that ran the close")

	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	if protocol.Deref(closed.CloseReason) != compactReason || protocol.Deref(closed.ClosedBy) != session {
		t.Errorf("ledger entry = %+v, want it closed by itself for %q", closed, compactReason)
	}
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once", got)
	}
}

func TestACompactingCloseAskedDuringAnApprovalCompactsOnceTheTurnEnds(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "auto_approve_enabled", "false")
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID
	working := queriedSession(t, cli, session)
	codex.AskApproval()
	asking := testworld.AwaitStateAfter(app, working, func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })

	closeCompacting(t, cli, session)
	stillOpen(t, cli, session, "during the approval")

	codex.Dismiss()
	testworld.AwaitStateAfter(app, asking, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	if protocol.Deref(closed.CloseReason) != compactReason {
		t.Errorf("ledger entry = %+v, want it closed for %q", closed, compactReason)
	}
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once after the approval", got)
	}
}

func TestSeedWaitCompactsTheSharedCodexTenderBeforeItCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	if err := os.MkdirAll(w.Path("api"), 0o755); err != nil {
		t.Fatal(err)
	}
	w.SetCodexFolderTrust(w.Path("api"), "trusted")
	delegated := seedResumeDelegate(t, w, fakeagent.Codex, "api")
	session := string(delegated.SessionID)
	tender := w.Launched(session)
	tender.Prompted()
	conversation := tender.ConversationID

	set, err := cli.WithGardenProfile(protocol.Deref(delegated.ProfileID), delegated.SessionID).
		SeedWait(delegated.SeedID, client.SeedWaitOptions{Note: waitNote, In: deadlineBeyondEveryResumeTest})
	if err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	if !waitOpen(set.Seed) || set.Close == nil || !protocol.Deref(set.Close.PendingCompact) {
		t.Fatalf("seed wait = %+v, want the seed waiting and the close pending its compact", set)
	}
	if got := w.CodexServer().Compactions(conversation); got != 0 {
		t.Fatalf("the conversation compacted %d times during the turn that set the wait", got)
	}
	stillOpen(t, cli, session, "during the turn that set the wait")

	tender.Reply("Waiting. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	if reason := protocol.Deref(closed.CloseReason); !strings.Contains(reason, "Waiting on "+delegated.SeedID) {
		t.Errorf("the tender closed for %q, want the wait reason", reason)
	}
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once", got)
	}
}

func TestACompactThatFailsStillClosesTheSharedCodexSessionSayingSo(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session, codex := sharedCodexInATurn(t, w, app)
	w.CodexServer().RefuseNextCompaction("context window unavailable")

	closeCompacting(t, cli, session)
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	reason := protocol.Deref(closed.CloseReason)
	if !strings.HasPrefix(reason, compactReason) || !strings.Contains(reason, "the compact did not run") || !strings.Contains(reason, "context window unavailable") {
		t.Errorf("the session closed for %q, want %q noting the compact did not run and why", reason, compactReason)
	}
	if got := w.CodexServer().Compactions(codex.ConversationID); got != 0 {
		t.Errorf("a refused compact counted %d compactions", got)
	}
}

func TestACompactRefusedByADrainingCodexServerWaitsForTheAskingTurnToEndBeforeClosing(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session, codex := sharedCodexInATurn(t, w, app)
	w.CodexServer().Drain()

	closeCompacting(t, cli, session)
	stillOpen(t, cli, session, "after the draining app-server refused the compact during the turn that asked to close")

	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	if reason := protocol.Deref(closed.CloseReason); !strings.HasPrefix(reason, compactReason) || protocol.Deref(closed.ClosedBy) != session {
		t.Errorf("ledger entry = %+v, want it closed by itself for %q once its turn ended", closed, compactReason)
	}
}

func TestMailThatArrivesWhileTheCompactRunsWaitsUntilTheSessionHasClosed(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	session, codex := sharedCodexInATurn(t, w, app)
	arrived, release := w.CodexServer().HoldNextCompaction()

	closeCompacting(t, cli, session)
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	arrived()
	sent := sendAgentMessage(t, cli, "sender", session, "the review is in")
	if sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "compacting") {
		t.Fatalf("mail during the compact = %+v, want it queued behind the close", sent)
	}
	release()
	awaitClosed(app, session)
	if got := w.CodexServer().Compactions(codex.ConversationID); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once", got)
	}
	status, err := cli.AgentMsgStatus(sent.MessageID, "sender")
	if err != nil || status.State != protocol.AgentMessageStateQueued || status.NotifiedAt != nil {
		t.Errorf("mail sent during the compact is %+v, %v after the close, want it still queued and never rung", status, err)
	}
}

func TestARingThatWinsTheTurnsEndIsReadBeforeTheCompactingCloseCompactsAtTheNextIdle(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID

	closeCompacting(t, cli, session)
	placing := w.PauseAt(pausepoint.CompactingClosePlacing)
	sent := sendAgentMessage(t, cli, "sender", session, "the review is in")
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	placing.Await()
	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("the ring at the turn's end reached no turn")
	}
	placing.Release()
	stillOpen(t, cli, session, "while the ring's turn runs")
	if got := w.CodexServer().Compactions(conversation); got != 0 {
		t.Fatalf("the conversation compacted %d times during the ring's turn", got)
	}

	codex.Reply("Read the review. <!-- attn:state=idle -->")
	closed := awaitClosed(app, session)
	if protocol.Deref(closed.CloseReason) != compactReason {
		t.Errorf("the session closed for %q, want %q", protocol.Deref(closed.CloseReason), compactReason)
	}
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times before the close, want once", got)
	}
	status, err := cli.AgentMsgStatus(sent.MessageID, "sender")
	if err != nil || status.NotifiedAt == nil {
		t.Errorf("the ring's mail is %+v, %v, want it rung in the turn before the close", status, err)
	}
}

func TestACompactingCloseAskedAgainAfterTheUserClosedTheSessionDuringItsCompactCompactsAndCloses(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID
	w.Launched(w.Spawn(app, fakeagent.Codex, w.Path("blog")))

	firstCompactArrived, releaseFirstCompact := w.CodexServer().HoldNextCompaction()
	closeCompacting(t, cli, session)
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	firstCompactArrived()
	if closed := closeFromApp(app, session); !closed.Accepted {
		t.Fatalf("the user closes the session during its compact = %+v", closed)
	}
	awaitClosed(app, session)
	w.CodexServer().AwaitArchived(conversation)
	releaseFirstCompact()
	if _, err := cli.SessionReopen(client.SessionReopenOptions{SessionID: protocol.SessionID(session)}); err != nil {
		t.Fatalf("reopen: %v", err)
	}
	w.Launched(session)

	secondCompactArrived, releaseSecondCompact := w.CodexServer().HoldNextCompaction()
	closeCompacting(t, cli, session)
	secondCompactArrived()
	stillOpen(t, cli, session, "during the compact of the second close")
	releaseSecondCompact()
	closed := awaitClosed(app, session)
	if protocol.Deref(closed.CloseReason) != compactReason || protocol.Deref(closed.ClosedBy) != session {
		t.Errorf("ledger entry = %+v, want it closed by itself for %q", closed, compactReason)
	}
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times by the second close, want once: closing the session archived the conversation and ended the first compact", got)
	}
}

func TestACompactingCloseKeepsTheSessionOpenForAnAskOpenedInALaterTurnAndSaysWhy(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	registerSessions(t, w, cli, "sender")
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID

	closeCompacting(t, cli, session)
	placing := w.PauseAt(pausepoint.CompactingClosePlacing)
	sendAgentMessage(t, cli, "sender", session, "Check with the user about the cache store")
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	placing.Await()
	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("the queued message did not start a turn")
	}
	if _, err := cli.AgentInboxBatch(protocol.SessionID(session), 10); err != nil {
		t.Fatalf("read the ring's message: %v", err)
	}
	opened, err := cli.AskOpen(protocol.SessionID(session), "", cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatalf("open an ask during the ring's turn: %v", err)
	}
	placing.Release()
	codex.Reply("Which store should we use? <!-- attn:state=waiting_input -->")

	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("no ring after the compact that found the open ask")
	}
	told, err := cli.AgentInboxBatch(protocol.SessionID(session), 10)
	if err != nil || len(told.Items) != 1 || !strings.Contains(told.Items[0].Content, opened.ID) || !strings.Contains(told.Items[0].Content, opened.Subject) {
		t.Fatalf("after its compact the agent's inbox holds %+v (%v), want one notice of why its close did not happen, naming %s", told, err, opened.ID)
	}
	stillOpen(t, cli, session, "after the compact that found the open ask")
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times, want once", got)
	}
	codex.Reply("Waiting for the user. <!-- attn:state=waiting_input -->")

	answer := testworld.Request(app, protocol.AskAnswerMessage{
		Cmd:       protocol.CmdAskAnswer,
		RequestID: "answer-after-compacting-close",
		AskID:     opened.ID,
		Answers:   []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}}},
	}, protocol.EventAskAnswerResult, func(r protocol.AskAnswerResultMessage) bool {
		return r.RequestID == "answer-after-compacting-close"
	})
	if !answer.Success {
		t.Fatalf("answering %s after the compacting close: %s", opened.ID, protocol.Deref(answer.Error))
	}
	if typed := w.CodexServer().Prompted(conversation); !strings.Contains(typed, "Postgres") {
		t.Fatalf("the answer typed into the agent is %q, want Postgres", typed)
	}
	stillOpen(t, cli, session, "after the answer")
}

func TestACompactingCloseKeepsTheSessionOpenForAGrowingSeedTendedInALaterTurnAndSaysWhy(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "garden_v2_enabled", "true")
	registerSessions(t, w, cli, "sender")
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID

	closeCompacting(t, cli, session)
	placing := w.PauseAt(pausepoint.CompactingClosePlacing)
	sendAgentMessage(t, cli, "sender", session, "Pick up the follow-up seed before closing")
	codex.Reply("Fixed and closing. <!-- attn:state=idle -->")
	placing.Await()
	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("the queued message did not start a turn")
	}
	if _, err := cli.AgentInboxBatch(protocol.SessionID(session), 10); err != nil {
		t.Fatalf("read the ring's message: %v", err)
	}
	seed := plantSeedAs(t, cli, session, "Follow-up started before compact finished")
	lifeMove(t, cli, session, seed, "tend", "", "")
	placing.Release()
	codex.Reply("Started the follow-up seed. <!-- attn:state=idle -->")

	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("no ring after the compact that found the growing seed")
	}
	told, err := cli.AgentInboxBatch(protocol.SessionID(session), 10)
	if err != nil || len(told.Items) != 1 || !strings.Contains(told.Items[0].Content, seed) || !strings.Contains(told.Items[0].Content, "Follow-up started before compact finished") {
		t.Fatalf("after its compact the agent's inbox holds %+v (%v), want one notice naming %s", told, err, seed)
	}
	stillOpen(t, cli, session, "after the compact that found the growing seed")
	if got := w.CodexServer().Compactions(conversation); got != 1 {
		t.Errorf("the conversation compacted %d times, want once", got)
	}
}

func TestACompactingCloseFromASeedWaitStaysOpenWhenWakeMailArrivesDuringCompact(t *testing.T) {
	w := newWorld(t, fakeagent.Codex)
	app, cli := w.App(), w.Client()
	registerSessions(t, w, cli, "sender")
	session, codex := sharedCodexInATurn(t, w, app)
	conversation := codex.ConversationID
	seed := plantSeedAs(t, cli, session, "Wait on review")
	lifeMove(t, cli, session, seed, "tend", "", "")

	arrived, release := w.CodexServer().HoldNextCompaction()
	set, err := cli.WithGardenProfile("", protocol.SessionID(session)).SeedWait(seed, client.SeedWaitOptions{Note: waitNote, In: "6h"})
	if err != nil {
		t.Fatalf("seed wait: %v", err)
	}
	if set.Close == nil || !protocol.Deref(set.Close.PendingCompact) {
		t.Fatalf("seed wait = %+v, want a pending compacting close", set)
	}
	codex.Reply("Waiting on review. <!-- attn:state=idle -->")
	arrived()

	sendAgentMessage(t, cli, "sender", seed, "The review is approved")
	release()

	if rang := w.CodexServer().Prompted(conversation); rang == "" {
		t.Fatal("no ring after the compact that found unread wake mail")
	}
	stillOpen(t, cli, session, "after wake mail arrived during the compact")
	told, err := cli.AgentInboxBatch(protocol.SessionID(session), 10)
	if err != nil {
		t.Fatalf("read inbox: %v", err)
	}
	content := inboxContents(told.Items)
	if !strings.Contains(content, "The close that waited for your compact did not happen") || !strings.Contains(content, "The review is approved") {
		t.Fatalf("after its compact the agent's inbox holds %q, want both the stay-open notice and the wake message", content)
	}
}
