package daemon_test

import (
	"encoding/json"
	"fmt"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

// inSessions has the daemons of this test keep each chat in a session, where every branch stays.
func inSessions(t *testing.T) {
	t.Helper()
	t.Setenv("ATTN_CHATS_IN_SESSIONS", "1")
}

func readPage[T any](g *goingBack, request string, asked any) T {
	g.t.Helper()
	raw, failure := testworld.ChatPage(g.app, request, asked)
	if failure != "" {
		g.t.Fatalf("%T was refused: %s", asked, failure)
	}
	var page T
	if err := json.Unmarshal(raw, &page); err != nil {
		g.t.Fatalf("the page of %T: %v: %s", asked, err, raw)
	}
	return page
}

func (g *goingBack) tree() []protocol.ChatTreePlace {
	g.t.Helper()
	request := uuid.NewString()
	return readPage[protocol.ChatTree](g, request, protocol.ChatTreeMessage{Cmd: protocol.CmdChatTree, RequestID: request, SessionID: g.session}).Places
}

// place is the entry of the message that says words, on any branch.
func (g *goingBack) place(words string) int {
	g.t.Helper()
	tree := g.tree()
	at := slices.IndexFunc(tree, func(p protocol.ChatTreePlace) bool { return p.Said == words })
	if at < 0 {
		g.t.Fatalf("the tree is %s, want a place that says %q", treeTexts(tree), words)
	}
	return tree[at].Entry
}

// from is a message that goes on from the one that says words, or from the start of the chat when that is empty.
func (g *goingBack) from(words, next string) protocol.ChatSendMessage {
	g.t.Helper()
	place := 0
	if words != "" {
		place = g.place(words)
	}
	return protocol.ChatSendMessage{Text: next, Place: &place}
}

func (g *goingBack) branch(words string) []chatRow {
	g.t.Helper()
	return readChatRows(g.t, g.app, protocol.ChatRowsMessage{SessionID: g.session, Place: new(g.place(words)), From: new(1)}).Rows
}

// treeTexts are the places as "words after the words before them", with why one does not go on.
func treeTexts(tree []protocol.ChatTreePlace) string {
	said := map[int]string{0: "the start"}
	var texts []string
	for _, p := range tree {
		said[p.Entry] = p.Said
		text := p.Said + " after " + said[p.After]
		if !p.GoesOn {
			text += fmt.Sprintf(" (%s)", protocol.Deref(p.WhyNot))
		}
		texts = append(texts, text)
	}
	return strings.Join(texts, " | ")
}

func (g *goingBack) requireTree(when, want string) {
	g.t.Helper()
	if got := treeTexts(g.tree()); got != want {
		g.t.Fatalf("%s the tree is %q, want %q", when, got, want)
	}
}

func TestAClaudeChatKeepsEveryBranchAndGoesOnInAnyOfThem(t *testing.T) {
	inSessions(t)
	_, g := claudeChatThatGoesBack(t)
	first := g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
	screen.next()
	entries := map[string]int64{}
	for _, words := range []string{"first", "second", "third"} {
		entries[words] = g.find(words).Entry
	}
	if state := screen.state(); protocol.Deref(state.Place) != int(entries["third"]) || protocol.Deref(state.Branches) != 1 {
		t.Fatalf("the state is %+v, want the third message as its place and 1 branch", state)
	}

	task := g.says(g.from("first", "another way"), "four")
	requireRemembers(t, "after an earlier message", task, "user: first", "assistant: one")
	if task.Session == first.Session {
		t.Fatalf("the branch went on inside session %s, want a copy of it, which leaves the other branch whole", first.Session)
	}
	rows := g.rows()
	requireRows(t, "on the new branch", rows, "user: first | assistant: one | user: another way | assistant: four")
	if want := []int{int(entries["second"]), int(g.find("another way").Entry)}; !slices.Equal(rows[2].Versions, want) {
		t.Fatalf("the message that began the branch has versions %v, want %v", rows[2].Versions, want)
	}
	screen.awaitRow(func(r chatRow) bool { return r.Tag == "assistant" && r.Text == "four" })
	requireRows(t, "on a screen that was open", drawnRows(slices.Clone(screen.rows)), backTexts(rows))
	left := g.branch("third")
	requireRows(t, "on the branch that was left", left, "user: first | assistant: one | user: second | assistant: two | user: third | assistant: three")
	for _, row := range left {
		if want, is := entries[row.Text]; is && row.Entry != want {
			t.Fatalf("%q is entry %d now, want %d as before", row.Text, row.Entry, want)
		}
	}
	requireRows(t, "up to an earlier message of that branch", g.branch("second"), "user: first | assistant: one | user: second | assistant: two")

	task = g.says(g.from("third", "and now?"), "five")
	requireRemembers(t, "on the branch that was left", task, "user: first", "assistant: one", "user: second", "assistant: two", "user: third", "assistant: three")
	if task.Session != first.Session {
		t.Fatalf("the branch that was left went on in session %s, want its own %s", task.Session, first.Session)
	}
	task = g.says(g.from("another way", "on we go"), "six")
	requireRemembers(t, "on the other branch", task, "user: first", "assistant: one", "user: another way", "assistant: four")

	task = g.says(g.from("", "from the start"), "seven")
	requireRemembers(t, "before the first message", task)
	requireRows(t, "from the start", g.rows(), "user: from the start | assistant: seven")
	g.requireTree("at last", "first after the start | second after first | third after second | another way after first | and now? after third | on we go after another way | from the start after the start")
	state := screen.awaitState(func(s protocol.ChatState) bool { return protocol.Deref(s.Branches) == 3 })
	if protocol.Deref(state.Place) != g.place("from the start") {
		t.Fatalf("the state is %+v, want the newest message as its place", state)
	}

	back := protocol.ChatSendMessage{Text: "again", BackTo: new(int(entries["first"]))}
	requireRefused(t, "a client that does not know branches", g.send(back), "This chat keeps every branch now. Update attn on this device to go back to an earlier message.")
}

func TestABranchBeginsOnlyWhileNothingRuns(t *testing.T) {
	inSessions(t)
	_, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	mark := len(g.app.Log())
	requireTalked(t, "a message", g.send(protocol.ChatSendMessage{Text: "third"}))
	task := g.w.HeadlessTask()
	branch := g.from("first", "another way")
	if r := g.send(branch); r.Success {
		t.Fatal("a branch began while a run worked")
	}
	task.Answer("three")
	turnEnded(g.app, string(g.session), mark)
	requireRows(t, "after the refusal", g.rows(), "user: first | assistant: one | user: second | assistant: two | user: third | assistant: three")
	g.says(branch, "four")
	requireRows(t, "after the same message once the run ended", g.rows(), "user: first | assistant: one | user: another way | assistant: four")
}

func TestABranchOfAnAgentThatSpeaksACPGoesOnWhereTheAgentKeepsIt(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			inSessions(t)
			w, g := acpChatThatGoesBack(t, h)
			for _, words := range []string{"first", "second", "third"} {
				g.acpReads(w, protocol.ChatSendMessage{Text: words})
			}
			read := g.acpReads(w, g.from("first", "another way"))
			requireACPRead(t, "on a new branch", read, "another way", "user: first", "assistant: you said: first")
			requireRows(t, "on the branch that was left", g.branch("third"), "user: first | assistant: you said: first | user: second | assistant: you said: second | user: third | assistant: you said: third")

			back := g.from("third", "and now?")
			if h == fakeagent.Codex {
				const why = "Codex no longer holds this branch, so you can only read it."
				requireRefused(t, "a message on the branch that Codex rewound", g.send(back), why)
				g.requireTree("after Codex rewound its session", "first after the start | second after first ("+why+") | third after second ("+why+") | another way after first")
				read = g.acpReads(w, protocol.ChatSendMessage{Text: "on we go"})
				requireACPRead(t, "after the refusal", read, "on we go", "user: first", "assistant: you said: first", "user: another way", "assistant: you said: another way")
				return
			}
			read = g.acpReads(w, back)
			requireACPRead(t, "on the branch that was left", read, "and now?", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third")
			read = g.acpReads(w, g.from("another way", "on we go"))
			requireACPRead(t, "on the other branch", read, "on we go", "user: first", "assistant: you said: first", "user: another way", "assistant: you said: another way")
			read = g.acpReads(w, g.from("second", "third again"))
			requireACPRead(t, "in the middle of a branch that was left", read, "third again", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second")
			requireRows(t, "on the branch that it was in the middle of", g.branch("and now?"), "user: first | assistant: you said: first | user: second | assistant: you said: second | user: third | assistant: you said: third | user: and now? | assistant: you said: and now?")
			read = g.acpReads(w, g.from("and now?", "still here"))
			requireACPRead(t, "on that branch", read, "still here", "user: first", "assistant: you said: first", "user: second", "assistant: you said: second", "user: third", "assistant: you said: third", "user: and now?", "assistant: you said: and now?")
		})
	}
}

func TestAChatWhoseAgentRefusesToBranchStaysWhereItWas(t *testing.T) {
	for _, h := range []fakeagent.Harness{fakeagent.Codex, fakeagent.OpenCode, fakeagent.Pi} {
		t.Run(string(h), func(t *testing.T) {
			inSessions(t)
			w, g := acpChatThatGoesBack(t, h)
			for _, words := range []string{"first", "second", "lose"} {
				g.acpReads(w, protocol.ChatSendMessage{Text: words})
			}
			before, tree := backTexts(g.rows()), treeTexts(g.tree())
			screen := watchChat(t, g.app, string(g.session), "screen-1", nil)
			branch := g.from("first", "another way")
			branch.RequestID = "branch-1"
			requireTalked(t, "a branch", g.send(branch))
			stayed := screen.awaitRow(func(r chatRow) bool { return r.RequestID == "branch-1" })
			if !strings.HasPrefix(stayed.Text, "The chat did not go on from there: ") || len(stayed.Withdrawn) != 1 || stayed.Withdrawn[0].Text != "another way" {
				t.Fatalf("the refused branch shows as %+v, want a notice that says why and returns the words", stayed)
			}
			requireRows(t, "after the refused branch", g.rows()[:len(g.rows())-1], before)
			g.requireTree("after the refused branch", tree)
			read := g.acpReads(w, protocol.ChatSendMessage{Text: "go on"})
			requireACPRead(t, "after the refused branch", read, "go on", "assistant: lost")
		})
	}
}

func TestTheBranchesOfAnAttnxChatShareOneSession(t *testing.T) {
	inSessions(t)
	w, g := attnxChatThatGoesBack(t)
	knows := func(message protocol.ChatSendMessage, want string) {
		t.Helper()
		if got := g.attnxSays(message).Text; got != "I know: "+want {
			t.Fatalf("attnx said %q, want it to know %q", got, want)
		}
	}
	for _, words := range []string{"first", "second", "third"} {
		g.attnxSays(protocol.ChatSendMessage{Text: words})
	}
	session := w.AwaitACPRead(fakeagent.AttnxOpen).Session
	g.attnxSays(g.from("first", "another way"))
	if open := w.AwaitACPRead(fakeagent.AttnxOpen); open.Session != session {
		t.Fatalf("the branch is in the file %s, want it to stay in %s, which has the provider's cache", open.Session, session)
	}
	knows(protocol.ChatSendMessage{Text: "recall"}, "first, another way")
	knows(g.from("third", "recall"), "first, second, third")
	reloadChat(t, g.app, string(g.session))
	knows(g.from("another way", "recall"), "first, another way")
}

func TestASummaryOfTheBranchThatIsLeftGoesWithTheMessageThatLeavesIt(t *testing.T) {
	inSessions(t)
	w, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	g.says(protocol.ChatSendMessage{Text: "third"}, "three")
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "note-1", SessionID: g.session, Place: new(g.place("first"))})
	question := g.questioned()
	if !strings.Contains(question.Prompt, "my last 2 messages") {
		t.Fatalf("Claude was asked %q, want the two messages that the branch leaves", question.Prompt)
	}
	question.Answer("Two was tried.")
	if r := g.result("note-1"); !r.Success || protocol.Deref(r.Note) != "Two was tried." {
		t.Fatalf("the summary came as %+v", r)
	}
	branch := g.from("first", "another way")
	branch.Note = new("Two failed, says the user.")
	mark := len(g.app.Log())
	requireTalked(t, "a branch with a summary", g.send(branch))
	task := w.HeadlessTask()
	if !strings.Contains(task.Prompt, "Two failed, says the user.") || !strings.HasSuffix(task.Prompt, "\n\nanother way") {
		t.Fatalf("Claude read %q, want the summary and then the words", task.Prompt)
	}
	task.Answer("four")
	turnEnded(g.app, string(g.session), mark)
	if row := g.find("another way"); row.Note != "Two failed, says the user." {
		t.Fatalf("the message that began the branch is %+v, want it to say what Claude was told", row)
	}
	g.says(g.from("third", "and now?"), "five")
	g.says(g.from("another way", "on we go"), "six")
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "note-2", SessionID: g.session, BackTo: new(g.place("first"))})
	g.requireNoSummary("note-2", "This chat keeps every branch now. Update attn on this device to go back to an earlier message.")
	stays := protocol.ChatSendMessage{Text: "more", Place: new(g.place("on we go")), Note: new("nothing left")}
	if r := g.send(stays); r.Success {
		t.Fatal("a summary went with a message that leaves nothing")
	}
}

func TestAChatWithoutBranchesRefusesAPlace(t *testing.T) {
	_, g := claudeChatThatGoesBack(t)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	first := new(int(g.find("first").Entry))
	g.app.Send(protocol.ChatNoteMessage{Cmd: protocol.CmdChatNote, RequestID: "note-1", SessionID: g.session, Place: first})
	g.requireNoSummary("note-1", "this chat has no branches")
	requireRefused(t, "a message from a place", g.send(protocol.ChatSendMessage{Text: "another way", Place: first}), "this chat has no branches")
}

func (g *goingBack) filesOf(place, restored *int) protocol.ChatPointFiles {
	g.t.Helper()
	request := uuid.NewString()
	return readPage[protocol.ChatPointFiles](g, request, protocol.ChatPointFilesMessage{Cmd: protocol.CmdChatPointFiles, RequestID: request, SessionID: g.session, Place: place, Restored: restored})
}

func (g *goingBack) fileDiff(path string, place, restored *int) protocol.ChatFileDiff {
	g.t.Helper()
	request := uuid.NewString()
	return readPage[protocol.ChatFileDiff](g, request, protocol.ChatFileDiffMessage{Cmd: protocol.CmdChatFileDiff, RequestID: request, SessionID: g.session, Path: path, Place: place, Restored: restored})
}

func fileTexts(files protocol.ChatPointFiles) string {
	var texts []string
	for _, f := range files.Files {
		text := fmt.Sprintf("%s +%d -%d", f.Path, f.Added, f.Removed)
		if f.How != nil {
			text += " " + string(*f.How)
		}
		texts = append(texts, text)
	}
	return fmt.Sprintf("%d changes, +%d -%d, %d commits: %s", files.Changes, files.Added, files.Removed, protocol.Deref(files.Commits), strings.Join(texts, ", "))
}

func TestEachPlaceKeepsItsFilesAndABranchTakesThemBackWhenAsked(t *testing.T) {
	inSessions(t)
	_, g, folder := chatInACheckout(t)
	start := folder.files()
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	folder.write("a", "a, by the first run\n")
	atFirst := folder.files()
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the second run\n")
	folder.write("new/file", "new\n")
	folder.write("picture", "\x00\x01")
	folder.write("long", strings.Repeat("a line\n", 10_001))
	folder.remove("lib")
	folder.git("add", "-A")
	folder.git("commit", "-qm", "the agent's")
	atSecond := folder.files()

	first := new(g.place("first"))
	const would = "5 changes, +2 -10003, 1 commits: a +1 -1, lib/b +1 -0 comes_back, long +0 -10001 goes_away, new/file +0 -1 goes_away, picture +0 -0 goes_away"
	if got := fileTexts(g.filesOf(first, nil)); got != would {
		t.Fatalf("going on from the first message would give %q, want %q", got, would)
	}
	if got := g.fileDiff("a", first, nil); protocol.Deref(got.Patch) != "@@ -1 +1 @@\n-a, by the second run\n+a, by the first run" {
		t.Fatalf("the change of a file is %+v", got)
	}
	if got := g.fileDiff("picture", first, nil); !protocol.Deref(got.Binary) || got.Patch != nil {
		t.Fatalf("the change of a picture is %+v, want it called binary", got)
	}
	if got := g.fileDiff("long", first, nil); !protocol.Deref(got.TooLong) || got.Patch != nil {
		t.Fatalf("a change of 10,001 lines is %+v, want it called too long", got)
	}

	branch := g.from("first", "another way")
	branch.RestoreFiles = new(true)
	mark := len(g.app.Log())
	requireTalked(t, "a branch with the files", g.send(branch))
	task := g.w.HeadlessTask()
	if !strings.Contains(task.Prompt, "The files went back too") {
		t.Fatalf("Claude read %q, want it told that the files went back", task.Prompt)
	}
	folder.requireFiles("on the new branch", atFirst)
	task.Answer("three")
	turnEnded(g.app, string(g.session), mark)
	row := g.find("another way")
	if row.Restored == nil || row.Restored.Changes != 5 || row.Restored.After != *first {
		t.Fatalf("the message that took the files back is %+v, want 5 changes and the place they are of", row)
	}
	folder.write("a", "a, by the third run\n")
	atThird := folder.files()
	did := new(int(row.Entry))
	const done = "5 changes, +2 -10003, 0 commits: a +1 -1, lib/b +1 -0 comes_back, long +0 -10001 goes_away, new/file +0 -1 goes_away, picture +0 -0 goes_away"
	if got := fileTexts(g.filesOf(nil, did)); got != done {
		t.Fatalf("later the message says that it did %q, want %q", got, done)
	}
	if got := g.fileDiff("a", nil, did); protocol.Deref(got.Patch) != "@@ -1 +1 @@\n-a, by the second run\n+a, by the first run" {
		t.Fatalf("later the change of a file is %+v", got)
	}

	again := g.from("second", "and now?")
	again.RestoreFiles = new(true)
	mark = len(g.app.Log())
	requireTalked(t, "the branch that was left, with its files", g.send(again))
	task = g.w.HeadlessTask()
	folder.requireFiles("on the branch that was left", atSecond)
	task.Answer("four")
	turnEnded(g.app, string(g.session), mark)

	mark = len(g.app.Log())
	stays := g.from("another way", "without the files")
	requireTalked(t, "a branch without the files", g.send(stays))
	task = g.w.HeadlessTask()
	if !strings.Contains(task.Prompt, "The files did not go back") {
		t.Fatalf("Claude read %q, want it told that the files are not those of the branch", task.Prompt)
	}
	folder.requireFiles("on a branch that did not ask for its files", atSecond)
	task.Answer("five")
	turnEnded(g.app, string(g.session), mark)

	back := g.from("another way", "the third again")
	back.RestoreFiles = new(true)
	mark = len(g.app.Log())
	requireTalked(t, "a second branch after one place", g.send(back))
	g.w.HeadlessTask().Answer("six")
	turnEnded(g.app, string(g.session), mark)
	folder.requireFiles("of a place that the chat went on from twice", atThird)

	fresh := g.from("", "from the start")
	fresh.RestoreFiles = new(true)
	mark = len(g.app.Log())
	requireTalked(t, "a branch from the start with the files", g.send(fresh))
	g.w.HeadlessTask().Answer("seven")
	turnEnded(g.app, string(g.session), mark)
	folder.requireFiles("from the start", start)
}

func TestAPlaceNeverKeepsTheFilesOfAnotherBranch(t *testing.T) {
	inSessions(t)
	_, g, folder := chatInACheckout(t)
	setSetting(t, g.app, "chat_go_back_enabled", "false")
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by the second run\n")
	setSetting(t, g.app, "chat_go_back_enabled", "true")

	first := g.place("first")
	g.says(g.from("first", "another way"), "three")
	g.says(protocol.ChatSendMessage{Text: "on we go"}, "four")
	files := protocol.ChatPointFilesMessage{Cmd: protocol.CmdChatPointFiles, RequestID: "files-1", SessionID: g.session, Place: &first}
	if page, failure := testworld.ChatPage(g.app, "files-1", files); failure == "" {
		t.Fatalf("the first message has the files %s, want none, because attn kept no copy when the chat moved on from it", page)
	}
	if got := fileTexts(g.filesOf(new(g.place("another way")), nil)); got != "0 changes, +0 -0, 0 commits: " {
		t.Fatalf("the message after it has the files %q, want those of now", got)
	}
}

func TestAPhoneReadsTheTreeAndGoesOnFromAnyPlace(t *testing.T) {
	inSessions(t)
	w, app := phoneWorld(t, fakeagent.Claude)
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	session := string(g.session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	var tree protocol.ChatTree
	phone.readPage(homegateway.HomeGatewayChatTree{Cmd: "chat_tree", RequestID: "tree-1", SessionID: session}, "tree-1", &tree)
	if got := treeTexts(tree.Places); got != "first after the start | second after first" {
		t.Fatalf("on the phone the tree is %q", got)
	}

	first := tree.Places[0].Entry
	branch := homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "branch-1", SessionID: session, Text: "another way", Place: &first}
	mark := len(app.Log())
	phone.send(branch)
	task := w.HeadlessTask()
	requireRemembers(t, "after a phone went on from the first message", task, "user: first", "assistant: one")
	phone.leave()
	phone = phone.back()
	requireSubmitted(t, "the message whose reply was lost, sent again", phone.submit(branch))
	task.Answer("three")
	turnEnded(app, session, mark)
	requireRows(t, "after a phone sent one message twice", drawnRows(phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session}).Rows), "user: first | assistant: one | user: another way | assistant: three")
	second := tree.Places[1].Entry
	left := drawnRows(phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session, From: new(1), Place: &second}).Rows)
	requireRows(t, "on the branch that was left, on the phone,", left, "user: first | assistant: one | user: second | assistant: two")

	old := phone.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "back-1", SessionID: session, Text: "again", BackTo: &first})
	if old.Delivered || !strings.Contains(protocol.Deref(old.Message), "Update attn on this device") {
		t.Fatalf("a phone that does not know branches is answered %+v, want it told to update", old)
	}
}

func TestAPhoneOfAPI45GetsAnAnswerFromAChatWithBranches(t *testing.T) {
	inSessions(t)
	w, app := phoneWorld(t, fakeagent.Claude)
	folder := newCheckoutFolder(t, w.Path("shop"))
	g := newGoingBack(t, w, app, claudeChatFake().idle(t, w, app))
	session := string(g.session)
	g.says(protocol.ChatSendMessage{Text: "first"}, "one")
	g.says(protocol.ChatSendMessage{Text: "second"}, "two")
	folder.write("a", "a, by hand\n")
	first, second := g.place("first"), g.place("second")
	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomedAPI(45)

	phone.send(homegateway.HomeGatewayChatNote{Cmd: "chat_note", RequestID: "note-both", SessionID: session, BackTo: second, Place: &first})
	g.questioned().Answer("Two was tried.")
	var r homegateway.HomeGatewayChatResult
	if phone.next("chat_result", &r); r.RequestID != "note-both" || r.Error != nil || protocol.Deref(r.Note) != "Two was tried." {
		t.Fatalf("a summary asked for by both names reached the phone as %+v", r)
	}
	var files protocol.ChatPointFiles
	phone.readPage(homegateway.HomeGatewayChatPointFiles{Cmd: "chat_point_files", RequestID: "files-both", SessionID: session, BackTo: second, Place: &first}, "files-both", &files)
	if files.Changes != 1 {
		t.Fatalf("files asked for by both names reached the phone as %+v, want the 1 change since the first message", files)
	}

	for request, asked := range map[string]any{
		"note-old":  homegateway.HomeGatewayChatNote{Cmd: "chat_note", RequestID: "note-old", SessionID: session, BackTo: second},
		"files-old": homegateway.HomeGatewayChatPointFiles{Cmd: "chat_point_files", RequestID: "files-old", SessionID: session, BackTo: second},
	} {
		phone.send(asked)
		var r homegateway.HomeGatewayChatResult
		if phone.next("chat_result", &r); r.RequestID != request || protocol.Deref(r.Error) != "This chat keeps every branch now. Update attn on this device to go back to an earlier message." {
			t.Errorf("%s with back_to alone is answered %+v, want the phone told to update", request, r)
		}
	}
}
