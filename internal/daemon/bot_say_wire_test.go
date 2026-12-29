package daemon_test

import (
	"context"
	"database/sql"
	"encoding/json"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/modelcontextprotocol/go-sdk/mcp"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// agentOf is the agent of a chat, as it reaches attn's tools.
func agentOf(t *testing.T, w *world, session protocol.SessionID) agentToolsCaller {
	t.Helper()
	return agentToolsCaller{w: w, bearer: agentCredential(t, w, "c."+string(session)), endpoint: "http://" + w.WSAddr + "/mcp"}
}

// launchedAs is the agent of a Claude chat that reaches attn's tools at the URL its own launch gave it.
func launchedAs(t *testing.T, w *world, session protocol.SessionID, task *fakeagent.HeadlessTask) agentToolsCaller {
	t.Helper()
	agent := agentOf(t, w, session)
	var servers map[string]struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(task.MCPServers, &servers); err != nil {
		t.Fatal(err)
	}
	agent.endpoint = servers["attn"].URL
	return agent
}

func (c agentToolsCaller) offered(t *testing.T) map[string]string {
	t.Helper()
	session, err := c.connect(t)
	if err != nil {
		t.Fatal(err)
	}
	listed, err := session.ListTools(context.Background(), &mcp.ListToolsParams{})
	if err != nil {
		t.Fatal(err)
	}
	offered := map[string]string{}
	for _, tool := range listed.Tools {
		offered[tool.Name] = tool.Description
	}
	return offered
}

// answers is what the agent reads when it calls the tool, whether attn served it or not.
func (c agentToolsCaller) answers(t *testing.T, tool string, args map[string]any) string {
	t.Helper()
	result, err := c.tool(t, tool, args, nil)
	if err != nil {
		return "error: " + err.Error()
	}
	if result.IsError {
		return "refused: " + resultText(result)
	}
	return resultText(result)
}

func (c agentToolsCaller) says(t *testing.T, markdown string) {
	t.Helper()
	if got := c.answers(t, "say", map[string]any{"markdown": markdown}); !strings.Contains(got, `"outcome":"sent"`) {
		t.Fatalf("say %q answered %q, want it sent", markdown, got)
	}
}

func assistantTexts(rows []chatRow) []string {
	var texts []string
	for _, r := range rows {
		if r.Tag == "assistant" {
			texts = append(texts, r.Text)
		}
	}
	return texts
}

// requireTexts asks for these messages of the bot in its chat, and for no row of the work between them.
func (b *changedBot) requireTexts(when string, messages []string) {
	b.t.Helper()
	rows := readChatRows(b.t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows
	if got := assistantTexts(rows); !slices.Equal(got, messages) {
		b.t.Fatalf("%s the chat's messages are %q, want %q, in %q", when, got, messages, rowTexts(rows))
	}
	if slices.ContainsFunc(rows, func(r chatRow) bool { return r.Tag == "work" || r.Tag == "call" || r.Tag == "reasoning" }) {
		b.t.Fatalf("%s the chat shows the bot's work: %q", when, rowTexts(rows))
	}
}

// inATurn runs during while a turn that wrote "before the gate" waits in a call, then has it write "after the gate" and
// end.
func (b *changedBot) inATurn(request string, during func()) {
	b.t.Helper()
	held, release := b.fake.held(b.t)
	screen := watchChat(b.t, b.app, string(b.bot.SessionID), request, nil)
	mark := sendToChat(b.t, b.app, string(b.bot.SessionID), request, held)
	b.fake.prompted(b.t, b.world, string(b.bot.SessionID))
	screen.awaitState(statusIs(protocol.ChatStatusWorking))
	during()
	release()
	turnEnded(b.app, string(b.bot.SessionID), mark)
}

func TestSayIsOfferedOnlyInABotsOwnChat(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.Codex))
	b.makesRoutine("", "Mail", mailLine)
	runBot[protocol.RoutineRun](t, b.cli, "routine run", command.RoutineRunArgs{Bot: b.bot.ID, Routine: "Mail"})
	routine := runBot[protocol.Routine](t, b.cli, "routine show", command.RoutineShowArgs{Bot: b.bot.ID, Routine: "Mail"})
	plain := protocol.SessionID(acpChat(t, b.world, b.app, fakeagent.Codex, ""))

	bot := agentOf(t, b.world, b.bot.SessionID)
	const help = "Send a message to the user in your chat. They do not see text that you write outside `say`."
	if got := strings.TrimSpace(bot.offered(t)["say"]); got != help {
		t.Errorf("a bot's own chat is offered say with the help %q, want %q", got, help)
	}
	if got := bot.answers(t, "skill", map[string]any{"command": "say"}); !strings.Contains(got, help) {
		t.Errorf("skill tells a bot of say %q, want its help", got)
	}
	if got := bot.answers(t, "skill", map[string]any{}); !strings.Contains(got, "Send a message to the user in your chat: say") {
		t.Error("skill() does not list say for a bot")
	}

	for tool, want := range map[string]bool{"ask_answer": true, "ask_pass": true} {
		if _, offered := agentOf(t, b.world, protocol.Deref(routine.Session)).offered(t)[tool]; offered != want {
			t.Errorf("a routine's run is offered %s: %v, want %v", tool, offered, want)
		}
		if _, offered := agentOf(t, b.world, plain).offered(t)[tool]; offered {
			t.Errorf("a normal agent is offered %s", tool)
		}
	}
	for name, agent := range map[string]agentToolsCaller{
		"a routine's run": agentOf(t, b.world, protocol.Deref(routine.Session)),
		"a normal agent":  agentOf(t, b.world, plain),
	} {
		if _, offered := agent.offered(t)["say"]; offered {
			t.Errorf("%s is offered say", name)
		}
		if got := agent.answers(t, "skill", map[string]any{}); strings.Contains(got, ": say") {
			t.Errorf("skill() lists say for %s", name)
		}
		if got, unknown := agent.answers(t, "say", map[string]any{"markdown": "hello"}), agent.answers(t, "nosuch", map[string]any{"markdown": "hello"}); got != strings.ReplaceAll(unknown, "nosuch", "say") {
			t.Errorf("say answers %s %q, want what an unknown tool gets, %q", name, got, unknown)
		}
	}
	for name, agent := range map[string]agentToolsCaller{"a bot": bot, "a normal agent": agentOf(t, b.world, plain)} {
		got, _ := agent.script(t, "attn_record", `return say({markdown: "hello"})`)
		unknown, failed := agent.script(t, "attn_record", `return nosuch({markdown: "hello"})`)
		if !failed || got != strings.ReplaceAll(unknown, "nosuch", "say") {
			t.Errorf("say in a script answers %s %q, want what an unknown function gets, %q", name, got, unknown)
		}
	}
	unknown := b.cli.RunCommand("nosuch", b.bot.SessionID, map[string]string{"markdown": "hello"}, nil)
	if err := b.cli.RunCommand("say", b.bot.SessionID, map[string]string{"markdown": "hello"}, nil); err == nil || unknown == nil || err.Error() != strings.ReplaceAll(unknown.Error(), "nosuch", "say") {
		t.Errorf("say as a command answers %v, want what an unknown command gets, %v", err, unknown)
	}
}

func TestWhatABotSendsWithSayIsItsMessagesAndItsChatShowsNoOtherTextOfTheTurn(t *testing.T) {
	for _, fake := range []chatFake{acpChatFake(fakeagent.Codex), attnxChatFake()} {
		t.Run(fake.name, func(t *testing.T) {
			b := newChangedBot(t, fake)
			bot := agentOf(t, b.world, b.bot.SessionID)
			sent := []string{"The rent is due on Friday.", "I paid it."}
			b.inATurn("words-1", func() {
				if got := bot.answers(t, "say", map[string]any{"markdown": " \n"}); !strings.Contains(got, "markdown is empty") {
					t.Errorf("an empty say is answered %q, want a refusal that says it is empty", got)
				}
				bot.says(t, sent[0])
				bot.says(t, sent[1])
				b.requireTexts("while the run is open", sent)
			})
			b.requireTexts("once the run ended", sent)
			b.awaitLastLine(sent[1])

			sent = append(sent, "One more thing.")
			bot.says(t, sent[2])
			b.requireTexts("after a say with no turn open", sent)
			b.awaitLastLine(sent[2])
			b.inATurn("words-2", func() {})
			b.requireTexts("after a turn that sent nothing", append(sent, "after the gate"))
		})
	}
}

func TestWhatABotDoesFirstInARunItStartsByItselfIsOfThatRunBeforeTheLogHasItsOutput(t *testing.T) {
	const report, closing = "The build is done.", "I told them."
	for name, first := range map[string]struct {
		call     fakeagent.ToolAsk
		does     func(*testing.T, *changedBot, agentToolsCaller)
		messages []string
	}{
		"say": {
			call:     fakeagent.ToolAsk{Name: "mcp__attn__say", Input: map[string]any{"markdown": report}},
			does:     func(t *testing.T, _ *changedBot, bot agentToolsCaller) { bot.says(t, report) },
			messages: []string{report},
		},
		"ask": {
			call: fakeagent.ToolAsk{Name: "mcp__attn__ask", Input: map[string]any{"markdown": firstJobAsk}},
			does: func(t *testing.T, b *changedBot, _ agentToolsCaller) {
				askFrom(t, b.cli, b.bot.SessionID, "", firstJobAsk, "First job", b.Dir)
			},
		},
	} {
		t.Run(name, func(t *testing.T) {
			b := newChangedBot(t, claudeChatFake())
			session := string(b.bot.SessionID)
			mark := sendToChat(t, b.app, session, "words-1", "build it")
			b.HeadlessTask().AnswerThenIdle("I will report.")
			idle := b.HeadlessTask()
			turnEnded(b.app, session, mark)
			bot := agentOf(t, b.world, b.bot.SessionID)

			committing, hearing := b.PauseAt(pausepoint.StreamJSONBatchCommitting), b.PauseAt(pausepoint.ChatHearing)
			mark = len(b.app.Log())
			idle.StartsRun(first.call)
			own := b.HeadlessTask()
			committing.Await()
			did, released := make(chan struct{}), make(chan struct{})
			go func() {
				defer close(released)
				if hearing.AwaitBefore(did) {
					hearing.Release()
				}
				committing.Release()
			}()
			first.does(t, b, bot)
			close(did)
			<-released
			own.Answer(closing)
			turnEnded(b.app, session, mark)
			b.requireTexts("after the bot's own run", append([]string{"I will report."}, first.messages...))

			bot.says(t, "One more thing.")
			b.requireTexts("after a say once the run ended", append([]string{"I will report."}, append(first.messages, "One more thing.")...))
		})
	}
}

func TestWhatABotSendsInWorkThatAttnOpensNoRunForArrivesAloneMarksTheBotAndRingsThePhoneOnce(t *testing.T) {
	b, phone := textsBot(t)
	session := string(b.bot.SessionID)
	bot := agentOf(t, b.world, b.bot.SessionID)
	start, startWork := gate(t, "start")
	end, endWork := gate(t, "end")
	own := "own " + start + " " + end
	answer := "you said: " + own
	turnEnded(b.app, session, sendToChat(t, b.app, session, "words-1", own))
	phone.expect("waiting", answer)
	owed := func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }
	settleFromApp(b.app, testworld.AwaitSession(b.app, session, owed))

	startWork()
	mark := len(b.app.Log())
	bot.says(t, "The build is done.")
	marked := testworld.AwaitSessionSince(b.app, mark, session, owed)
	if marked.State != protocol.SessionStateIdle {
		t.Errorf("after a message with no run open the bot is %s, want it idle", marked.State)
	}
	phone.expectLoud("waiting", "The build is done.")
	b.awaitLastLine("The build is done.")
	endWork()
	b.world.AwaitACPRead(fakeagent.ACPOwnWorkEnded)
	b.requireTexts("after the bot's own work", []string{answer, "The build is done."})

	settleFromApp(b.app, marked)
	b.inATurn("words-2", func() {
		b.requireTexts("while the next run is open", []string{answer, "The build is done."})
	})
	b.requireTexts("after a run that sent nothing", []string{answer, "The build is done.", "after the gate"})
	phone.expectLoud("waiting", "after the gate")
}

func TestWhatABotSendsAfterASilentOrFailedRunRingsThePhone(t *testing.T) {
	b, phone := textsBot(t)
	session := string(b.bot.SessionID)
	bot := agentOf(t, b.world, b.bot.SessionID)
	owed := func(s protocol.Session) bool { return protocol.Deref(s.TurnOwed) }
	waitingOwed := func(s protocol.Session) bool {
		return s.State == protocol.SessionStateWaitingInput && protocol.Deref(s.TurnOwed)
	}
	registerSessions(t, b.world, b.cli, "reviewer")
	turnEnded(b.app, session, sendToChat(t, b.app, session, "words-1", "noted say "+strconv.Quote(noWords)))
	phone.expect("waiting", "noted")
	settleFromApp(b.app, testworld.AwaitSession(b.app, session, owed))
	mark := len(b.app.Log())
	sendAgentMessage(t, b.cli, "reviewer", session, "the review is in")
	if rested := turnEnded(b.app, session, mark); protocol.Deref(rested.TurnOwed) {
		t.Fatalf("a run that showed nothing marked the bot: %+v", rested)
	}

	bot.says(t, "The build is done.")
	phone.expectLoud("waiting", "The build is done.")

	readInbox(t, b.cli, session, 0)
	mark = len(b.app.Log())
	sendAgentMessage(t, b.cli, "reviewer", session, "the second review is in")
	turnEnded(b.app, session, mark)
	settleFromApp(b.app, testworld.AwaitSession(b.app, session, owed))
	mark = sendToChat(t, b.app, session, "words-2", "say "+strconv.Quote("And the tests."))
	turnEnded(b.app, session, mark)
	phone.expectLoud("waiting", "And the tests.")
	settleFromApp(b.app, testworld.AwaitSessionSince(b.app, mark, session, owed))

	mark = sendToChat(t, b.app, session, "fail-1", fakeagent.RecordedPrompt)
	failed := testworld.AwaitSessionSince(b.app, mark, session, waitingOwed)
	phone.expectLoud("run_failed", "")
	settleFromApp(b.app, failed)

	mark = len(b.app.Log())
	bot.says(t, "The retry is done.")
	surfaced := testworld.AwaitSessionSince(b.app, mark, session, waitingOwed)
	phone.expectLoud("waiting", "The retry is done.")
	b.awaitLastLine("The retry is done.")

	sendToChat(t, b.app, session, "fail-2", fakeagent.RecordedPrompt)
	working := testworld.AwaitStateAfter(b.app, surfaced, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	testworld.AwaitStateAfter(b.app, working, waitingOwed)
	phone.expectLoud("run_failed", "")
}

func TestWhatABotSendsAfterTheUserStoppedItsRunArrivesAndLosesNoSteer(t *testing.T) {
	w := newWorld(t, fakeagent.Pi)
	w.SignInToACP(fakeagent.PiACPAgentName)
	fake := acpChatFake(fakeagent.Pi)
	b := &changedBot{world: w, t: t, fake: fake}
	turnChatsOn(t, w.App(), fake.harness)
	b.app, b.cli, b.bot = idleBot(t, w, fake.harness)
	session := string(b.bot.SessionID)
	held, _ := fake.held(t)
	sendToChat(t, b.app, session, "words-1", strings.Replace(held, "gate", "chatty", 1))
	fake.prompted(t, w, session)
	screen := watchChat(t, b.app, session, "screen-1", nil)
	screen.awaitState(statusIs(protocol.ChatStatusWorking))
	const steer = "only the payment step"
	sendToChat(t, b.app, session, "words-2", steer)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "user" && r.Text == steer })
	stopping := len(b.app.Log())
	requireTalked(t, "stop", talkToChat(b.app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: b.bot.SessionID}))
	testworld.AwaitSessionSince(b.app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	agentOf(t, w, b.bot.SessionID).says(t, "I stopped halfway.")
	if texts := assistantTexts(readChatRows(t, b.app, protocol.ChatRowsMessage{SessionID: b.bot.SessionID}).Rows); len(texts) == 0 || texts[len(texts)-1] != "I stopped halfway." {
		t.Fatalf("after the stop the chat's messages are %q, want what the bot sent last", texts)
	}
	mark := sendToChat(t, b.app, session, "words-3", "start over")
	if got, want := w.AwaitACPRead(acpPrompt).Blocks, []string{steer, "start over"}; !slices.Equal(got, want) {
		t.Fatalf("after the stop and the message Pi took %q, want %q", got, want)
	}
	turnEnded(b.app, session, mark)
}

func TestATurnThatSentNothingShowsItsNewestTextUnlessTheBotPutACardThere(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.Codex))
	b.inATurn("words-1", func() { b.requireTexts("while the run is open", nil) })
	b.requireTexts("after a turn with text alone", []string{"after the gate"})
	b.awaitLastLine("after the gate")

	var asked protocol.Ask
	b.inATurn("words-2", func() { asked = askFrom(t, b.cli, b.bot.SessionID, "", firstJobAsk, "First job", b.Dir) })
	b.requireTexts("after a turn with a question", []string{"after the gate"})
	if cards := cardsOf(t, b.app, b.bot.SessionID); len(cards) != 1 || !strings.Contains(cards[0], asked.ID) {
		t.Fatalf("the chat's cards are %q, want the question's alone", cards)
	}

	b.inATurn("words-3", func() { b.makesRoutine(b.bot.SessionID, "Mail", mailLine) })
	b.requireTexts("after a turn that made a routine", []string{"after the gate", "after the gate"})
	if cards := cardsOf(t, b.app, b.bot.SessionID); len(cards) != 2 || !strings.Contains(cards[1], "Made the routine Mail") {
		t.Fatalf("the chat's cards are %q, want the question's and the routine's", cards)
	}
}

func TestABotsAgentReadsAboutSayIsOfferedItAndIsShownByIt(t *testing.T) {
	b := newChangedBot(t, claudeChatFake())
	session := string(b.bot.SessionID)
	mark := sendToChat(t, b.app, session, "words-1", "pay the rent")
	task := b.HeadlessTask()
	if !strings.Contains(task.Instructions, approvedText(t, "bot-chats/bot-shows-sent")) {
		t.Errorf("the bot's agent reads %q, want the bullet about `say`", task.Instructions)
	}
	agent := launchedAs(t, b.world, b.bot.SessionID, task)
	if _, offered := agent.offered(t)["say"]; !offered {
		t.Errorf("the bot's agent at %s is not offered say", agent.endpoint)
	}
	task.AskToUse(fakeagent.ToolAsk{Name: "Read", Input: map[string]any{"file_path": "rent.md"}, Says: "Looking up the rent."})
	answering := b.HeadlessTask()
	agent.says(t, "I paid the rent.")
	answering.Answer("I told them.")
	turnEnded(b.app, session, mark)
	b.requireTexts("after a turn of two texts and one say", []string{"I paid the rent."})
}

func TestABotsChatThatAnOlderAttnKeptShowsNoWorkOnceAttnStarts(t *testing.T) {
	b := newChangedBot(t, acpChatFake(fakeagent.Codex), fakeagent.Claude)
	b.inATurn("words-1", func() {})
	switchTo(t, b.app, string(b.bot.SessionID), "leaves the chat with no agent", fakeagent.Claude, "claude-sonnet-fake")
	b.requireTexts("before the update", []string{"after the gate"})

	b.stop()
	func() {
		db, err := sql.Open("sqlite3", filepath.Join(b.Dir, "chat-sessions", string(b.bot.SessionID)+".db"))
		if err != nil {
			t.Fatal(err)
		}
		defer db.Close()
		const forget = "UPDATE document_contents SET content = json_remove(content, '$.kept.desired.bot') WHERE content LIKE '%\"bot\":true%'"
		if done, err := db.Exec(forget); err != nil {
			t.Fatal(err)
		} else if n, err := done.RowsAffected(); err != nil || n == 0 {
			t.Fatalf("the chat's session names no bot in %d documents (%v)", n, err)
		}
	}()
	b.start()
	b.app = b.App()
	testworld.AwaitSessionFromConnect(b.app, string(b.bot.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })

	b.requireTexts("after the update", []string{"after the gate"})
}
