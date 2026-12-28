package daemon_test

import (
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

const closedByUser = "The user closed your worker "

func (b *botsWorker) closedByUser() {
	b.t.Helper()
	if closed := closeFromApp(b.app, string(b.session)); closed.Error != nil {
		b.t.Fatalf("closing the worker: %s", protocol.Deref(closed.Error))
	}
	awaitClosed(b.app, string(b.session))
}

// passed has the worker's question reach the user as a card.
func (b *botsWorker) passed() protocol.Ask {
	b.t.Helper()
	asked := b.question()
	b.takesQuestion(asked.ID).Answer(noWords)
	b.phone.expect("ask", "What first?")
	b.awaitRow(b.bot.SessionID, func(row chatRow) bool { return row.Tag == "card" })
	b.settle()
	return asked
}

func (b *botsWorker) hearsOfClose() {
	b.t.Helper()
	ring := b.HeadlessTask()
	ring.Answer(noWords)
	name := showSession(b.t, b.cli, string(b.session)).Label
	want := closedByUser + "\"" + name + "\" before its seed " + b.seed + " was finished. Do not start the work again unless the user asks for it."
	if read := inboxContents(readInbox(b.t, b.cli, string(b.bot.SessionID), 0).Items); !strings.Contains(ring.Prompt+read, want) {
		b.t.Errorf("the bot was rung with %q and reads %q, want %q", ring.Prompt, read, want)
	}
}

func TestTheUsersCloseOfAWorkerTakesItsQuestionBackFromTheUserAndTellsItsBot(t *testing.T) {
	b := sendWorker(t)
	bot := b.cardPhoneOnItsBot()
	viewer := connectPhone(t, b.world, "viewer", b.app.SelectedProfile())
	viewer.welcomed()
	asked := b.passed()
	bot.holds(1.0, "attn", "bots", b.bot.ID, "open_asks")

	b.closedByUser()
	b.phone.expectClear(b.app.SelectedProfile(), "a:"+asked.ID)
	viewer.showsAsks(func(asks []homegateway.HomeGatewayAsk) bool { return len(asks) == 0 })
	bot.holds(0.0, "attn", "bots", b.bot.ID, "open_asks")
	if got := b.listed(); len(got) != 0 {
		t.Errorf("the app lists %q, want no question of a closed worker", got)
	}
	if late := answerQuestions(b.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}}); late.Success {
		t.Error("the card still took an answer")
	}
	b.hearsOfClose()
}

func TestDeletingTheWorktreeOfAWorkerTakesItsQuestionBackOnlyWhenTheUserDeletesIt(t *testing.T) {
	for name, byUser := range map[string]bool{"the user deletes it": true, "an agent deletes it": false} {
		t.Run(name, func(t *testing.T) {
			r, phone := askingBot(t)
			registerSessions(t, r.world, r.cli, "lead")
			worktree := createWorktree(t, r.app, newRepo(t, "shop"), "sorting")
			request := delegateFrom(string(r.bot.SessionID), worktree, "Sort the subscriptions", fakeagent.Claude)
			request.Checkout = &protocol.DelegateCheckout{Kind: protocol.DelegateCheckoutKindReuse, Branch: "sorting"}
			b := r.sendsWorker(phone, request)
			asked := b.passed()
			if byUser {
				deleteWorktreeWithSessions(t, b.app, worktree)
			} else {
				answer := sendSocketRaw(t, b.World, map[string]any{
					"cmd": protocol.CmdDeleteWorktree, "path": worktree, "close_sessions": true, "caller_id": b.app.Terminal("lead"),
				})
				if !answer.Ok {
					t.Fatalf("the agent's delete failed: %s", protocol.Deref(answer.Error))
				}
			}
			awaitClosed(b.app, string(b.session))
			if byUser {
				b.hearsOfClose()
			}
			b.settle()
			if got := b.listed(); slices.Contains(got, asked.ID) == byUser {
				t.Errorf("the app lists the questions %q after the close, with %s by the user: %v", got, asked.ID, byUser)
			}
			if read := inboxContents(readInbox(t, b.cli, string(b.bot.SessionID), 0).Items); strings.Contains(read, closedByUser) {
				t.Errorf("the bot reads %q, want no more word of a close by the user", read)
			}
		})
	}
}

func deleteWorktreeWithSessions(t *testing.T, app *testworld.Peer, path string) {
	t.Helper()
	deleted := testworld.Request(app, protocol.DeleteWorktreeMessage{Cmd: protocol.CmdDeleteWorktree, Path: path, CloseSessions: protocol.Ptr(true)},
		protocol.EventDeleteWorktreeResult, func(r protocol.DeleteWorktreeResultMessage) bool { return r.Path == path })
	if !deleted.Success {
		t.Fatalf("deleting the worktree %s: %s", path, protocol.Deref(deleted.Error))
	}
}

func TestAWorkerThatComesBackReadsThatItsQuestionClosedWithIt(t *testing.T) {
	for name, closesWithQuestion := range map[string]func(b *botsWorker) protocol.Ask{
		"a question that its bot held": func(b *botsWorker) protocol.Ask {
			asked := b.question()
			note := b.takesQuestion(asked.ID)
			b.closedByUser()
			note.Answer(noWords)
			return asked
		},
		"a question that the user had": func(b *botsWorker) protocol.Ask {
			asked := b.passed()
			b.closedByUser()
			return asked
		},
	} {
		t.Run(name, func(t *testing.T) {
			b := sendWorker(t)
			asked := closesWithQuestion(b)
			b.hearsOfClose()
			b.settle()
			if entry := showSession(t, b.cli, string(b.session)); entry.ClosedAt == nil {
				t.Fatal("the closed worker is open again before anyone opened it")
			}
			if _, err := b.cli.SessionReopen(client.SessionReopenOptions{SessionID: b.session}); err != nil {
				t.Fatal(err)
			}
			want := "Your ask " + asked.ID + " (\"" + asked.Subject + "\") closed with your session, so it gets no answer. If you still need one, ask again."
			if read := inboxContents(readInbox(t, b.cli, string(b.session), 0).Items); !strings.Contains(read, want) {
				t.Errorf("the worker reads %q, want %q", read, want)
			}
		})
	}
}

func TestTheBotOfAWorkerThatTheUserClosesBeforeItsFirstTurnHearsOnlyOfTheClose(t *testing.T) {
	b := newWorkerWorld(t)
	launched := b.NextLaunch()
	started, err := b.cli.StartDelegation(delegateFrom(string(b.bot.SessionID), b.cwd, "Migrate the first table", fakeagent.Claude))
	if err != nil {
		t.Fatal(err)
	}
	launched()
	if closed := closeFromApp(b.app, string(started.SessionID)); closed.Error != nil {
		t.Fatalf("closing the worker: %s", protocol.Deref(closed.Error))
	}
	failed, err := b.cli.AwaitDelegation(started, func(*protocol.DelegationOperation) {})
	if err != nil || failed.State != protocol.DelegationOperationStateFailed {
		t.Fatalf("the delegation of the closed worker ended as %+v, %v; want it failed", failed, err)
	}
	b.settle()
	read := inboxContents(readInbox(t, b.cli, string(b.bot.SessionID), 0).Items)
	if !strings.Contains(read, closedByUser) || strings.Contains(read, "moved: note.added") {
		t.Errorf("the bot reads %q, want the user's close and no failure", read)
	}
}

func TestAQuestionWhoseWorkerTheUserClosesOnItsWayToTheUserGetsNoCard(t *testing.T) {
	b := sendWorker(t)
	passed := b.PauseAt(pausepoint.WorkerQuestionPassed)
	asked := b.question()
	b.takesQuestion(asked.ID).Answer(noWords)
	passed.Await()
	b.closedByUser()
	passed.Release()
	b.hearsOfClose()
	b.settle()
	if got := questionCards(t, b.app, b.bot.SessionID); len(got) != 0 {
		t.Errorf("the bot's chat holds the cards %q, want none of a closed worker", got)
	}
}

func TestAnAnswerFromBeforeTheUsersCloseOfItsWorkerStaysAndReachesTheBot(t *testing.T) {
	b := sendWorker(t)
	asked := b.passed()
	requireAnswered(t, b.app, asked.ID, protocol.AskAnswer{Key: "q1", Picked: []string{"Find renewals"}})
	b.takesUsersAnswer(asked.ID).Answer(noWords)
	b.closedByUser()
	b.hearsOfClose()
	if kept := readAsk(b.app, asked.ID); kept == nil || kept.Reply == nil {
		t.Errorf("the answered question reads %+v after the close, want the user's answer", kept)
	}
}

func TestABotHearsNothingOfAFinishedWorkerThatTheUserCloses(t *testing.T) {
	b := sendWorker(t)
	moveDelegationSeed(t, b.cli, string(b.session), b.seed, "harvest", "The subscriptions are sorted.")
	b.HeadlessTask().Answer(noWords)
	b.closedByUser()
	b.settle()
	if read := inboxContents(readInbox(t, b.cli, string(b.bot.SessionID), 0).Items); strings.Contains(read, closedByUser) {
		t.Errorf("the bot reads %q, want nothing of the close", read)
	}
}

func TestAWorkerThatClosesItselfToWaitKeepsItsQuestionWithTheUser(t *testing.T) {
	b := sendWorker(t)
	asked := b.passed()
	worker := b.cli.WithGardenProfile("", b.session)
	if _, err := worker.SeedWait(b.seed, client.SeedWaitOptions{Note: "Go on with the answer.", In: "6h", Stay: true}); err != nil {
		t.Fatal(err)
	}
	if _, err := b.cli.AgentClose(string(b.session), b.session, "I wait for the answer."); err != nil {
		t.Fatal(err)
	}
	awaitClosed(b.app, string(b.session))
	if got := b.listed(); len(got) != 1 || got[0] != asked.ID {
		t.Fatalf("the app lists %q, want the question of the worker that waits", got)
	}
}

func TestRemovingABotTakesTheQuestionsOfItsWorkersBack(t *testing.T) {
	b := sendWorker(t)
	asked := b.passed()
	runBot[protocol.BotRemoveResult](t, b.cli, "bot remove", command.BotRemoveArgs{Bot: b.bot.ID})
	b.phone.expectClear(b.app.SelectedProfile(), "a:"+asked.ID)
	if got := b.listed(); len(got) != 0 {
		t.Errorf("the app lists %q, want no question of a removed bot's worker", got)
	}
}
