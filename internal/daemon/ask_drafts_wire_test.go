package daemon_test

import (
	"database/sql"
	"encoding/base64"
	"path/filepath"
	"reflect"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func askDraft(askID string, generation int, answer *protocol.AskDraft) protocol.Draft {
	if answer != nil && answer.Answers == nil {
		answer.Answers = []protocol.AskAnswer{}
	}
	return protocol.Draft{Owner: protocol.DraftOwner{Kind: protocol.DraftKindAsk, ID: askID}, Generation: generation, Ask: answer}
}

func draftOf(drafts []protocol.Draft, kind protocol.DraftKind, id string) *protocol.Draft {
	for i := range drafts {
		if drafts[i].Owner == (protocol.DraftOwner{Kind: kind, ID: id}) {
			return &drafts[i]
		}
	}
	return nil
}

func shownAsk(asks []protocol.Ask, id string) *protocol.Ask {
	for i := range asks {
		if asks[i].ID == id {
			return &asks[i]
		}
	}
	return nil
}

func TestAHalfWrittenAnswerOutlivesARestartAndAnAmendmentAndGoesWithTheAnswer(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	seed := plantSeedAs(t, cli, asker, "Pick the cache store")
	moveDelegationSeed(t, cli, asker, seed, "tend", "")
	asked, err := cli.AskOpen(protocol.SessionID(asker), seed, cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	trusted := w.TrustedApp()
	owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: asked.ID}
	shot := quickCapturePNG(t)
	ready := answerFile(t, trusted, owner, "Pasted screenshot.png", shot, true)
	half := answerFile(t, trusted, owner, "still uploading.png", shot[:8], false)

	draft := askDraft(asked.ID, 2, &protocol.AskDraft{
		Answers:     []protocol.AskAnswer{{Key: "q1", Picked: []string{"Postgres"}, Condition: protocol.Ptr("only once staging has it")}},
		Note:        protocol.Ptr("Half of what I mean"),
		Attachments: []string{ready, half},
	})
	otherApp := w.App()
	if saved := keepDraft(app, draft); !saved.Success {
		t.Fatalf("saving the draft = %+v", saved)
	}
	draft.Files = []protocol.DraftFile{
		{Attachment: protocol.Attachment{ID: ready, Name: "Pasted screenshot.png", MediaType: "image/png", Bytes: len(shot)}, Ready: true},
		{Attachment: protocol.Attachment{ID: half, Name: "still uploading.png", Bytes: 8}},
	}
	draftAwaited(otherApp, draft)

	if _, err := cli.AskAmend(protocol.SessionID(asker), asked.ID, "Redis already runs in staging.", w.Path("shop")); err != nil {
		t.Fatalf("amend: %v", err)
	}
	amended := testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		a := shownAsk(m.Asks, asked.ID)
		return a != nil && len(a.Parts) == 3
	})
	if a := shownAsk(amended.Asks, asked.ID); a.Parts[1].Question == nil || a.Parts[1].Question.Key != "q1" {
		t.Fatalf("after the amendment the app reads the question %+v, want it still q1", a.Parts[1].Question)
	}

	w.restart()
	app = w.App()
	if restored := draftOf(app.Initial.Drafts, protocol.DraftKindAsk, asked.ID); !reflect.DeepEqual(restored, &draft) {
		t.Fatalf("after a restart the app reads %+v, want the draft %+v", restored, draft)
	}

	if answered := answerWithFiles(w.TrustedApp(), asked.ID, "Postgres, then.", ready); !answered.Success {
		t.Fatalf("answering: %s", protocol.Deref(answered.Error))
	}
	testworld.Await(app, protocol.EventAsksUpdated, func(m protocol.AsksUpdatedMessage) bool {
		a := shownAsk(m.Asks, asked.ID)
		return a != nil && a.Reply != nil
	})
	if left := draftOf(w.App().Initial.Drafts, protocol.DraftKindAsk, asked.ID); left != nil {
		t.Fatalf("the answered ask still has the draft %+v", left)
	}
	later := draft
	later.Generation = 3
	if refused := keepDraft(app, later); refused.Success {
		t.Fatalf("a draft saved for an answered ask = %+v, want it refused", refused)
	}
}

func TestAnUploadThatEndsTellsEveryAppTheFileArrived(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	seed := plantSeedAs(t, cli, asker, "Ship the banner")
	moveDelegationSeed(t, cli, asker, seed, "tend", "")
	asked, err := cli.AskOpen(protocol.SessionID(asker), seed, cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: asked.ID}
	shot := answerFile(t, w.TrustedApp(), owner, "screenshot.png", []byte("half of "), false)
	otherApp := w.App()
	draft := askDraft(asked.ID, 1, &protocol.AskDraft{Attachments: []string{shot}})
	if saved := keepDraft(app, draft); !saved.Success {
		t.Fatalf("saving the draft = %+v", saved)
	}
	fileIs := func(ready bool) func(protocol.DraftUpdatedMessage) bool {
		return func(m protocol.DraftUpdatedMessage) bool {
			return m.Draft.Owner == draft.Owner && len(m.Draft.Files) == 1 && m.Draft.Files[0].Ready == ready
		}
	}
	testworld.Await(otherApp, protocol.EventDraftUpdated, fileIs(false))

	if _, err := w.TrustedApp().Attachment(protocol.AttachmentPutMessage{
		Cmd: protocol.CmdAttachmentPut, Owner: owner, AttachmentID: shot, Name: "screenshot.png",
		Offset: len("half of "), DataBase64: base64.StdEncoding.EncodeToString([]byte("a picture")), Final: true,
	}); err != nil {
		t.Fatal(err)
	}
	testworld.Await(otherApp, protocol.EventDraftUpdated, fileIs(true))
}

func TestADraftThisBuildCannotReadLeavesTheOthersReadableAndItsOwnerWritable(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	seed := plantSeedAs(t, cli, asker, "Pick the cache store")
	moveDelegationSeed(t, cli, asker, seed, "tend", "")
	asked, err := cli.AskOpen(protocol.SessionID(asker), seed, cacheAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	readable := protocol.Draft{
		Owner:       protocol.DraftOwner{Kind: protocol.DraftKindAnnotations, ID: asker},
		Generation:  1,
		Annotations: &protocol.AnnotationsDraft{Marks: []protocol.SessionAnnotation{}, Note: protocol.Ptr("the tax is wrong")},
	}
	for _, draft := range []protocol.Draft{readable, askDraft(asked.ID, 3, &protocol.AskDraft{Note: protocol.Ptr("kept for later")})} {
		if saved := keepDraft(app, draft); !saved.Success {
			t.Fatalf("saving the draft = %+v", saved)
		}
	}

	w.stop()
	db, err := sql.Open("sqlite3", filepath.Join(w.Dir, "home.db"))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec("UPDATE drafts SET content = ? WHERE kind = 'ask' AND id = ?", `{"generation":3,"ask":{"answers":{"q1":{"files":["f-1"]}}}}`, asked.ID); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	w.start()

	app = w.App()
	if !reflect.DeepEqual(app.Initial.Drafts, []protocol.Draft{readable}) {
		t.Fatalf("beside a later build's draft the app reads %+v, want the other draft", app.Initial.Drafts)
	}
	if again := keepDraft(app, askDraft(asked.ID, 4, &protocol.AskDraft{Note: protocol.Ptr("written again")})); !again.Success {
		t.Fatalf("saving over the unreadable draft = %+v", again)
	}
}

func TestADraftKeepsTheFilesOfAFileQuestionThroughARestart(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app, cli := w.App(), w.Client()
	setSetting(t, app, "asks_enabled", "true")
	asker := w.Spawn(app, fakeagent.Claude, w.Path("shop"))
	w.Launched(asker)
	seed := plantSeedAs(t, cli, asker, "Ship the banner")
	moveDelegationSeed(t, cli, asker, seed, "tend", "")
	asked, err := cli.AskOpen(protocol.SessionID(asker), seed, screenshotAsk, "", w.Path("shop"))
	if err != nil {
		t.Fatal(err)
	}
	owner := protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindAsk, ID: asked.ID}
	shot := quickCapturePNG(t)
	onQuestion := answerFile(t, w.TrustedApp(), owner, "Pasted screenshot.png", shot, true)
	draft := askDraft(asked.ID, 1, &protocol.AskDraft{Answers: []protocol.AskAnswer{
		{Key: "q1", Picked: []string{"Yes"}},
		{Key: "q2", Picked: []string{}, Attachments: []string{onQuestion}},
	}})
	if saved := keepDraft(app, draft); !saved.Success {
		t.Fatalf("saving the draft = %+v", saved)
	}

	w.restart()
	draft.Files = []protocol.DraftFile{{Attachment: protocol.Attachment{ID: onQuestion, Name: "Pasted screenshot.png", MediaType: "image/png", Bytes: len(shot)}, Ready: true}}
	if restored := draftOf(w.App().Initial.Drafts, protocol.DraftKindAsk, asked.ID); !reflect.DeepEqual(restored, &draft) {
		t.Fatalf("after a restart the app reads %+v, want the draft with the file question's file %+v", restored, draft)
	}
}
