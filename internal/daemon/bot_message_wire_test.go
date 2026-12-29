package daemon_test

import (
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"
	"testing"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const costQuestion = "What can a home cost a month?\nIt is for \"Mill Lane 12\" & its garage."

var messageID = regexp.MustCompile(`bm-[0-9a-z]+`)

// botPair is Ledger, the world's own bot, and Iris, which writes to it.
type botPair struct {
	*routineWorld
	iris protocol.Bot
}

func (r *routineWorld) withIris() *botPair {
	r.t.Helper()
	iris := runBot[protocol.Bot](r.t, r.cli, "bot new", command.BotNewArgs{Name: "Iris"})
	testworld.AwaitSession(r.app, string(iris.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	return &botPair{routineWorld: r, iris: iris}
}

// sends has the agent in the chat call bot_msg, and answers with what it reads.
func (p *botPair) sends(from protocol.SessionID, to, text string, more map[string]any) string {
	p.t.Helper()
	args := map[string]any{"bot": to, "text": text}
	maps.Copy(args, more)
	return agentOf(p.t, p.world, from).answers(p.t, "bot_msg", args)
}

func (p *botPair) writes(from, to protocol.Bot, text string, more map[string]any) string {
	p.t.Helper()
	answer := p.sends(from.SessionID, to.Name, text, more)
	id := messageID.FindString(answer)
	if strings.HasPrefix(answer, "refused") || id == "" {
		p.t.Fatalf("%s writes to %s and reads %q, want the message's id", from.Name, to.Name, answer)
	}
	return id
}

func (p *botPair) reads(from protocol.Bot, message, answer, text string) *fakeagent.HeadlessTask {
	p.t.Helper()
	note := p.HeadlessTask()
	want := "<attn-note kind=\"bot-message\" from=\"" + from.Name + "\" message=\"" + message + "\" answer=\"" + answer + "\">\n" + text + "\n</attn-note>"
	if !strings.HasSuffix(note.Prompt, want) {
		p.t.Fatalf("the bot was handed %q, want %q", note.Prompt, want)
	}
	return note
}

func (p *botPair) lines(bot protocol.Bot) []string {
	p.t.Helper()
	var lines []string
	for _, row := range p.rows(bot.SessionID) {
		if row.Tag == "card" && row.Screen == "exchange" {
			lines = append(lines, row.Text)
		}
	}
	return lines
}

func (p *botPair) requireLines(bot protocol.Bot, want ...string) {
	p.t.Helper()
	if got := p.lines(bot); !slices.Equal(got, want) {
		p.t.Errorf("%s's chat has the lines %q, want %q", bot.Name, got, want)
	}
}

func TestABotsMessageWakesTheOtherBotAndTheAnswerComesBackThroughARestart(t *testing.T) {
	for name, handled := range map[string]func(*botPair, func() string) (string, *fakeagent.HeadlessTask){
		"with no restart": func(p *botPair, send func() string) (string, *fakeagent.HeadlessTask) {
			id := send()
			return id, p.reads(p.iris, id, "wanted", costQuestion)
		},
		"with a restart before the other bot has the note": func(p *botPair, send func() string) (string, *fakeagent.HeadlessTask) {
			handing := p.PauseAt(pausepoint.BotMessageHanding)
			id := send()
			p.crashAt(handing)
			handing.Await()
			handing.Release()
			return id, p.reads(p.iris, id, "wanted", costQuestion)
		},
		"with a restart while the other bot reads it": func(p *botPair, send func() string) (string, *fakeagent.HeadlessTask) {
			id := send()
			note := p.reads(p.iris, id, "wanted", costQuestion)
			p.stack.Kill()
			p.start()
			p.reconnect()
			return id, note
		},
	} {
		t.Run(name, func(t *testing.T) {
			p := newRoutineWorld(t).withIris()
			asked, note := handled(p, func() string {
				return p.writes(p.iris, p.bot, costQuestion, nil)
			})
			answer := p.writes(p.bot, p.iris, "18 000 kr at most.", map[string]any{"re": asked})
			p.reads(p.bot, answer, "not needed", "18 000 kr at most.").Answer("It can cost 18 000 kr.")
			note.Answer(noWords)
			p.awaitRow(p.iris.SessionID, func(row chatRow) bool { return row.Text == "It can cost 18 000 kr." })
			p.settle()
			p.requireLines(p.iris, "Asked Ledger")
			p.requireLines(p.bot, "Iris asked")
		})
	}
}

func TestAMessageThatWantsNoAnswerWakesTheOtherBotAndSaysSo(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	told := p.writes(p.iris, p.bot, "The lease is signed.", map[string]any{"no_answer": true})
	p.reads(p.iris, told, "not needed", "The lease is signed.").Answer(noWords)
	asked := p.writes(p.bot, p.iris, "From which day?", map[string]any{"re": told})
	p.reads(p.bot, asked, "wanted", "From which day?").Answer(noWords)
	p.settle()
	p.requireLines(p.iris, "Told Ledger")
	p.requireLines(p.bot, "Iris wrote")
}

func TestABotThatCannotStartReadsTheMessageOnceItDoesAndTheWriterIsToldWhy(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	p.say(p.iris.SessionID, "What can we pay?")
	writing := p.HeadlessTask()
	(&botsWorker{routineWorld: p.routineWorld}).breakBot()
	asked := p.writes(p.iris, p.bot, costQuestion, nil)
	p.awaitRow(p.bot.SessionID, func(row chatRow) bool { return row.Tag == "end" && row.NotStarted })
	p.settle()
	setSetting(t, p.app, "claude_chat_executable", "")
	writing.Answer("I asked Ledger.")
	told := p.HeadlessTask()
	opens := "<attn-note kind=\"bot-not-started\" bot=\"Ledger\" message=\"" + asked + "\">\nLedger could not start, so it has not read your message yet. It will read the message when it starts. Reason: "
	if !strings.Contains(told.Prompt, opens) {
		t.Fatalf("the writer was handed %q, want it to hold %q", told.Prompt, opens)
	}
	if why := p.exchange(asked).Messages[0].Error; protocol.Deref(why) == "" {
		t.Error("the unread message has no error, want why its reader could not start")
	}
	told.Answer("I can't say yet.")
	p.settle()
	var shown []string
	for _, row := range p.rows(p.iris.SessionID) {
		if row.Text != "" {
			shown = append(shown, row.Text)
		}
	}
	if want := []string{"What can we pay?", "I asked Ledger.", "Asked Ledger", "I can't say yet."}; !slices.Equal(shown, want) {
		t.Errorf("Iris's chat shows %q, want %q", shown, want)
	}
	p.say(p.bot.SessionID, "Are you there?")
	p.HeadlessTask().Answer("I am.")
	p.reads(p.iris, asked, "wanted", costQuestion).Answer(noWords)
	p.settle()
	if why := p.exchange(asked).Messages[0].Error; why != nil {
		t.Errorf("the message has the error %q after its reader read it", *why)
	}
}

// ledgerOn is the pair with Ledger on another harness than Iris, which stays on Claude.
func ledgerOn(t *testing.T, w *world, h fakeagent.Harness) *botPair {
	t.Helper()
	app, cli, ledger := idleBot(t, w, h)
	setSetting(t, app, "new_chat_harness", string(fakeagent.Claude))
	return (&routineWorld{world: w, t: t, app: app, cli: cli, bot: ledger}).withIris()
}

// awaitNotStarted waits until the message says why its reader could not start. bots hears each change of a message.
func (p *botPair) awaitNotStarted(bots *testworld.Peer, message string) string {
	p.t.Helper()
	var why string
	testworld.Await(bots, protocol.EventBotsUpdated, func(protocol.BotsUpdatedMessage) bool {
		why = protocol.Deref(p.exchange(message).Messages[0].Error)
		return why != ""
	})
	return why
}

// refuseSetup has the agents of the harness's chats start, answer every request with a refusal, and end only when ends
// is called. starts answers how many have started.
func (p *botPair) refuseSetup(h fakeagent.Harness, id, answer string) (starts func() int, ends func()) {
	p.t.Helper()
	dir := p.t.TempDir()
	started, refusing, end := filepath.Join(dir, "started"), filepath.Join(dir, "refusing"), filepath.Join(dir, "end")
	if err := syscall.Mkfifo(end, 0o600); err != nil {
		p.t.Fatal(err)
	}
	ending, err := os.OpenFile(end, os.O_RDWR, 0)
	if err != nil {
		p.t.Fatal(err)
	}
	p.t.Cleanup(func() { _ = ending.Close() })
	script := "#!/bin/sh\ntrap '' TERM INT HUP\necho start >> '" + started + "'\n" +
		"while read -r line; do\n\tid=$(printf '%s' \"$line\" | sed -n '" + id + "')\n\tprintf '" + answer + "\\n' \"$id\"\ndone\n" +
		"read -r _ < '" + end + "'\n"
	if err := fakeagent.WriteExecutable(refusing, []byte(script), 0o755); err != nil {
		p.t.Fatal(err)
	}
	ended := p.PassesOf(pausepoint.ChatAgentEndHandled)
	setSetting(p.t, p.app, string(h)+"_chat_executable", refusing)
	<-ended
	return func() int {
			p.t.Helper()
			data, err := os.ReadFile(started)
			if err != nil {
				p.t.Fatal(err)
			}
			return strings.Count(string(data), "start")
		}, func() {
			p.t.Helper()
			if _, err := ending.WriteString("now\n"); err != nil {
				p.t.Fatal(err)
			}
		}
}

func TestABotWhoseAgentRefusesItsSetupIsStartedOnceForItsMessages(t *testing.T) {
	for _, tc := range []struct {
		harness    fakeagent.Harness
		id, answer string
	}{
		{fakeagent.Claude, `s/.*"request_id":"\([^"]*\)".*/\1/p`, `{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":{"claude_code_version":"1.0.0","mcp_servers_applied":true}}}`},
		{fakeagent.Codex, `s/.*"id":\([^,}]*\).*/\1/p`, `{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"This agent cannot run here."}}`},
	} {
		t.Run(string(tc.harness), func(t *testing.T) {
			p := ledgerOn(t, newWorld(t, fakeagent.Claude, tc.harness), tc.harness)
			p.say(p.iris.SessionID, "What can we pay?")
			writing := p.HeadlessTask()
			starts, ends := p.refuseSetup(tc.harness, tc.id, tc.answer)
			ended, bots := p.PassesOf(pausepoint.ChatAgentEndHandled), p.App()
			asked := p.writes(p.iris, p.bot, costQuestion, nil)
			why := p.awaitNotStarted(bots, asked)
			p.settle()
			ends()
			<-ended
			p.settle()
			if got := starts(); got != 1 {
				t.Fatalf("one message started the agent that refuses its setup %d times, want once", got)
			}
			if shown := protocol.Deref(p.exchange(asked).Messages[0].Error); shown != why {
				t.Errorf("once the agent has ended the message says %q, want %q as before", shown, why)
			}
			told := p.writes(p.iris, p.bot, "The lease is signed.", map[string]any{"no_answer": true})
			p.awaitNotStarted(bots, told)
			if got := starts(); got != 1 {
				t.Fatalf("after a second message the agent that refuses its setup has started %d times, want no other start", got)
			}
			failed := 0
			for _, row := range p.rows(p.bot.SessionID) {
				if row.Tag == "end" && row.NotStarted {
					failed++
				}
			}
			if failed != 1 {
				t.Errorf("the chat of the bot shows %d failed starts, want one", failed)
			}
			setSetting(t, p.app, string(tc.harness)+"_chat_executable", "")
			writing.Answer(noWords)
			p.HeadlessTask().Answer(noWords)
		})
	}
}

func TestABotThatWasSignedOutReadsTheNextMessageOnceTheUserSignsIn(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	w.SignOutOfACP(fakeagent.CodexACPAgentName)
	ended := w.PassesOf(pausepoint.ChatAgentEndHandled)
	p := ledgerOn(t, w, fakeagent.Codex)
	<-ended
	p.say(p.iris.SessionID, "What can we pay?")
	writing := p.HeadlessTask()
	ended, bots := p.PassesOf(pausepoint.ChatAgentEndHandled), p.App()
	asked := p.writes(p.iris, p.bot, costQuestion, nil)
	p.awaitNotStarted(bots, asked)
	<-ended
	signIn := testworld.StartChatSignIn(p.app, "", string(fakeagent.Codex)).SignIn
	p.SignInToACP(fakeagent.CodexACPAgentName)
	done := testworld.AnswerChatSignIn(p.app, protocol.ChatSignInAnswerMessage{Agent: string(fakeagent.Codex), Flow: signIn.Flow, Exited: protocol.Ptr(true)})
	if !done.Success || done.SignIn.Phase != protocol.ChatSignInPhaseSucceeded {
		t.Fatalf("the sign-in ended as %+v %q, want it succeeded", done.SignIn, protocol.Deref(done.Error))
	}
	p.writes(p.iris, p.bot, "The lease is signed.", map[string]any{"no_answer": true})
	if read := p.AwaitACPRead(acpPrompt).Text; !strings.Contains(read, "The lease is signed.") {
		t.Errorf("once signed in the bot was handed %q, want the next message", read)
	}
	writing.Answer(noWords)
	p.HeadlessTask().Answer(noWords)
}

func TestARetryOfTheBotThatDidNotStartHasItReadTheMessageOnce(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	p.say(p.iris.SessionID, "What can we pay?")
	writing := p.HeadlessTask()
	(&botsWorker{routineWorld: p.routineWorld}).breakBot()
	asked := p.writes(p.iris, p.bot, costQuestion, nil)
	p.awaitRow(p.bot.SessionID, func(row chatRow) bool { return row.Tag == "end" && row.NotStarted })
	p.settle()
	setSetting(t, p.app, "claude_chat_executable", "")
	writing.Answer("I asked Ledger.")
	p.HeadlessTask().Answer(noWords)
	requireTalked(t, "a retry of the bot that did not start", p.retry(p.bot.SessionID))
	reading := p.reads(p.iris, asked, "wanted", costQuestion)
	if copies := strings.Count(reading.Prompt, costQuestion); copies != 1 {
		t.Errorf("the prompt has the message %d times, want once: %q", copies, reading.Prompt)
	}
	reading.Answer(noWords)
	p.settle()
	if why := p.exchange(asked).Messages[0].Error; why != nil {
		t.Errorf("the message has the error %q after its reader read it", *why)
	}
	p.say(p.bot.SessionID, "Are you there?")
	task := p.HeadlessTask()
	if task.Prompt != "Are you there?" {
		t.Errorf("after it read the message the bot was handed %q, want the user's words alone", task.Prompt)
	}
	task.Answer("I am.")
}

func TestABotWritesToAnotherOnlyWithItsOwnCommandAndOtherAgentsAsBefore(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	registerSessions(t, p.world, p.cli, "lead")
	_, err := p.cli.AgentMsg(string(p.bot.SessionID), p.iris.SessionID, "hello")
	if err == nil || !strings.Contains(err.Error(), "Ledger is a bot. A bot writes to another bot with bot_msg") {
		t.Errorf("a bot's agent message to another bot got %v, want a refusal that names bot_msg", err)
	}
	rent := p.hourly("Rent check", "Check the rent.")
	p.run("Rent check")
	running := p.HeadlessTask()
	for name, chat := range map[string]protocol.SessionID{"another agent": "lead", "a routine's run": p.chatOf(rent.ID)} {
		if _, offered := agentOf(t, p.world, chat).offered(t)["bot_msg"]; offered {
			t.Errorf("%s is offered bot_msg", name)
		}
	}
	running.Answer(noWords)
	sendAgentMessage(t, p.cli, string(p.iris.SessionID), "lead", "hello")
	sendAgentMessage(t, p.cli, "lead", string(p.bot.SessionID), "hello")
	p.HeadlessTask().Answer(noWords)
}

func TestAMessageBetweenBotsIsRefusedWhenItHasNoReaderNoWordsOrComesTooSoon(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	requireRefused := func(want, to, text string, more map[string]any) {
		t.Helper()
		if got := p.sends(p.iris.SessionID, to, text, more); !strings.HasPrefix(got, "refused") || !strings.Contains(got, want) {
			t.Errorf("the message %q to %s with %v answers %q, want a refusal with %q", text, to, more, got, want)
		}
	}
	requireRefused("You are Iris. Write to another bot.", "Iris", "hello", nil)
	requireRefused("Nobody", "Nobody", "hello", nil)
	requireRefused("empty", "Ledger", "  ", nil)
	requireRefused("Message bm-none is not between you and Ledger.", "Ledger", "hello", map[string]any{"re": "bm-none"})

	first := p.writes(p.iris, p.bot, "message 1", nil)
	reading := p.reads(p.iris, first, "wanted", "message 1")
	requireRefused("already sent", "Ledger", "message 1", nil)
	for _, n := range []string{"2", "3", "4", "5", "6", "7", "8"} {
		p.writes(p.iris, p.bot, "message "+n, nil)
	}
	requireRefused("rate limit", "Ledger", "message 9", nil)
	reading.Answer(noWords)
	for handed := ""; !strings.HasSuffix(handed, "message 8\n</attn-note>"); {
		rest := p.HeadlessTask()
		handed = rest.Prompt
		rest.Answer(noWords)
	}
}

func TestTheLineOfAnExchangeIsNeitherUnreadNorTheLastLineAndRingsNothing(t *testing.T) {
	r, phone := askingBot(t)
	p := r.withIris()
	mark := len(p.app.Log())
	asked := p.writes(p.iris, p.bot, costQuestion, nil)
	note := p.reads(p.iris, asked, "wanted", costQuestion)
	answer := p.writes(p.bot, p.iris, "18 000 kr at most.", map[string]any{"re": asked})
	read := p.reads(p.bot, answer, "not needed", "18 000 kr at most.")
	for _, turn := range []struct {
		bot  protocol.Bot
		task *fakeagent.HeadlessTask
	}{{p.bot, note}, {p.iris, read}} {
		if err := p.hides(turn.bot.SessionID); err != nil {
			t.Fatal(err)
		}
		turn.task.Answer("Nothing for you.")
		turnEnded(p.app, string(turn.bot.SessionID), mark)
	}
	p.requireLines(p.iris, "Asked Ledger")
	p.requireLines(p.bot, "Iris asked")
	for _, bot := range listedBots(t, p.cli) {
		if bot.Unread != nil || protocol.Deref(bot.LastLine) != "" {
			t.Errorf("%s has %d unread and the last line %q after an exchange, want neither", bot.Name, protocol.Deref(bot.Unread), protocol.Deref(bot.LastLine))
		}
	}
	askFrom(t, p.cli, p.bot.SessionID, "", firstJobAsk, "What first?", p.Path("shop"))
	phone.expect("ask", "What first?")
}

func (p *botPair) exchanges(id string) []protocol.BotExchange {
	p.t.Helper()
	mark := len(p.app.Log())
	p.app.Send(protocol.BotExchangesGetMessage{Cmd: protocol.CmdBotExchangesGet, Exchange: id})
	return testworld.AwaitSince(p.app, mark, protocol.EventBotExchanges, func(m protocol.BotExchangesMessage) bool { return m.Exchange == id }).Exchanges
}

func (p *botPair) exchange(id string) protocol.BotExchange {
	p.t.Helper()
	read := p.exchanges(id)
	if len(read) != 1 || read[0].ID != id {
		p.t.Fatalf("the exchange %s reads as %+v, want it alone", id, read)
	}
	return read[0]
}

func (p *botPair) requireMessages(exchange string, want ...string) {
	p.t.Helper()
	names := map[string]string{p.iris.ID: "Iris", p.bot.ID: "Ledger"}
	var got []string
	for _, message := range p.exchange(exchange).Messages {
		line := names[message.From] + ": " + message.Text
		if message.AnswerWanted {
			line += " (wants an answer)"
		}
		got = append(got, line)
	}
	if !slices.Equal(got, want) {
		p.t.Errorf("the exchange %s has the messages %q, want %q", exchange, got, want)
	}
}

func TestAnExchangeReadsWithEveryMessageAlsoAfterAQuestionBack(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	asked := p.writes(p.iris, p.bot, "What can a home cost?", nil)
	note := p.reads(p.iris, asked, "wanted", "What can a home cost?")
	answer := p.writes(p.bot, p.iris, "18 000 kr at most.", map[string]any{"re": asked})
	read := p.reads(p.bot, answer, "not needed", "18 000 kr at most.")
	back := p.writes(p.bot, p.iris, "Is heating in the rent?", map[string]any{"re": answer})
	note.Answer(noWords)
	read.Answer(noWords)
	question := p.reads(p.bot, back, "wanted", "Is heating in the rent?")
	p.requireMessages(asked, "Iris: What can a home cost? (wants an answer)", "Ledger: 18 000 kr at most.", "Ledger: Is heating in the rent? (wants an answer)")
	closed := p.writes(p.iris, p.bot, "Yes.", map[string]any{"re": back})
	question.Answer(noWords)
	p.reads(p.iris, closed, "not needed", "Yes.").Answer(noWords)
	p.requireMessages(asked, "Iris: What can a home cost? (wants an answer)", "Ledger: 18 000 kr at most.", "Ledger: Is heating in the rent? (wants an answer)", "Iris: Yes.")
	if read := p.exchanges(closed); len(read) != 0 {
		t.Errorf("a message that began no exchange reads as %+v, want nothing", read)
	}
}

func TestABotInTheMiddleHasAnExchangeOfItsOwnWithAThirdBot(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	atlas := runBot[protocol.Bot](t, p.cli, "bot new", command.BotNewArgs{Name: "Atlas"})
	testworld.AwaitSession(p.app, string(atlas.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	first := p.writes(p.iris, p.bot, "Can we pay it?", nil)
	middle := p.reads(p.iris, first, "wanted", "Can we pay it?")
	second := p.writes(p.bot, atlas, "How far is it?", nil)
	p.reads(p.bot, second, "wanted", "How far is it?").Answer(noWords)
	middle.Answer(noWords)
	p.settle()
	p.requireLines(p.iris, "Asked Ledger")
	p.requireLines(p.bot, "Iris asked", "Asked Atlas")
	p.requireLines(atlas, "Ledger asked")
	p.requireMessages(first, "Iris: Can we pay it? (wants an answer)")
	if read := p.exchange(second); read.FromName != "Ledger" || read.ToName != "Atlas" || read.Group != nil {
		t.Errorf("the exchange of the bot in the middle reads as %+v, want one from Ledger to Atlas in no group", read)
	}
}

func TestQuestionsToSeveralBotsInOneTurnShareAGroupAndOneLineInTheWritersChat(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	atlas := runBot[protocol.Bot](t, p.cli, "bot new", command.BotNewArgs{Name: "Atlas"})
	testworld.AwaitSession(p.app, string(atlas.SessionID), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	p.say(p.iris.SessionID, "Ask them all.")
	writing := p.HeadlessTask()
	first := p.writes(p.iris, p.bot, "When can you?", nil)
	p.reads(p.iris, first, "wanted", "When can you?").Answer(noWords)
	second := p.writes(p.iris, atlas, "And you?", nil)
	p.reads(p.iris, second, "wanted", "And you?").Answer(noWords)
	third := p.writes(p.iris, p.bot, "And where?", nil)
	p.reads(p.iris, third, "wanted", "And where?").Answer(noWords)
	writing.Answer("I asked both.")
	p.settle()
	p.requireLines(p.iris, "Asked 2 bots")
	if asked := p.exchanges(first)[0].Messages; len(asked) != 2 || asked[0].ID != first || asked[1].ID != third {
		t.Errorf("the exchange with Ledger has the messages %+v, want both questions to it", asked)
	}
	p.requireLines(p.bot, "Iris asked")
	p.requireLines(atlas, "Iris asked")
	for _, id := range []string{first, second} {
		read := p.exchanges(id)
		if len(read) != 2 || read[0].ID != first || read[1].ID != second || protocol.Deref(read[0].Group) != first || protocol.Deref(read[1].Group) != first {
			t.Errorf("the exchange %s reads as %+v, want both, each in the group %s", id, read, first)
		}
	}
}

func TestAnExchangeNamesTheAskOfItsReaderWhileItIsOpen(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	asked := p.writes(p.iris, p.bot, "Can we pay the deposit?", nil)
	note := p.reads(p.iris, asked, "wanted", "Can we pay the deposit?")
	ask := askFrom(t, p.cli, p.bot.SessionID, "", firstJobAsk, "Pay the deposit?", p.Path("shop"))
	note.Answer(noWords)
	p.settle()
	if got := protocol.Deref(p.exchange(asked).Ask); got != ask.ID {
		t.Errorf("the exchange names the ask %q, want %q", got, ask.ID)
	}
	if err := p.cli.AskClose(p.bot.SessionID, ask.ID, ""); err != nil {
		t.Fatal(err)
	}
	if got := p.exchange(asked).Ask; got != nil {
		t.Errorf("the exchange still names the closed ask %q", *got)
	}
}

func TestAPhoneHearsTheAnswerOfAnExchangeWhoseLineItShows(t *testing.T) {
	p := newRoutineWorld(t).withIris()
	setSetting(t, p.app, "phone_access_enabled", "true")
	asked := p.writes(p.iris, p.bot, costQuestion, nil)
	reading := p.reads(p.iris, asked, "wanted", costQuestion)
	profile := testworld.AwaitSessionFromConnect(p.App(), string(p.iris.SessionID), func(protocol.Session) bool { return true }).ProfileID
	phone := cardPhone{testPhone: connectPhone(t, p.world, "phone", profile), held: map[string]map[string]any{}}
	phone.welcomed()
	phone.watches("bots", map[string]any{"exchange": asked, "session": string(p.iris.SessionID)})
	says := func(want ...string) {
		t.Helper()
		for {
			var said []string
			messages, _ := phone.at("attn", "bot_exchanges", asked, "messages").([]any)
			for _, message := range messages {
				said = append(said, message.(map[string]any)["text"].(string))
			}
			if slices.Equal(said, want) {
				return
			}
			phone.hears(fmt.Sprintf("the messages %q", want))
		}
	}
	says(costQuestion)
	answer := p.writes(p.bot, p.iris, "18 000 kr at most.", map[string]any{"re": asked})
	says(costQuestion, "18 000 kr at most.")
	reading.Answer(noWords)
	p.reads(p.bot, answer, "not needed", "18 000 kr at most.").Answer(noWords)
	p.settle()
}
