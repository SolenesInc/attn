package daemon_test

import (
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) comments(comment homegateway.HomeGatewayFileCommentCommand) homegateway.HomeGatewayFileCommentResult {
	p.t.Helper()
	comment.Cmd, comment.RequestID, comment.ShownBy = "file_comment", uuid.NewString(), shownByNote("")
	p.send(comment)
	var result homegateway.HomeGatewayFileCommentResult
	p.answered(comment.RequestID, []string{"file_comment_result"}, &result)
	return result
}

func (p *testPhone) readsComments(note string) homegateway.HomeGatewayFileCommentsResult {
	p.t.Helper()
	request := uuid.NewString()
	p.send(homegateway.HomeGatewayFileComments{Cmd: "file_comments", RequestID: request, ShownBy: shownByNote(""), Target: note})
	var result homegateway.HomeGatewayFileCommentsResult
	p.answered(request, []string{"file_comments_result"}, &result)
	return result
}

func onPassage(id, note, text, passage string) homegateway.HomeGatewayFileCommentCommand {
	return homegateway.HomeGatewayFileCommentCommand{ID: id, Target: note, Text: text, Passage: &passage, IsPassageUnique: protocol.Ptr(true)}
}

func requireSentToChief(t *testing.T, what string, result homegateway.HomeGatewayFileCommentResult, isOnPassage bool) {
	t.Helper()
	if result.Error != nil || !slices.Equal(result.SentTo, []string{"Chief"}) || !result.IsOnFile || result.IsOnPassage != isOnPassage {
		t.Fatalf("%s = %+v (error %q), want it sent to the Chief with is_on_passage=%v", what, result, protocol.Deref(result.Error), isOnPassage)
	}
}

func TestAPhonesCommentOnANoteStandsOnTheNoteAndReachesTheProfilesChiefOnce(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.TrustedApp(), w.Client()
	notebook := filepath.Join(w.Dir, "notebook")
	path := filepath.Join(notebook, "plan.md")
	fsWriteFile(t, path, []byte("# Plan\n\nRetry twice.\n\n- Ask first\n- Ship\n- Ship\n\nKeep the log.\n"))
	fsWriteFile(t, filepath.Join(w.Dir, "outside.md"), []byte("outside"))
	setSetting(t, app, "phone_access_enabled", "true")
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())

	if before := phone.readsComments("plan.md"); before.NoReceiver == nil || len(before.GoesTo) > 0 {
		t.Fatalf("a Chief without a harness gets comments: %+v", before)
	}
	if refused := phone.comments(onPassage("c-0", "plan.md", "Nobody reads this", "Retry twice.")); refused.Error == nil {
		t.Fatalf("a comment that nobody can get was taken: %+v", refused)
	}
	chief := startConfiguredChief(t, w, cli)
	if ready := phone.readsComments("plan.md"); !slices.Equal(ready.GoesTo, []string{"Chief"}) || len(ready.Threads) > 0 {
		t.Fatalf("the comments before the first one = %+v, want none and the Chief as receiver", ready)
	}

	mark := len(app.Log())
	first := onPassage("c-1", "plan.md", "Why not three times?", "Retry twice.")
	requireSentToChief(t, "a comment on a passage", phone.comments(first), true)
	testworld.AwaitSince(app, mark, protocol.EventDocCollabChanged, func(m protocol.DocCollabChangedMessage) bool {
		return strings.HasSuffix(m.Path, "/notebook/plan.md") && m.Collab.Active
	})
	if told := chief.Prompted(); !strings.Contains(told, "Why not three times?") || !strings.Contains(told, "> Retry twice.") || !strings.Contains(told, "/notebook/plan.md") {
		t.Fatalf("the Chief was told %q", told)
	}
	chief.Reply("Read. <!-- attn:state=idle -->")
	requireSentToChief(t, "the same comment sent again", phone.comments(first), true)

	requireSentToChief(t, "a comment on a repeated passage", phone.comments(onPassage("c-2", "plan.md", "Which one?", "- Ship")), false)
	if told := chief.Prompted(); !strings.Contains(told, "Which one?") {
		t.Fatalf("after the comment sent twice, the Chief was told %q, want the next comment", told)
	}
	chief.Reply("Read. <!-- attn:state=idle -->")
	seenRepeated := onPassage("c-3", "plan.md", "Is this still so?", "Keep the log.")
	seenRepeated.IsPassageUnique = nil
	requireSentToChief(t, "a passage that the phone saw more than once", phone.comments(seenRepeated), false)
	chief.Prompted()
	chief.Reply("Read. <!-- attn:state=idle -->")
	requireSentToChief(t, "a comment on a passage that is gone", phone.comments(onPassage("c-4", "plan.md", "And this?", "Retry once.")), false)
	chief.Prompted()
	chief.Reply("Read. <!-- attn:state=idle -->")
	requireSentToChief(t, "a comment on the whole note", phone.comments(homegateway.HomeGatewayFileCommentCommand{ID: "c-5", Target: "plan.md", Text: "Good plan."}), false)

	read := phone.readsComments("plan.md")
	if len(read.Threads) != 5 {
		t.Fatalf("the note has %d threads, want one for each of 5 comments: %+v", len(read.Threads), read.Threads)
	}
	if on := read.Threads[0]; on.Quote != "Retry twice." || on.Messages[0].Text != "Why not three times?" || !on.Messages[0].IsUser {
		t.Fatalf("the comment on a passage reads %+v", on)
	}
	if on := read.Threads[1]; on.Quote != "" || on.Messages[0].Text != "> - Ship\n\nWhich one?" {
		t.Fatalf("the comment on a repeated passage reads %+v, want the whole note with the passage quoted", on)
	}

	asleep := chiefSession(t, cli)
	crewHandoff(t, cli, string(asleep), "The comments wait on the plan.", false)
	startConfiguredChief(t, w, cli)
	next := chiefSession(t, cli)
	if next == asleep {
		t.Fatal("the Chief is still in its first session")
	}
	var replied protocol.DocReplyResult
	if err := cli.RunCommand("doc reply", next, map[string]any{"path": path, "thread_id": read.Threads[0].ID, "text": "Twice is enough."}, &replied); err != nil {
		t.Fatalf("the Chief's next session answers the comment: %v", err)
	}
	answered := phone.readsComments("plan.md").Threads[0].Messages
	if len(answered) != 2 || answered[1].Text != "Twice is enough." || answered[1].IsUser {
		t.Fatalf("the phone reads %+v, want the Chief's answer", answered)
	}
	other := protocol.SessionID(w.Spawn(app, fakeagent.Claude, t.TempDir()))
	var threads protocol.DocThreadsResult
	if err := cli.RunCommand("doc threads", other, map[string]any{"path": path}, &threads); err == nil {
		t.Fatal("a session that nobody invited reads the comments")
	}
	crewHandoff(t, cli, string(next), "Still the comments.", false)
	startConfiguredChief(t, w, cli)
	startDocCollab(t, app, path, "", []protocol.SessionID{other}, "")
	if err := cli.RunCommand("doc threads", chiefSession(t, cli), map[string]any{"path": path}, &threads); err != nil {
		t.Fatalf("inviting another session shut out the Chief, whom the app could not show: %v", err)
	}

	for _, target := range []string{"../outside.md", filepath.Join(w.Dir, "outside.md"), "missing.md"} {
		if read := phone.readsComments(target); read.Error == nil {
			t.Errorf("the phone reads the comments on %s", target)
		}
		if on := phone.comments(homegateway.HomeGatewayFileCommentCommand{ID: uuid.NewString(), Target: target, Text: "x"}); on.Error == nil {
			t.Errorf("the phone comments on %s", target)
		}
	}
}
