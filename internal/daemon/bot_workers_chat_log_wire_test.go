package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	chatLogKeptFor = 30 * 24 * time.Hour
	logIsGone      = "log goes when the chat closes"
)

// chatWorker is a bot's worker in a chat whose folder is a checkout, so that attn keeps refs of the chat there.
type chatWorker struct {
	*workerWorld
	folder       checkoutFolder
	harness      fakeagent.Harness
	worker, seed string
	claudeReads  chan fakeagent.HeadlessTask
}

func newChatWorker(t *testing.T, harness fakeagent.Harness) *chatWorker {
	t.Helper()
	b := newWorkerWorld(t)
	return b.chatBelow(harness, string(b.bot.SessionID))
}

func (b *workerWorld) chatBelow(harness fakeagent.Harness, dispatcher string) *chatWorker {
	t := b.t
	t.Helper()
	c := &chatWorker{workerWorld: b, folder: newCheckoutFolder(t, b.cwd), harness: harness, claudeReads: make(chan fakeagent.HeadlessTask, 64)}
	b.AnswerHeadlessTasks(func(task *fakeagent.HeadlessTask) {
		if !task.JudgesATurn() && filepath.Base(task.Dir) == filepath.Base(b.cwd) {
			c.claudeReads <- *task
		}
		answersAtOnce(task)
	})
	request := delegateFrom(dispatcher, c.cwd, "Migrate the first table", c.harness)
	request.Kind = protocol.Ptr(protocol.SessionKindChat)
	request.Checkout = reuseMain()
	delegated, err := c.cli.Delegate(request)
	if err != nil {
		t.Fatal(err)
	}
	c.worker, c.seed = string(delegated.SessionID), delegated.SeedID
	c.remembers()
	c.answers()
	requireTalked(t, "the user's words", talkToChat(c.app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(c.worker), Text: "keep the old table"}))
	c.remembers()
	c.answers()
	return c
}

// remembers is what the worker's session held when it read its next prompt.
func (c *chatWorker) remembers() string {
	c.t.Helper()
	if c.harness == fakeagent.Claude {
		task := <-c.claudeReads
		return strings.Join(task.Remembers, "\n")
	}
	return strings.Join(c.AwaitACPRead(acpPrompt).Remembers, "\n")
}

// answers waits until the worker has answered what it read since the last time.
func (c *chatWorker) answers() {
	c.t.Helper()
	c.answersIn(c.worker)
}

func (c *chatWorker) rows() []string {
	c.t.Helper()
	return rowTexts(readChatRows(c.t, c.app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(c.worker)}).Rows)
}

func (c *chatWorker) refs() string {
	c.t.Helper()
	return c.folder.git("for-each-ref", "--format=%(refname)", "refs/attn/chats/"+c.worker+"/")
}

func (c *chatWorker) userCloses(request string) {
	c.t.Helper()
	mark := len(c.app.Log())
	if closed := outcomeOf(c.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(c.worker), RequestID: protocol.Ptr(request)}, request); closed.Outcome != protocol.CommandOutcomeOk {
		c.t.Fatalf("closing the worker = %+v", closed)
	}
	c.closedSince(mark)
}

// userClosesAndItEnds waits for the chat to let go too, which it does once its program has ended.
func (c *chatWorker) userClosesAndItEnds(request string) {
	c.t.Helper()
	ended := c.PassesOf(pausepoint.ChatAgentEndHandled)
	c.userCloses(request)
	<-ended
}

func (c *chatWorker) closedSince(mark int) protocol.SessionLedgerEntry {
	c.t.Helper()
	closed := testworld.AwaitSince(c.app, mark, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
		return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == c.worker
	})
	c.settle()
	return *closed.SessionLedgerEntry
}

func (c *chatWorker) comesBackFor(target, words string) {
	c.t.Helper()
	c.writes(target, words)
	if held := c.remembers(); !strings.Contains(held, "Migrate the first table") {
		c.t.Errorf("the worker's session remembers %q, want its task", held)
	}
	c.answers()
}

func (c *chatWorker) requireLog(when string, kept bool) {
	c.t.Helper()
	verdict := reopenVerdict(c.t, c.cli, c.worker)
	if verdict.Reopenable != kept || !kept && !strings.Contains(protocol.Deref(verdict.Reason), logIsGone) {
		c.t.Errorf("%s the worker can come back: %v (%q), want %v", when, verdict.Reopenable, protocol.Deref(verdict.Reason), kept)
	}
	if refs := c.refs(); (refs != "") != kept {
		c.t.Errorf("%s its refs are %q, want them there: %v", when, refs, kept)
	}
	if _, err := os.Stat(filepath.Join(c.Dir, "chats", c.worker)); (err == nil) != kept {
		c.t.Errorf("%s its folder: %v, want it there: %v", when, err, kept)
	}
}

func TestAFinishedChatWorkerClosesAndComesBackWithItsRowsAndItsSession(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			c := newChatWorker(t, harness)
			moveDelegationSeed(t, c.cli, c.worker, c.seed, "harvest", "The first table is migrated.")
			bot := string(c.bot.SessionID)
			c.answersIn(bot)
			c.advance(2 * attentionStopWait)
			if !c.open(c.worker) {
				t.Fatal("the worker closed before its bot read the result")
			}
			c.answersIn(bot)
			before, mark := c.rows(), len(c.app.Log())
			readInbox(t, c.cli, bot, 0)
			sendAgentMessage(t, c.cli, c.userShell(), bot, "how did it go?")
			c.answersIn(bot)
			readInbox(t, c.cli, bot, 0)
			c.advance(attentionStopWait)
			if closed := c.closedSince(mark); protocol.Deref(closed.ClosedBy) != "supervisor" {
				t.Errorf("the worker was closed by %q, want attn's supervisor", protocol.Deref(closed.ClosedBy))
			}

			for _, target := range []string{c.worker, c.seed} {
				c.requireLog("after the close", true)
				c.comesBackFor(target, "also add an index")
				after := c.rows()
				if len(after) <= len(before) || !slices.Equal(after[:len(before)], before) {
					t.Errorf("the worker came back with the rows %q, want %q and what it did since", after, before)
				}
				if heard := inboxContents(readInbox(t, c.cli, c.worker, 0).Items); heard != "also add an index" {
					t.Errorf("the worker reads %q, want the bot's message", heard)
				}
				c.settle()
				before, mark = c.rows(), len(c.app.Log())
				c.advance(attentionStopWait)
				c.closedSince(mark)
			}
		})
	}
}

func TestAChatWorkerThatTheUserClosedComesBackForALaterMessage(t *testing.T) {
	c := newChatWorker(t, fakeagent.Claude)
	c.userCloses("close-1")
	c.requireLog("after the user's close", true)
	if err := c.cli.KeptConversationKeep(c.worker, true); err == nil || !strings.Contains(err.Error(), "nothing left to keep") {
		t.Errorf("keeping the conversation of a chat = %v, want it refused, because attn keeps no copy of it", err)
	}
	c.comesBackFor(c.worker, "also add an index")
}

func TestAMessageThatArrivesWhileAChatWorkersCloseEndsItsChatOpensItAfterThat(t *testing.T) {
	c := newChatWorker(t, fakeagent.Claude)
	releasing, awaited := c.PauseAt(pausepoint.SessionCloseReleasing), c.PassesOf(pausepoint.SessionReleaseAwaited)
	c.app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(c.worker)})
	awaitClosed(c.app, c.worker)
	releasing.Await()
	written := make(chan error, 1)
	go func() {
		_, err := c.cli.AgentMsg(c.worker, c.bot.SessionID, "also add an index")
		written <- err
	}()
	<-awaited
	releasing.Release()
	if err := <-written; err != nil {
		t.Fatal(err)
	}
	if held := c.remembers(); !strings.Contains(held, "Migrate the first table") {
		t.Errorf("the worker's session remembers %q, want its task", held)
	}
	c.answers()
	if !c.open(c.worker) {
		t.Error("the worker closed again")
	}
	if heard := inboxContents(readInbox(t, c.cli, c.worker, 0).Items); heard != "also add an index" {
		t.Errorf("the worker reads %q, want the bot's message", heard)
	}
}

func TestAChatWorkersLogGoesThirtyDaysAfterItsLastCloseAndItsBotHearsIt(t *testing.T) {
	c := newChatWorker(t, fakeagent.Claude)
	c.userClosesAndItEnds("close-1")
	c.settle()
	readInbox(t, c.cli, string(c.bot.SessionID), 0)
	botRests := c.PassesOf(pausepoint.ChatAgentEndHandled)
	c.advance(chatLogKeptFor - 24*time.Hour)
	<-botRests
	c.comesBackFor(c.worker, "also add an index")
	c.userClosesAndItEnds("close-2")
	c.advance(chatLogKeptFor - 24*time.Hour)
	c.requireLog("29 days after the second close", true)
	requireClosedWorker(c.app, c.worker, c.seed, false)
	c.advance(25 * time.Hour)
	c.requireLog("30 days after the second close", false)
	requireClosedWorker(c.app, c.worker, c.seed, true)

	for _, target := range []string{c.worker, c.seed} {
		if sent, err := c.cli.AgentMsg(target, c.bot.SessionID, "one more index"); err != nil || sent.Status != protocol.AgentMsgStatusRefused || !strings.Contains(sent.Detail, logIsGone) {
			t.Errorf("the bot's message to %s = %+v, %v; want it refused because the log is gone", target, sent, err)
		}
	}
}

func TestAChatWorkersLogGoesWithItsBot(t *testing.T) {
	c := newChatWorker(t, fakeagent.Claude)
	c.userClosesAndItEnds("close-1")
	c.requireLog("before the bot goes", true)
	runBot[protocol.BotRemoveResult](t, c.cli, "bot remove", command.BotRemoveArgs{Bot: c.bot.ID})
	c.settle()
	c.requireLog("after its bot was removed", false)
}

func TestAChatThatIsNoWorkerStillLosesItsLogWhenItCloses(t *testing.T) {
	b := newWorkerWorld(t)
	registerSessions(t, b.world, b.cli, "caller")
	c := b.chatBelow(fakeagent.Claude, "caller")
	if c.refs() == "" {
		t.Fatal("the chat keeps no refs in its checkout")
	}
	gone := c.PauseAt(pausepoint.ChatAgentEndHandled)
	c.userCloses("close-1")
	gone.Await()
	c.requireLog("after the close", false)
}
