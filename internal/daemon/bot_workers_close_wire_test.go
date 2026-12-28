package daemon_test

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func (b *workerWorld) sent(harness fakeagent.Harness, dispatcher, task string, kind protocol.SessionKind) (worker, seed string) {
	b.t.Helper()
	request := delegateFrom(dispatcher, b.cwd, task, harness)
	request.Kind = protocol.Ptr(kind)
	delegated, err := b.cli.Delegate(request)
	if err != nil {
		b.t.Fatalf("delegate %q: %v", task, err)
	}
	return string(delegated.SessionID), delegated.SeedID
}

// answersIn waits until the chat has answered one more prompt than the last time.
func (b *workerWorld) answersIn(chat string) {
	b.t.Helper()
	b.screens++
	screen := watchChat(b.t, b.app, chat, fmt.Sprintf("screen-%d", b.screens), nil)
	b.answered[chat] = screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Entry > b.answered[chat] }).Entry
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
	b.settle()
}

func (b *workerWorld) userShell() string {
	b.t.Helper()
	if !b.open("user-shell") {
		registerSessions(b.t, b.world, b.cli, "user-shell")
	}
	return "user-shell"
}

func (b *workerWorld) open(session string) bool {
	b.t.Helper()
	return slices.Contains(queriedIDs(b.t, b.cli, ""), session)
}

func (b *workerWorld) writes(target, words string) {
	b.t.Helper()
	sendAgentMessage(b.t, b.cli, string(b.bot.SessionID), target, words)
}

func TestAFinishedWorkerClosesOnlyAfterItsBotReadTheResultAndComesBackForEachMessage(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			b := newWorkerWorld(t)
			bot := string(b.bot.SessionID)
			launched := b.NextLaunch()
			worker, seed := b.sent(harness, bot, "Migrate the first table", protocol.SessionKindTerminal)
			first := launched()
			first.Prompted()
			moveDelegationSeed(t, b.cli, worker, seed, "harvest", "The first table is migrated.")
			first.Reply("The first table is migrated. <!-- attn:state=idle -->")
			b.answersIn(bot)

			b.advance(2 * attentionStopWait)
			if !b.open(worker) {
				t.Fatal("the worker closed before its bot read the result")
			}
			b.answersIn(bot)
			readInbox(t, b.cli, bot, 0)
			sendAgentMessage(t, b.cli, b.userShell(), bot, "how did it go?")
			b.answersIn(bot)
			readInbox(t, b.cli, bot, 0)
			b.advance(attentionStopWait)
			closed := awaitClosed(b.app, worker)
			if protocol.Deref(closed.ClosedBy) != "supervisor" {
				t.Errorf("the worker was closed by %q, want attn's supervisor", protocol.Deref(closed.ClosedBy))
			}

			for _, target := range []string{worker, seed} {
				mark := len(b.app.Log())
				launched := b.NextLaunch()
				b.writes(target, "also add an index")
				again := launched()
				if !again.Resumed || again.ConversationID != first.ConversationID {
					t.Fatalf("the worker runs conversation %q (resumed %v), want %q", again.ConversationID, again.Resumed, first.ConversationID)
				}
				again.DeliveredPrompt()
				again.Reply("The index is there. <!-- attn:state=idle -->")
				back := testworld.AwaitSessionSince(b.app, mark, worker, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
				if desktops, _ := b.tilesOf(worker); len(desktops) != 0 || !protocol.Deref(back.Hidden) || protocol.Deref(back.WorkerOf) != b.bot.ID {
					t.Errorf("the worker came back as %+v on %q, want it hidden and the bot's worker", back, desktops)
				}
				if heard := inboxContents(readInbox(t, b.cli, worker, 0).Items); heard != "also add an index" {
					t.Errorf("the worker reads %q, want the bot's message", heard)
				}
				b.settle()
				b.advance(attentionStopWait)
				testworld.AwaitSince(b.app, mark, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
					return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == worker
				})
			}
		})
	}
}

// finishes has the worker harvest its seed and stop, and the bot read the result.
func (b *workerWorld) finishes(worker, seed string, agent *fakeagent.Run) {
	b.t.Helper()
	agent.Prompted()
	moveDelegationSeed(b.t, b.cli, worker, seed, "harvest", "The table is migrated.")
	agent.Reply("The table is migrated. <!-- attn:state=idle -->")
	b.answersIn(string(b.bot.SessionID))
	readInbox(b.t, b.cli, string(b.bot.SessionID), 0)
	b.settle()
}

// hearsFor keeps the bot at work: every ten minutes it gets a message, answers and reads its inbox.
func (b *workerWorld) hearsFor(minutes int) {
	b.t.Helper()
	bot := string(b.bot.SessionID)
	for range minutes / 10 {
		b.advance(10 * time.Minute)
		sendAgentMessage(b.t, b.cli, b.userShell(), bot, fmt.Sprintf("message at %s", b.now()))
		b.answersIn(bot)
		readInbox(b.t, b.cli, bot, 0)
		b.settle()
	}
}

func TestABusyBotsFinishedWorkersCloseFifteenMinutesAfterTheirResultsWereRead(t *testing.T) {
	for _, kind := range []protocol.SessionKind{protocol.SessionKindTerminal, protocol.SessionKindChat} {
		t.Run(string(kind), func(t *testing.T) {
			b := newWorkerWorld(t)
			b.AnswerHeadlessTasks(answersAtOnce)
			bot := string(b.bot.SessionID)
			var worker string
			if kind == protocol.SessionKindTerminal {
				launched := b.NextLaunch()
				var seed string
				worker, seed = b.sent(fakeagent.Claude, bot, "Migrate the first table", kind)
				b.finishes(worker, seed, launched())
			} else {
				var seed string
				worker, seed = b.sent(fakeagent.Claude, bot, "Migrate the first table", kind)
				b.answersIn(worker)
				moveDelegationSeed(t, b.cli, worker, seed, "harvest", "The table is migrated.")
				b.answersIn(bot)
				readInbox(t, b.cli, bot, 0)
				b.settle()
			}
			b.hearsFor(10)
			if !b.open(worker) {
				t.Fatal("the worker closed ten minutes after its bot read the result")
			}
			b.hearsFor(10)
			if b.open(worker) {
				t.Error("the worker is still open twenty minutes after its busy bot read the result")
			}
		})
	}
}

func TestEachWorkerOfABusyBotClosesByItsOwnResult(t *testing.T) {
	b := newWorkerWorld(t)
	bot := string(b.bot.SessionID)
	launched := b.NextLaunch()
	first, firstSeed := b.sent(fakeagent.Claude, bot, "Migrate the first table", protocol.SessionKindTerminal)
	firstAgent := launched()
	launched = b.NextLaunch()
	second, secondSeed := b.sent(fakeagent.Claude, bot, "Migrate the second table", protocol.SessionKindTerminal)
	secondAgent := launched()

	b.finishes(first, firstSeed, firstAgent)
	b.hearsFor(10)
	b.finishes(second, secondSeed, secondAgent)
	b.hearsFor(10)
	if b.open(first) || !b.open(second) {
		t.Fatalf("twenty minutes after the first result and ten after the second, open = %v and %v; want only the second", b.open(first), b.open(second))
	}
	b.hearsFor(10)
	if b.open(second) {
		t.Error("the second worker is still open twenty minutes after its result was read")
	}
}

func TestAResultReadLateGivesItsBotFifteenMinutesEvenAfterARestart(t *testing.T) {
	b := newWorkerWorld(t)
	bot := string(b.bot.SessionID)
	launched := b.NextLaunch()
	worker, seed := b.sent(fakeagent.Claude, bot, "Migrate the first table", protocol.SessionKindTerminal)
	agent := launched()
	agent.Prompted()
	moveDelegationSeed(t, b.cli, worker, seed, "harvest", "The table is migrated.")
	agent.Reply("The table is migrated. <!-- attn:state=idle -->")
	b.answersIn(bot)
	b.advance(2 * attentionStopWait)
	readInbox(t, b.cli, bot, 0)
	b.advance(10 * time.Minute)
	if !b.open(worker) {
		t.Fatal("the worker closed ten minutes after its bot read the result")
	}
	b.restart()
	b.app = b.App()
	b.settle()
	if !b.open(worker) {
		t.Fatal("the restart closed the worker")
	}
	b.advance(5 * time.Minute)
	if b.open(worker) {
		t.Error("the worker is still open fifteen minutes after its bot read the result")
	}
}

func TestAFinishedWorkerWithMailStaysOpenUntilItReadIt(t *testing.T) {
	b := newWorkerWorld(t)
	launched := b.NextLaunch()
	worker, seed := b.sent(fakeagent.Claude, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	agent := launched()
	b.finishes(worker, seed, agent)
	b.writes(worker, "also add an index")
	for range 3 {
		agent.DeliveredPrompt()
		agent.Reply("I look later. <!-- attn:state=idle -->")
		b.advance(5 * time.Minute)
	}
	b.advance(2 * attentionStopWait)
	if !b.open(worker) {
		t.Fatal("the worker closed with the bot's message unread")
	}
	readInbox(t, b.cli, worker, 0)
	b.settle()
	if b.open(worker) {
		t.Error("the worker is still open, though everything was read")
	}
}

func TestAResultTheBotReadBeforeARestartClosesItsWorkerAfterIt(t *testing.T) {
	b := newWorkerWorld(t)
	launched := b.NextLaunch()
	worker, seed := b.sent(fakeagent.Claude, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	agent := launched()
	agent.Prompted()
	moveDelegationSeed(t, b.cli, worker, seed, "harvest", "The first table is migrated.")
	agent.Reply("The first table is migrated. <!-- attn:state=idle -->")
	b.settle()
	b.advance(attentionStopWait)
	readInbox(t, b.cli, string(b.bot.SessionID), 0)
	if !b.open(worker) {
		t.Fatal("the worker closed before its bot read the result")
	}
	b.restart()
	b.app = b.App()
	b.settle()
	b.advance(attentionStopWait)
	if b.open(worker) {
		t.Error("the worker is still open after the restart, though its bot has read the result")
	}
}

func TestAWorkerThatTheUserClosedComesBackOnlyForALaterMessageOrTheUser(t *testing.T) {
	b := newWorkerWorld(t)
	launched := b.NextLaunch()
	worker := b.starts(string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	launched().Prompted()
	if _, err := b.cli.AgentMsg(worker, b.bot.SessionID, "use the new schema"); err != nil {
		t.Fatal(err)
	}
	if closed := outcomeOf(b.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker), RequestID: protocol.Ptr("close-1")}, "close-1"); closed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("closing the worker = %+v", closed)
	}
	awaitClosed(b.app, worker)
	b.restart()
	b.app = b.App()
	b.settle()
	if b.open(worker) {
		t.Fatal("a message from before the user's close opened the worker again")
	}

	if reopened := reopenOverTheWebSocket(b.app, worker); !reopened.Success {
		t.Fatalf("the user opens the worker again: %s", protocol.Deref(reopened.Error))
	}
	b.Launched(worker)
	botDesktops, _ := b.tilesOf(string(b.bot.SessionID))
	if desktops, _ := b.tilesOf(worker); !slices.Equal(desktops, botDesktops) {
		t.Errorf("the user finds the worker on %q, want it beside its bot on %q", desktops, botDesktops)
	}
	if closed := outcomeOf(b.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker), RequestID: protocol.Ptr("close-2")}, "close-2"); closed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("closing the worker = %+v", closed)
	}
	awaitClosed(b.app, worker)
	launched = b.NextLaunch()
	b.writes(worker, "the user wants it after all")
	if !launched().Resumed {
		t.Error("the worker came back without its conversation")
	}
}

func TestAMessageSaysThatItsWorkerIsOpenAgainWhenAnotherOneOpenedIt(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			b := newWorkerWorld(t)
			launched := b.NextLaunch()
			worker := b.startsOn(harness, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
			launched().Prompted()
			b.app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker)})
			awaitClosed(b.app, worker)

			boot := b.HoldNextBoot()
			saved := b.PauseAt(pausepoint.PeerMessageSaved)
			answered := make(chan *protocol.AgentMsgResult, 1)
			go func() {
				sent, err := b.cli.AgentMsg(worker, b.bot.SessionID, "also add an index")
				if err != nil {
					t.Error(err)
				}
				answered <- sent
			}()
			saved.Await()
			launched = b.NextLaunch()
			b.writes(worker, "and a second one")
			saved.Release()
			if sent := <-answered; sent == nil || !strings.Contains(sent.Detail, "reopened session") {
				t.Errorf("the message that found its worker open again = %+v, want to hear that it is", sent)
			}
			boot.Await()
			boot.Release()
			launched().DeliveredPrompt()
			if heard := inboxContents(readInbox(t, b.cli, worker, 0).Items); !strings.Contains(heard, "also add an index") || !strings.Contains(heard, "and a second one") {
				t.Errorf("the worker reads %q, want both messages", heard)
			}
		})
	}
}

func TestAMessageWhoseWorkerFailsToStartOpensItAtTheNextTry(t *testing.T) {
	b := newWorkerWorld(t, fakeagent.Plug)
	awaitTerminalOffered(b.app, "plug")
	launched := b.NextLaunch()
	worker, _ := b.sent(fakeagent.Plug, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
	launched().Prompted()
	b.app.Send(protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker)})
	awaitClosed(b.app, worker)

	allow := b.RefusePlugLaunches("plug could not start: the model provider is unreachable")
	if sent, err := b.cli.AgentMsg(worker, b.bot.SessionID, "also add an index"); err != nil || sent.Status != protocol.AgentMsgStatusQueued || !strings.Contains(sent.Detail, "provider is unreachable") {
		t.Fatalf("the bot's message = %+v, %v; want the launch failure", sent, err)
	}
	b.settle()
	if b.open(worker) {
		t.Fatal("the worker that failed to start is still open")
	}
	allow()
	launched = b.NextLaunch()
	b.advance(5 * time.Minute)
	launched()
	if heard := inboxContents(readInbox(t, b.cli, worker, 0).Items); heard != "also add an index" {
		t.Errorf("the worker reads %q, want the bot's message", heard)
	}
}

func TestRemovingABotClosesItsWorkersAndNoOtherDelegate(t *testing.T) {
	b := newWorkerWorld(t)
	worker := b.starts(string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindChat)
	below := b.starts(worker, "Check the first table", protocol.SessionKindChat)
	registerSessions(t, b.world, b.cli, "caller")
	other := b.starts("caller", "Write the release notes", protocol.SessionKindChat)

	runBot[protocol.BotRemoveResult](t, b.cli, "bot remove", command.BotRemoveArgs{Bot: b.bot.ID})
	b.settle()
	for _, gone := range []string{worker, below, string(b.bot.SessionID)} {
		if b.open(gone) {
			t.Errorf("%s is still open after its bot was removed", gone)
		}
	}
	if !b.open(other) {
		t.Error("a delegate that no bot started closed with the bot")
	}
}

// forgetEveryCopy deletes the harness's files of a conversation and the copy that attn keeps.
func forgetEveryCopy(t *testing.T, root, conversation string) {
	t.Helper()
	err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		if err != nil || !strings.Contains(entry.Name(), conversation) {
			return err
		}
		if err := os.RemoveAll(path); err != nil {
			return err
		}
		if entry.IsDir() {
			return filepath.SkipDir
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}

func requireClosedWorker(app *testworld.Peer, worker, seed string, gone bool) {
	app.T.Helper()
	id := uuid.NewString()
	resolved := testworld.Request(app, protocol.ResolveSessionsMessage{Cmd: protocol.CmdResolveSessions, RequestID: protocol.Ptr(id), Refs: []string{worker}},
		protocol.EventResolveSessionsResult, func(r protocol.ResolveSessionsResultMessage) bool { return r.RequestID == id })
	if len(resolved.Found) != 1 || protocol.Deref(resolved.Found[0].Closed.WorkerSeed) != seed {
		app.T.Errorf("the closed worker is %+v, want it with its seed %s", resolved.Found, seed)
	}
	shown := ledgerShowOverTheWebSocket(app, worker)
	if shown.Reopen == nil || protocol.Deref(shown.Reopen.ConversationGone) != gone {
		app.T.Errorf("the app reads %+v of the closed worker, want its conversation gone: %t", shown.Reopen, gone)
	}
}

func TestABotsMessageToAWorkerWhoseConversationIsGoneIsRefusedAndNotKept(t *testing.T) {
	for _, harness := range []fakeagent.Harness{fakeagent.Claude, fakeagent.Codex} {
		t.Run(string(harness), func(t *testing.T) {
			b := newWorkerWorld(t)
			launched := b.NextLaunch()
			worker, seed := b.sent(harness, string(b.bot.SessionID), "Migrate the first table", protocol.SessionKindTerminal)
			first := launched()
			first.Prompted()
			first.Reply("I am ready. <!-- attn:state=idle -->")
			b.settle()
			if closed := outcomeOf(b.app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(worker), RequestID: protocol.Ptr("close-1")}, "close-1"); closed.Outcome != protocol.CommandOutcomeOk {
				t.Fatalf("closing the worker = %+v", closed)
			}
			awaitClosed(b.app, worker)
			b.settle()
			requireClosedWorker(b.app, worker, seed, false)
			forgetEveryCopy(t, b.Dir, first.ConversationID)
			requireClosedWorker(b.app, worker, seed, true)

			for _, target := range []string{worker, seed} {
				sent, err := b.cli.AgentMsg(target, b.bot.SessionID, "also add an index")
				if err != nil || sent.Status != protocol.AgentMsgStatusRefused || !strings.Contains(sent.Detail, "is no longer in "+string(harness)+"'s storage") {
					t.Errorf("the bot's message to %s = %+v, %v; want it refused because the conversation is gone", target, sent, err)
				}
			}
			if reopened := reopenOverTheWebSocket(b.app, worker); reopened.Success {
				t.Error("the user opened the worker without its conversation")
			}
		})
	}
}
