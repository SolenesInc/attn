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
		"back-1": protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "back-1", SessionID: session, Text: "another way", Place: new(0)},
		"note-1": protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "note-1", SessionID: session, Place: new(0)},
	} {
		if r := talkToChat(app, request, message); r.Success || !strings.Contains(testworld.Refusal(r), "chat_go_back_enabled") {
			t.Errorf("%s with the setting off answered %+v, want a refusal that names chat_go_back_enabled", request, r)
		}
	}
	files := protocol.ChatPointFilesMessage{Cmd: protocol.CmdChatPointFiles, RequestID: "files-1", SessionID: session, Place: new(0)}
	if page, failure := testworld.ChatPage(app, "files-1", files); !strings.Contains(failure, "chat_go_back_enabled") {
		t.Errorf("the files of a place with the setting off answered %s %q, want a refusal that names chat_go_back_enabled", page, failure)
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

// backTexts are the rows' words.
func backTexts(rows []chatRow) string {
	var texts []string
	for _, r := range rows {
		texts = append(texts, r.Tag+": "+r.Text)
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

func TestAChatGoesOnFromAMessageWithWhatItsBotSentAfterItWithNoRunOpen(t *testing.T) {
	b := newChangedBot(t, claudeChatFake())
	g := newGoingBack(t, b.world, b.app, string(b.bot.SessionID))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	agentOf(t, b.world, b.bot.SessionID).says(t, "The build is done.")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")

	task := g.says(g.from("first", "another way"), "four")
	requireRemembers(t, "on the new branch", task, "user: first", "assistant: one")
	requireRows(t, "on the new branch", g.rows(), "user: first | assistant: one | assistant: The build is done. | user: another way | assistant: four")
}

func TestAChatComesBackToItsCodexSessionAfterAnotherBranchPassedThroughCodexUnused(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.codexReads(w, "to codex")
	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	g.says(g.from("first", "another way"), "four")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.pick(fakeagent.Claude, "claude-sonnet-fake")

	mark := len(app.Log())
	requireTalked(t, "a message on the first branch", g.send(g.from("to codex", "to claude")))
	w.HeadlessTask().Answer("five")
	turnEnded(app, string(g.session), mark)
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	if read := g.codexReads(w, "codex again"); !strings.Contains(read, "to claude") || strings.Contains(read, "\nfirst\n") || strings.Contains(read, "to codex") {
		t.Fatalf("on the branch that it had worked on Codex read %q, want only what came after its own turns: its session knows the rest", read)
	}
}

func TestAChatShownOnItsPickedHarnessGoesOnFromAMessageOnceThatHarnessHasTakenIt(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	branch := g.from("first", "another way")
	branch.Cmd, branch.RequestID, branch.SessionID = protocol.CmdChatSend, "branch-1", g.session
	saved := w.PauseEvery(pausepoint.ChatSwitchSaved)
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	saved.Await()
	saved.Release()
	g.pick(fakeagent.Claude, "claude-sonnet-fake")
	saved.Await()
	app.Send(branch)
	g.rows()
	saved.Release()
	r := testworld.Await(app, protocol.EventChatResult, func(r protocol.ChatResultMessage) bool { return r.RequestID == "branch-1" })
	requireTalked(t, "a branch as Claude takes over", r)
	requireRemembers(t, "on a branch that began as Claude took over", w.HeadlessTask(), "user: first", "assistant: one")
}

func TestAChatDoesNotGoOnFromAMessageThatJoinedARun(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	mark := len(g.app.Log())
	requireTalked(t, "a send", g.send(protocol.ChatSendMessage{Text: "first"}))
	first := w.HeadlessTask()
	requireTalked(t, "words that join the run", g.send(protocol.ChatSendMessage{Text: "and this"}))
	w.AwaitClaudeWaiting()
	first.Answer("one")
	w.HeadlessTask().Answer("both")
	turnEnded(g.app, string(g.session), mark)
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.requireTree("after a message joined a run", "first after the start | second after first")
	before := backTexts(g.rows())
	branch := protocol.ChatSendMessage{Text: "another way", Place: new(int(g.find("and this").Entry))}
	requireRefused(t, "a branch after the message that joined", g.send(branch), "that message is not in the chat any more")
	requireRows(t, "after the refusal", g.rows(), before)
	task := g.says(g.from("first", "another way"), "three")
	requireRemembers(t, "after the run that took both messages", task, "user: first", "assistant: one", "user: and this", "assistant: both")
}

func TestAnotherHarnessIsToldOnlyTheBranchThatItTakesOver(t *testing.T) {
	w := newWorld(t, fakeagent.Claude, fakeagent.Codex)
	app := w.App()
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	g.codexReads(w, "to codex")
	const claudes = "Claude Code ran this branch. Switch the chat to Claude Code to go on from here."
	g.requireTree("while Codex runs the chat", "first after the start ("+claudes+") | second after first ("+claudes+") | to codex after second")
	g.pick(fakeagent.Claude, "claude-sonnet-fake")

	g.says(g.from("first", "another way"), "four")
	g.pick(fakeagent.Codex, "gpt-6.2-astra")
	read := g.codexReads(w, "codex again")
	if !strings.Contains(read, "another way") || !strings.Contains(read, "first") || strings.Contains(read, "to codex") || strings.Contains(read, "second") {
		t.Fatalf("Codex read %q, want it told the live branch from its start and nothing of the other", read)
	}
}

func TestTheTranscriptAgentsReadShowsTheLiveBranch(t *testing.T) {
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(g.from("first", "another way"), "four")
	read, err := w.Client().SessionTranscript(string(g.session), "")
	if err != nil {
		t.Fatal(err)
	}
	var texts []string
	for _, event := range read.Events {
		texts = append(texts, event.Kind+": "+protocol.Deref(event.Text))
	}
	slices.Reverse(texts)
	want := "user: first | assistant: one | user: another way | assistant: four"
	if got := strings.Join(texts, " | "); got != want {
		t.Fatalf("the transcript is %q, want %q", got, want)
	}
}
