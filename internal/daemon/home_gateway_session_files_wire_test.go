package daemon_test

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func shownBySession(session string) homegateway.HomeGatewayFileShownBy {
	return homegateway.HomeGatewayFileShownBy{SessionID: &session}
}

func (p *testPhone) listsFilesOf(session string) homegateway.HomeGatewaySessionFilesResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewaySessionFiles{Cmd: "session_files", RequestID: request, SessionID: session})
	var result homegateway.HomeGatewaySessionFilesResult
	p.answered(request, []string{"session_files_result"}, &result)
	return result
}

func requireFilesOf(t *testing.T, phone *testPhone, session string, want map[string]homegateway.HomeGatewaySessionFileUse) {
	t.Helper()
	listed := phone.listsFilesOf(session)
	if listed.Error != nil || listed.More {
		t.Fatalf("the files of the session = %+v (error %q)", listed, protocol.Deref(listed.Error))
	}
	got := map[string]homegateway.HomeGatewaySessionFileUse{}
	for _, file := range listed.Files {
		rel, err := filepath.Rel(listed.Folder, file.Path)
		if err != nil {
			t.Fatal(err)
		}
		got[rel] = file.How
	}
	for path, how := range want {
		if got[path] != how {
			t.Errorf("%s is listed as %q, want %q", path, got[path], how)
		}
	}
	if len(got) != len(want) {
		t.Errorf("the phone lists %v, want %v", got, want)
	}
}

func (p *testPhone) readsSessionComments(session, path string) homegateway.HomeGatewayFileCommentsResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayFileComments{Cmd: "file_comments", RequestID: request, ShownBy: shownBySession(session), Target: path})
	var result homegateway.HomeGatewayFileCommentsResult
	p.answered(request, []string{"file_comments_result"}, &result)
	return result
}

func (p *testPhone) commentsOnSessionFile(session, id, path, text, passage string) homegateway.HomeGatewayFileCommentResult {
	p.t.Helper()
	request := uuid.NewString()
	comment := homegateway.HomeGatewayFileCommentCommand{Cmd: "file_comment", RequestID: request, ID: id, ShownBy: shownBySession(session), Target: path, Text: text}
	if passage != "" {
		comment.Passage, comment.IsPassageUnique = &passage, protocol.Ptr(true)
	}
	p.send(comment)
	var result homegateway.HomeGatewayFileCommentResult
	p.answered(request, []string{"file_comment_result"}, &result)
	return result
}

func awaitIdle(app *testworld.Peer, mark int, session protocol.SessionID) {
	testworld.AwaitSince(app, mark, protocol.EventSessionStateChanged, func(m protocol.SessionStateChangedMessage) bool {
		return m.Session.ID == session && m.Session.State == protocol.SessionStateIdle
	})
}

func TestAPhoneListsAndOpensTheFilesThatASessionShowedAndNoOthers(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	elsewhere := createProfile(app, "Elsewhere")
	shop, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	long := "docs/a-plan-with-a-name-that-a-narrow-box-breaks.md"
	for _, name := range []string{"shown.md", "src/main.go", long, "users-own.md", "unsaid.txt", "sent.md", ".env", "private/.keys/key.txt"} {
		writeFileAt(t, filepath.Join(shop, name), []byte("# "+name+"\n\nOne line.\n"))
	}
	away := t.TempDir()
	writeFileAt(t, filepath.Join(away, "taxes.csv"), []byte("theirs"))
	for link, to := range map[string]string{
		"harmless.txt": filepath.Join(shop, ".env"), "folder": filepath.Join(shop, "private/.keys"), "alias.md": filepath.Join(shop, "shown.md"),
		"report.csv": filepath.Join(away, "taxes.csv"), "data": away,
	} {
		if err := os.Symlink(to, filepath.Join(shop, link)); err != nil {
			t.Fatal(err)
		}
	}
	theirs := w.Path("their-notebook/secret.md")
	writeFileAt(t, theirs, []byte("theirs"))
	setSetting(t, w.TrustedApp(string(elsewhere.ID)), "notebook.root", filepath.Dir(theirs))

	session := w.Spawn(app, fakeagent.Claude, shop)
	agent := w.Launched(session)
	id := protocol.SessionID(session)
	opened := protocol.Ptr("the user's own")
	testworld.Request(app, protocol.OpenMarkdownMessage{Cmd: protocol.CmdOpenMarkdown, Path: filepath.Join(shop, "users-own.md"), RequestID: opened},
		protocol.EventOpenMarkdownResult, func(m protocol.OpenMarkdownResultMessage) bool { return protocol.Deref(m.RequestID) == *opened })
	if err := cli.RunCommand("open", id, command.OpenArgs{Path: filepath.Join(shop, "shown.md")}, &protocol.OpenResult{}); err != nil {
		t.Fatal(err)
	}
	if err := cli.OpenSentFiles(id, []string{filepath.Join(shop, "sent.md")}); err != nil {
		t.Fatal(err)
	}
	var appended protocol.JournalAppendResult
	if err := cli.RunCommand("journal append", id, map[string]any{"text": "Read the shop."}, &appended); err != nil {
		t.Fatal(err)
	}
	journal, err := filepath.Rel(shop, filepath.Join(fsNotebookRoot(t, w), appended.RelPath))
	if err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	agent.Input("go on")
	agent.Prompted()
	agent.Reply("I read src/main.go:12, .env, harmless.txt, folder/key.txt, report.csv, data/taxes.csv, alias.md, gone.txt and " + theirs + ".\n" +
		"  docs/a-plan-with-a-name-that\n  -a-narrow-box-breaks.md\n<!-- attn:state=idle -->")
	awaitIdle(app, mark, id)

	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	files := map[string]homegateway.HomeGatewaySessionFileUse{
		"sent.md":     homegateway.HomeGatewaySessionFileUseShown,
		"shown.md":    homegateway.HomeGatewaySessionFileUseShown,
		journal:       homegateway.HomeGatewaySessionFileUseEdited,
		"src/main.go": homegateway.HomeGatewaySessionFileUseNamed,
		"alias.md":    homegateway.HomeGatewaySessionFileUseNamed,
		long:          homegateway.HomeGatewaySessionFileUseNamed,
	}
	requireFilesOf(t, phone, session, files)
	var latest []string
	for _, file := range phone.listsFilesOf(session).Files {
		if file.How != homegateway.HomeGatewaySessionFileUseNamed {
			latest = append(latest, file.Path)
		}
	}
	if want := []string{filepath.Join(shop, journal), filepath.Join(shop, "sent.md"), filepath.Join(shop, "shown.md")}; !slices.Equal(latest, want) {
		t.Errorf("the session's own files are listed as %q, want the latest first: %q", latest, want)
	}
	for name := range files {
		path := filepath.Join(shop, name)
		file := phone.opensFile(shownBySession(session), path)
		if protocol.Deref(file.SessionPath) != path {
			t.Errorf("%s opened with session_path %q", name, protocol.Deref(file.SessionPath))
		}
		content, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		requireReads(t, phone, file, content)
	}
	for _, name := range []string{"unsaid.txt", "users-own.md", ".env", "harmless.txt", "folder/key.txt", "report.csv", "data/taxes.csv", "docs/../src/main.go"} {
		phone.refusedFile("a file that the session does not show a phone", shownBySession(session), shop+"/"+name)
	}
	if why := phone.refusedFile("a note of another profile", shownBySession(session), theirs); !strings.Contains(why, "another profile's Notebook") {
		t.Errorf("a note of another profile is refused with %q", why)
	}
	other := w.Spawn(app, fakeagent.Claude, shop)
	w.Launched(other)
	phone.refusedFile("another session's file", shownBySession(other), filepath.Join(shop, "shown.md"))
	stranger, _ := welcomedPhone(t, w, string(elsewhere.ID))
	if listed := stranger.listsFilesOf(session); listed.Error == nil {
		t.Errorf("a phone of another profile lists %+v", listed)
	}
	stranger.refusedFile("a file of another profile's session", shownBySession(session), filepath.Join(shop, "shown.md"))
}

func TestAPhonesCommentOnASessionsFileReachesThatSession(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	setSetting(t, app, "phone_access_enabled", "true")
	shop, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	plan, notes := filepath.Join(shop, "plan.md"), filepath.Join(shop, "notes.txt")
	writeFileAt(t, plan, []byte("# Plan\r\n\r\nRetry twice.\r\n"))
	writeFileAt(t, notes, []byte("One line.\n"))
	writeFileAt(t, filepath.Join(shop, "other.md"), []byte("Not shown.\n"))
	session := w.Spawn(app, fakeagent.Claude, shop)
	agent := w.Launched(session)
	id := protocol.SessionID(session)
	if err := cli.RunCommand("open", id, command.OpenArgs{Path: plan}, &protocol.OpenResult{}); err != nil {
		t.Fatal(err)
	}
	before, err := os.Stat(plan)
	if err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	agent.Input("wait")
	agent.Prompted()
	agent.Reply("See notes.txt. <!-- attn:state=idle -->")
	awaitIdle(app, mark, id)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	requireFilesOf(t, phone, session, map[string]homegateway.HomeGatewaySessionFileUse{
		"plan.md": homegateway.HomeGatewaySessionFileUseShown, "notes.txt": homegateway.HomeGatewaySessionFileUseNamed,
	})

	onPlan := phone.commentsOnSessionFile(session, "c-1", plan, "Why not three times?", "Retry twice.")
	if onPlan.Error != nil || len(onPlan.SentTo) != 1 || !onPlan.IsOnFile || !onPlan.IsOnPassage {
		t.Fatalf("a comment on a passage = %+v (error %q)", onPlan, protocol.Deref(onPlan.Error))
	}
	if told := agent.Prompted(); !strings.Contains(told, "Why not three times?") || !strings.Contains(told, "> Retry twice.") || !strings.Contains(told, plan) {
		t.Fatalf("the session was told %q", told)
	}
	agent.Reply("Read. <!-- attn:state=idle -->")
	var threads protocol.DocThreadsResult
	if err := cli.RunCommand("doc threads", id, map[string]any{"path": plan}, &threads); err != nil || len(threads.Threads) != 1 {
		t.Fatalf("the session reads the threads %+v: %v", threads.Threads, err)
	}
	onNotes := phone.commentsOnSessionFile(session, "c-2", notes, "One line is enough.", "")
	if onNotes.Error != nil || onNotes.IsOnFile || !slices.Equal(onNotes.SentTo, onPlan.SentTo) {
		t.Fatalf("a comment on a plain file = %+v (error %q), want it only with the session", onNotes, protocol.Deref(onNotes.Error))
	}
	if told := agent.Prompted(); !strings.Contains(told, "One line is enough.") {
		t.Fatalf("the session was told %q", told)
	}
	after, err := os.Stat(plan)
	if err != nil {
		t.Fatal(err)
	}
	if content, err := os.ReadFile(plan); err != nil || string(content) != "# Plan\r\n\r\nRetry twice.\r\n" || !after.ModTime().Equal(before.ModTime()) {
		t.Fatalf("a comment changed the file to %q (%v)", content, err)
	}
	if refused := phone.commentsOnSessionFile(session, "c-3", filepath.Join(shop, "other.md"), "Which?", ""); refused.Error == nil || !strings.Contains(*refused.Error, "has not shown or named") {
		t.Fatalf("a comment on a file that the session has not shown was taken: %+v", refused)
	}
	if err := cli.Unregister(id); err != nil {
		t.Fatal(err)
	}
	if refused := phone.commentsOnSessionFile(session, "c-4", plan, "Too late?", ""); refused.Error == nil || !strings.Contains(*refused.Error, "closed") {
		t.Fatalf("a comment for a closed session = %+v (error %q), want it refused", refused, protocol.Deref(refused.Error))
	}
	shell := w.Spawn(app, shellHarness, shop)
	if err := cli.OpenSentFiles(protocol.SessionID(shell), []string{plan}); err != nil {
		t.Fatal(err)
	}
	if read := phone.readsSessionComments(shell, plan); read.Error != nil || read.NoReceiver == nil || !strings.Contains(*read.NoReceiver, "shell") || len(read.GoesTo) != 0 {
		t.Fatalf("comments on a shell session's file = %+v (no_receiver %q), want no_receiver naming shell", read, protocol.Deref(read.NoReceiver))
	}
	if refused := phone.commentsOnSessionFile(shell, "c-5", plan, "No agent here.", ""); refused.Error == nil || !strings.Contains(*refused.Error, "shell") || len(refused.SentTo) != 0 || refused.IsOnFile {
		t.Fatalf("a comment for a shell session = %+v (error %q), want it refused", refused, protocol.Deref(refused.Error))
	}
}

func TestAPhoneListsTheFilesThatAChatNamesAndCommentsOnALinkedOne(t *testing.T) {
	w, app := phoneWorld(t, fakeagent.Claude)
	turnChatsOn(t, app, fakeagent.Claude)
	shop, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	session := w.Spawn(app, fakeagent.Claude, shop, inChat)
	testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
	for _, name := range []string{"linked.md", "docs/written.md", "typed.txt"} {
		writeFileAt(t, filepath.Join(shop, name), []byte(name))
	}
	away := filepath.Join(t.TempDir(), "away.txt")
	writeFileAt(t, away, []byte("theirs"))
	if err := os.Symlink(away, filepath.Join(shop, "out.txt")); err != nil {
		t.Fatal(err)
	}
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	mark := len(app.Log())
	requireTalked(t, "first", talkToChat(app, "first", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "first", SessionID: protocol.SessionID(session), Text: "read typed.txt"}))
	w.HeadlessTask().Answer("See [it](linked.md), [that](out.txt) and `docs/written.md`.")
	turnEnded(app, session, mark)
	requireFilesOf(t, phone, session, map[string]homegateway.HomeGatewaySessionFileUse{
		"linked.md":       homegateway.HomeGatewaySessionFileUseNamed,
		"docs/written.md": homegateway.HomeGatewaySessionFileUseNamed,
	})
	var said string
	for _, row := range phone.readChat(homegateway.HomeGatewayChatRows{SessionID: session}).Rows {
		if row.Tag == "assistant" {
			said = row.ID
		}
	}
	linked := phone.opensFile(shownByMessage(session, said), "linked.md")
	if protocol.Deref(linked.SessionPath) != filepath.Join(shop, "linked.md") {
		t.Fatalf("a linked file opened with session_path %q", protocol.Deref(linked.SessionPath))
	}
	if out := phone.opensFile(shownByMessage(session, said), "out.txt"); out.SessionPath != nil {
		t.Errorf("a linked file outside the session's folder takes comments as %q", *out.SessionPath)
	}
	if refused := phone.commentsOnSessionFile(session, "c-0", filepath.Join(shop, "out.txt"), "Whose?", ""); refused.Error == nil {
		t.Errorf("a comment on a link out of the session's folder was taken: %+v", refused)
	}
	if on := phone.commentsOnSessionFile(session, "c-1", *linked.SessionPath, "Good.", ""); on.Error != nil || !on.IsOnFile {
		t.Fatalf("a comment on a linked file = %+v (error %q)", on, protocol.Deref(on.Error))
	}
	w.HeadlessTask().Answer("Thanks.")
}
