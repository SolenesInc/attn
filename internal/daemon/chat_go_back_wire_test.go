package daemon_test

import (
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestGoingBackInAChatIsRefusedByItsSettingsNameWhileThatIsOff(t *testing.T) {
	fake := chatFakes()[0]
	w := newWorld(t, fake.harness)
	app := w.App()
	session := protocol.SessionID(fake.idle(t, w, app))
	for request, message := range map[string]any{
		"back-1":  protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "back-1", SessionID: session, Text: "another way", BackTo: protocol.Ptr(1)},
		"note-1":  protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "note-1", SessionID: session, BackTo: new(1)},
		"bring-1": protocol.ChatBringBackMessage{Cmd: protocol.CmdChatBringBack, RequestID: "bring-1", SessionID: session, GoBack: 1},
		"files-1": protocol.ChatPointFilesMessage{Cmd: protocol.CmdChatPointFiles, RequestID: "files-1", SessionID: session, BackTo: new(1)},
	} {
		if r := talkToChat(app, request, message); r.Success || !strings.Contains(testworld.Refusal(r), "chat_go_back_enabled") {
			t.Errorf("%s with the setting off answered %+v, want a refusal that names chat_go_back_enabled", request, r)
		}
	}
}

// claudeRunner is what a test needs of a world or a stack to answer a Claude chat's turns.
type claudeRunner interface {
	HeadlessTask() *fakeagent.HeadlessTask
}

// goingBack drives a Claude chat that may go back, by the words of its messages.
type goingBack struct {
	t       *testing.T
	w       claudeRunner
	app     *testworld.Peer
	session protocol.SessionID
	sends   int
}

func newGoingBack(t *testing.T, w claudeRunner, app *testworld.Peer, session string) *goingBack {
	t.Helper()
	setSetting(t, app, "chat_go_back_enabled", "true")
	return &goingBack{t: t, w: w, app: app, session: protocol.SessionID(session)}
}

func claudeChatThatGoesBack(t *testing.T) (*world, *goingBack) {
	t.Helper()
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	return w, newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
}

func (g *goingBack) send(message protocol.ChatSendMessage) protocol.ChatResultMessage {
	g.t.Helper()
	g.sends++
	message.Cmd, message.SessionID = protocol.CmdChatSend, g.session
	if message.RequestID == "" {
		message.RequestID = "words-" + strconv.Itoa(g.sends)
	}
	return talkToChat(g.app, message.RequestID, message)
}

// says sends words and answers their run, which it returns as Claude saw it.
func (g *goingBack) says(message protocol.ChatSendMessage, answer string) *fakeagent.HeadlessTask {
	g.t.Helper()
	mark := len(g.app.Log())
	requireTalked(g.t, "sending "+message.Text, g.send(message))
	task := g.w.HeadlessTask()
	if task.Prompt != message.Text {
		g.t.Fatalf("Claude read %q, want only the words %q", task.Prompt, message.Text)
	}
	task.Answer(answer)
	turnEnded(g.app, string(g.session), mark)
	return task
}

// restsOn waits until the chat shows answer and rests. After a restart the session can still show the idle from before the
// run that the daemon takes up again.
func (g *goingBack) restsOn(answer string) {
	g.t.Helper()
	screen := watchChat(g.t, g.app, string(g.session), uuid.NewString(), nil)
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == answer })
	screen.awaitState(statusIs(protocol.ChatStatusIdle))
}

func (g *goingBack) backTo(entry int64, words, answer string) *fakeagent.HeadlessTask {
	g.t.Helper()
	return g.says(protocol.ChatSendMessage{Text: words, BackTo: protocol.Ptr(int(entry))}, answer)
}

func (g *goingBack) bringBack(request string, goBack int64) {
	g.t.Helper()
	bring := protocol.ChatBringBackMessage{Cmd: protocol.CmdChatBringBack, RequestID: request, SessionID: g.session, GoBack: int(goBack)}
	screen := watchChat(g.t, g.app, string(g.session), "screen-"+request, nil)
	requireTalked(g.t, "bringing turns back", talkToChat(g.app, request, bring))
	if r := screen.awaitRow(func(r chatRow) bool { return r.RequestID == request }); r.Tag != "went_back" {
		g.t.Fatalf("bringing turns back ended in row %+v", r)
	}
}

// pick switches the chat to a harness, which it waits for.
func (g *goingBack) pick(h fakeagent.Harness, model string) {
	g.t.Helper()
	mark := len(g.app.Log())
	request := "pick-" + strconv.Itoa(mark)
	requireTalked(g.t, "a switch to "+string(h), talkToChat(g.app, request, protocol.ChatModelMessage{Cmd: protocol.CmdChatModel, RequestID: request, SessionID: g.session, Harness: protocol.Ptr(string(h)), Model: model}))
	testworld.AwaitSessionSince(g.app, mark, string(g.session), func(s protocol.Session) bool { return s.Agent == string(h) })
}

// codexReads sends words to a chat that Codex runs, and returns the prompt that Codex read once its run has ended.
func (g *goingBack) codexReads(w *world, words string) string {
	g.t.Helper()
	mark := len(g.app.Log())
	requireTalked(g.t, "words for Codex", g.send(protocol.ChatSendMessage{Text: words}))
	read := w.AwaitACPRead(acpPrompt).Text
	turnEnded(g.app, string(g.session), mark)
	return read
}

func (g *goingBack) rows() []chatRow {
	g.t.Helper()
	return readChatRows(g.t, g.app, protocol.ChatRowsMessage{SessionID: g.session}).Rows
}

func (g *goingBack) aside(goBack int64) []chatRow {
	g.t.Helper()
	return readChatRows(g.t, g.app, protocol.ChatRowsMessage{SessionID: g.session, Aside: protocol.Ptr(int(goBack)), From: protocol.Ptr(1)}).Rows
}

// find returns the live row whose text is words.
func (g *goingBack) find(words string) chatRow {
	g.t.Helper()
	rows := g.rows()
	at := slices.IndexFunc(rows, func(r chatRow) bool { return r.Text == words })
	if at < 0 {
		g.t.Fatalf("the chat's rows are %q, want one that says %q", backTexts(rows), words)
	}
	return rows[at]
}

func wentBack(t *testing.T, rows []chatRow) chatRow {
	t.Helper()
	at := slices.IndexFunc(rows, func(r chatRow) bool { return r.Tag == "went_back" })
	if at < 0 {
		t.Fatalf("the chat's rows are %q, want one where it went back", backTexts(rows))
	}
	return rows[at]
}

// backTexts are the rows' words, with how many turns left where the chat went back.
func backTexts(rows []chatRow) string {
	var texts []string
	for _, r := range rows {
		text := r.Tag + ": " + r.Text
		if r.Tag == "went_back" {
			text += strconv.Itoa(r.Turns)
		}
		texts = append(texts, text)
	}
	return strings.Join(texts, " | ")
}

func requireRows(t *testing.T, what string, rows []chatRow, want string) {
	t.Helper()
	if got := backTexts(rows); got != want {
		t.Fatalf("%s the rows are %q, want %q", what, got, want)
	}
	requireEachRowOnce(t, rows)
}

func requireRemembers(t *testing.T, what string, task *fakeagent.HeadlessTask, want ...string) {
	t.Helper()
	if !slices.Equal(task.Remembers, want) {
		t.Fatalf("%s Claude remembers %q before the prompt, want %q", what, task.Remembers, want)
	}
}

func TestAClaudeChatGoesBackToAMessageAndKeepsTheTurnsThatLeftToReadAndToBringBack(t *testing.T) {
	_, g := claudeChatThatGoesBack(t)
	first := g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	for _, words := range []string{"first", "second", "third"} {
		if back := g.find(words).Back; back == nil || !back.BringsBack {
			t.Fatalf("the row of %q offers %+v, want going back, with turns that can return", words, back)
		}
	}
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	screen.next()

	left := g.find("second").Entry
	task := g.backTo(left, "another way", "four")
	requireRemembers(t, "after going back", task, "user: first", "assistant: one")
	if task.Session == first.Session {
		t.Fatalf("the chat went back inside session %s, want a copy of it, which leaves the old turns whole", first.Session)
	}
	rows := g.rows()
	requireRows(t, "after going back", rows, "user: first | assistant: one | went_back: 2 | user: another way | assistant: four")
	went := wentBack(t, rows)
	if !went.BringsBack || went.RequestID != "words-4" {
		t.Fatalf("the chat went back in row %+v, want one that offers to bring the turns back and names the send", went)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "four" })
	requireRows(t, "on a screen that was open as the chat went back", drawnRows(slices.Clone(screen.rows)), backTexts(rows))
	aside := g.aside(went.Entry)
	requireRows(t, "among the turns that left", aside, "user: second | assistant: two | user: third | assistant: three")
	if slices.ContainsFunc(aside, func(r chatRow) bool { return r.Back != nil }) {
		t.Fatalf("a turn that left offers going back to it: %+v", aside)
	}
	if r := g.send(protocol.ChatSendMessage{Text: "again", BackTo: protocol.Ptr(int(left))}); r.Success || testworld.Refusal(r) != "that message is not in the chat any more" {
		t.Fatalf("going back to a message that left answered %+v, want it refused as gone", r)
	}

	g.bringBack("bring-1", went.Entry)
	requireRows(t, "after bringing the turns back", g.rows(), "user: first | assistant: one | went_back: 1 | user: second | assistant: two | user: third | assistant: three")
	requireRows(t, "among the turns that left then", g.aside(went.Entry), "user: another way | assistant: four")
	task = g.says(protocol.ChatSendMessage{Text: "and now?"}, "five")
	requireRemembers(t, "after bringing the turns back", task, "user: first", "assistant: one", "user: second", "assistant: two", "user: third", "assistant: three")
	if task.Session != first.Session {
		t.Fatalf("the turns came back in session %s, want the old session %s to go on", task.Session, first.Session)
	}

	g.bringBack("bring-2", went.Entry)
	requireRows(t, "after swapping again", g.rows(), "user: first | assistant: one | went_back: 3 | user: another way | assistant: four")
	requireRows(t, "among the turns that left again", g.aside(went.Entry), "user: second | assistant: two | user: third | assistant: three | user: and now? | assistant: five")
	task = g.says(protocol.ChatSendMessage{Text: "on we go"}, "six")
	requireRemembers(t, "after swapping again", task, "user: first", "assistant: one", "user: another way", "assistant: four")
}

func TestAChatGoesBackToTheMessageAfterOneThatItsBotSentWithNoRunOpen(t *testing.T) {
	b := newChangedBot(t, claudeChatFake())
	g := newGoingBack(t, b.world, b.app, string(b.bot.SessionID))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	agentOf(t, b.world, b.bot.SessionID).says(t, "The build is done.")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")

	second := g.find("second")
	if second.Back == nil || !second.Back.BringsBack {
		t.Fatalf("the message after the bot's own offers %+v, want going back, with turns that can return", second.Back)
	}
	task := g.backTo(second.Entry, "another way", "four")
	requireRemembers(t, "after going back", task, "user: first", "assistant: one")
	rows := g.rows()
	requireRows(t, "after going back", rows, "user: first | assistant: one | assistant: The build is done. | went_back: 1 | user: another way | assistant: four")
	requireRows(t, "among the turns that left", g.aside(wentBack(t, rows).Entry), "user: second | assistant: two")
}

func TestAChatThatWorksStopsAsItGoesBackAndReturnsTheWordsThatWaited(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	setPermissionMode(t, g.app, string(g.session), protocol.ChatPermissionModeAcceptEdits)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "second"}))
	w.HeadlessTask().AskToUse(fakeagent.ToolAsk{Name: "Bash", Input: map[string]any{"command": "make release"}})
	testworld.AwaitSession(g.app, string(g.session), func(s protocol.Session) bool { return s.State == protocol.SessionStatePendingApproval })
	requireTalked(t, "words for later", g.send(protocol.ChatSendMessage{Text: "later", AfterTurn: protocol.Ptr(true)}))

	mark := len(g.app.Log())
	requireTalked(t, "going back", g.send(protocol.ChatSendMessage{RequestID: "back-1", Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}))
	task := w.HeadlessTask()
	for strings.HasPrefix(task.Prompt, fakeagent.PermissionPrompt) {
		task = w.HeadlessTask()
	}
	if task.Prompt != "another way" {
		t.Fatalf("after going back Claude read %q, want the new words", task.Prompt)
	}
	requireRemembers(t, "after going back in a run", task, "user: first", "assistant: one")
	task.Answer("four")
	turnEnded(g.app, string(g.session), mark)
	rows := slices.DeleteFunc(g.rows(), func(r chatRow) bool { return r.Tag == "notice" })
	requireRows(t, "after going back in a run", rows, "user: first | assistant: one | went_back: 1 | user: another way | assistant: four")
	went := wentBack(t, rows)
	if went.RequestID != "back-1" || len(went.Withdrawn) != 1 || went.Withdrawn[0].Text != "later" {
		t.Fatalf("the chat went back in row %+v, want it to return the words that waited", went)
	}
}

func TestAChatGoesBackToItsFirstMessageAndToAPointBeforeAnEarlierGoBack(t *testing.T) {
	_, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	g.backTo(g.find("third").Entry, "third again", "four")
	inner := wentBack(t, g.rows())
	requireRemembers(t, "after going back twice in a row", g.backTo(g.find("third again").Entry, "third once more", "five"), "user: first", "assistant: one", "user: second", "assistant: two")
	task := g.backTo(g.find("first").Entry, "start over", "six")
	requireRemembers(t, "after going back to the first message", task)
	rows := g.rows()
	requireRows(t, "after going back to the first message", rows, "went_back: 3 | user: start over | assistant: six")

	g.bringBack("bring-1", wentBack(t, rows).Entry)
	requireRows(t, "after bringing those turns back", g.rows(), "went_back: 1 | user: first | assistant: one | user: second | assistant: two | went_back: 1 | went_back: 1 | user: third once more | assistant: five")
	at := slices.IndexFunc(g.rows(), func(r chatRow) bool { return r.ID == inner.ID })
	requireRows(t, "among the turns that the first go-back set aside", g.aside(g.rows()[at].Entry), "user: third | assistant: three")
	task = g.says(protocol.ChatSendMessage{Text: "go on"}, "seven")
	requireRemembers(t, "after bringing those turns back", task, "user: first", "assistant: one", "user: second", "assistant: two", "user: third once more", "assistant: five")
}

func TestATurnThatCameBackIsGoneBackToAndTheTurnsSetAsideBeforeItStay(t *testing.T) {
	_, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	g.backTo(g.find("second").Entry, "another way", "four")
	earlier := wentBack(t, g.rows()).Entry
	g.bringBack("bring-1", earlier)

	task := g.backTo(g.find("third").Entry, "third again", "five")
	requireRemembers(t, "after going back to a later message", task, "user: first", "assistant: one", "user: second", "assistant: two")
	rows := g.rows()
	requireRows(t, "after going back to a later message", rows, "user: first | assistant: one | went_back: 1 | user: second | assistant: two | went_back: 1 | user: third again | assistant: five")
	requireRows(t, "among the turns that left first", g.aside(earlier), "user: another way | assistant: four")
	later := rows[slices.IndexFunc(rows, func(r chatRow) bool { return r.Tag == "went_back" && r.Entry != earlier })].Entry
	requireRows(t, "among the turns that left last", g.aside(later), "user: third | assistant: three")

	middle := readChatRows(t, g.app, protocol.ChatRowsMessage{SessionID: g.session, From: protocol.Ptr(int(earlier)), To: protocol.Ptr(int(later))}).Rows
	requireRows(t, "from the first go-back to the last", middle, "went_back: 1 | user: second | assistant: two | went_back: 1")
	newest := readChatRows(t, g.app, protocol.ChatRowsMessage{SessionID: g.session, To: protocol.Ptr(int(later))}).Rows
	requireRows(t, "up to the last go-back", newest, "user: first | assistant: one | went_back: 1 | user: second | assistant: two | went_back: 1")

	g.bringBack("bring-2", earlier)
	requireRows(t, "after swapping the first go-back", g.rows(), "user: first | assistant: one | went_back: 2 | user: another way | assistant: four")
	requireRows(t, "among the turns that left with a go-back of their own", g.aside(earlier), "user: second | assistant: two | went_back: 1 | user: third again | assistant: five")
}

func TestTurnsComeBackWithTheirCodexSessionAfterTheChatPassedThroughCodexUnused(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.codexReads(w, "to codex")
	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	g.backTo(g.find("second").Entry, "another way", "four")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.pick(fakeagent.Claude, "claude-sonnet-fake")

	g.bringBack("bring-1", wentBack(t, g.rows()).Entry)
	g.find("to codex")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	if read := g.codexReads(w, "codex again"); read != "codex again" {
		t.Fatalf("after its turns came back Codex read %q, want only the new words: its session knows the rest", read)
	}
}

func TestAChatShownOnItsPickedHarnessGoesBackAndBringsBackBeforeThatHarnessHasTakenIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.backTo(g.find("second").Entry, "another way", "three")
	saved := w.PauseEvery(pausepoint.ChatSwitchSaved)
	asksAsClaudeTakesOver := func(request string, message any) protocol.ChatResultMessage {
		t.Helper()
		g.pick(fakeagent.Codex, "gpt-6.2-astra")
		saved.Await()
		saved.Release()
		g.pick(fakeagent.Claude, "claude-sonnet-fake")
		saved.Await()
		app.Send(message)
		g.rows()
		saved.Release()
		return testworld.Await(app, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == request })
	}

	bring := protocol.ChatBringBackMessage{Cmd: protocol.CmdChatBringBack, RequestID: "bring-1", SessionID: g.session, GoBack: int(wentBack(t, g.rows()).Entry)}
	screen := watchChat(t, app, string(g.session), "screen-1", nil)
	requireTalked(t, "bringing turns back as Claude takes over", asksAsClaudeTakesOver("bring-1", bring))
	screen.awaitRow(func(r chatRow) bool { return r.RequestID == "bring-1" })

	back := protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "back-1", SessionID: g.session, Text: "a third way", BackTo: protocol.Ptr(int(g.find("second").Entry))}
	requireTalked(t, "going back as Claude takes over", asksAsClaudeTakesOver("back-1", back))
	requireRemembers(t, "after going back as Claude took over", w.HeadlessTask(), "user: first", "assistant: one")
}

func TestAChatRefusesToGoBackToAMessageThatJoinedARun(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "first"}))
	first := w.HeadlessTask()
	requireTalked(t, "words that join the run", g.send(protocol.ChatSendMessage{Text: "and this"}))
	w.AwaitClaudeWaiting()
	first.Answer("one")
	w.HeadlessTask().Answer("both")
	turnEnded(g.app, string(g.session), mark)
	joined := g.find("and this")
	if joined.Back != nil {
		t.Fatalf("the message that joined a run offers %+v, want no going back to it", joined.Back)
	}
	before := backTexts(g.rows())
	if r := g.send(protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(joined.Entry))}); r.Success || testworld.Refusal(r) != "the chat cannot go back to that message" {
		t.Fatalf("going back to it answered %+v, want a refusal", r)
	}
	requireRows(t, "after the refusal", g.rows(), before)
}

func TestWhatAttnHasWaitingGoesToTheAgentAfterTheWordsThatTookTheChatBack(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	cli := w.Client()
	registerSessions(t, w, cli, "lead")
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "second"}))
	w.HeadlessTask()
	sendAgentMessage(t, cli, "lead", string(g.session), "the build is red")

	requireTalked(t, "going back", g.send(protocol.ChatSendMessage{Text: "another way", BackTo: protocol.Ptr(int(g.find("second").Entry))}))
	task := w.HeadlessTask()
	if task.Prompt != "another way" {
		t.Fatalf("after going back Claude read %q, want the new words first", task.Prompt)
	}
	mark := len(g.app.Log())
	task.Answer("four")
	task = w.HeadlessTask()
	if !strings.Contains(task.Prompt, "attn inbox") {
		t.Fatalf("after the new words Claude read %q, want what attn had waiting", task.Prompt)
	}
	requireRemembers(t, "as it reads what attn had waiting", task, "user: first", "assistant: one", "user: another way", "assistant: four")
	task.Answer("read")
	testworld.AwaitSessionSince(g.app, mark, string(g.session), func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
}

func TestASessionOfAnotherHarnessThatSawTheTurnsThatLeftLeavesWithThem(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	session := claudeChatFake().idle(t, w, app)
	g := newGoingBack(t, w, app, session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.codexReads(w, "to codex")
	if back := g.find("second").Back; back != nil {
		t.Fatalf("while Codex runs the chat, a message Claude answered offers %+v, want no going back", back)
	}
	g.pick(fakeagent.Claude, "claude-sonnet-fake")

	g.backTo(g.find("second").Entry, "another way", "four")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	read := g.codexReads(w, "codex again")
	if !strings.Contains(read, "another way") || !strings.Contains(read, "first") || strings.Contains(read, "to codex") || strings.Contains(read, "second") {
		t.Fatalf("Codex read %q, want it told the live chat from its start and nothing that left", read)
	}
	if went := wentBack(t, g.rows()); went.BringsBack {
		t.Fatalf("while Codex runs the chat, the row where Claude went back is %+v, want it to offer nothing", went)
	}
}

func TestTheTranscriptAgentsReadShowsTheLiveChatAndWhereTurnsWereSetAside(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.backTo(g.find("second").Entry, "another way", "four")
	read, err := w.Client().SessionTranscript(string(g.session), "")
	if err != nil {
		t.Fatal(err)
	}
	var texts []string
	for _, event := range read.Events {
		texts = append(texts, event.Kind+": "+protocol.Deref(event.Text))
	}
	slices.Reverse(texts)
	want := "user: first | assistant: one | attn: The user went back here. 1 message of theirs, and what followed, are set aside. | user: another way | assistant: four"
	if got := strings.Join(texts, " | "); got != want {
		t.Fatalf("the transcript is %q, want %q", got, want)
	}
}
