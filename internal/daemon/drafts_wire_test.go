package daemon_test

import (
	"reflect"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func keepDraft(app *testworld.Peer, draft protocol.Draft) protocol.DraftSaveResultMessage {
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.DraftSaveMessage{Cmd: protocol.CmdDraftSave, RequestID: requestID, Draft: draft},
		protocol.EventDraftSaveResult, func(r protocol.DraftSaveResultMessage) bool { return r.RequestID == requestID })
}

func draftAwaited(app *testworld.Peer, want protocol.Draft) {
	testworld.Await(app, protocol.EventDraftUpdated, func(m protocol.DraftUpdatedMessage) bool { return reflect.DeepEqual(m.Draft, want) })
}

func TestAPromptNotSentOutlivesARestartInItsOwnProfileAndGoesWithItsChat(t *testing.T) {
	fake := chatFakes()[0]
	w := newWorld(t, fake.harness)
	app := w.App()
	session := fake.idle(t, w, app)
	otherWindow := w.App()
	side := createProfile(app, "Side")
	stranger := w.AppOn(string(side.ID))

	owner := protocol.DraftOwner{Kind: protocol.DraftKindChat, ID: session}
	written := protocol.Draft{Owner: owner, Generation: 2, Chat: &protocol.ChatDraft{
		Text:     "Compare Picture 1 with notes.txt",
		Marks:    []protocol.ChatDraftMark{{Start: 0, End: 7, Kind: protocol.ChatDraftMarkKindBold}, {Start: 8, End: 17, Kind: protocol.ChatDraftMarkKindChip, Value: protocol.Ptr("p-1")}},
		Blocks:   []protocol.ChatDraftBlock{{Line: 0, Kind: protocol.ChatDraftBlockKindBullet, Level: protocol.Ptr(1)}},
		Pictures: []protocol.ChatDraftPicture{{Number: 1, Picture: protocol.ChatPicture{ID: "p-1", MediaType: "image/png", Width: 40, Height: 30}}},
		Files:    []protocol.ChatDraftFile{{ID: "f-1", Name: "notes.txt", Path: protocol.Ptr("/cache/notes.txt")}},
	}}
	if saved := keepDraft(app, written); !saved.Success {
		t.Fatalf("saving the prompt = %+v", saved)
	}
	draftAwaited(otherWindow, written)
	late := protocol.Draft{Owner: owner, Generation: 1, Chat: &protocol.ChatDraft{Text: "an edit that arrived late"}}
	if refused := keepDraft(otherWindow, late); refused.Success || !protocol.Deref(refused.Stale) || refused.Generation != 2 {
		t.Fatalf("a save at generation 1 after 2 = %+v, want it refused as stale, naming generation 2", refused)
	}
	if refused := keepDraft(stranger, protocol.Draft{Owner: owner, Generation: 9}); refused.Success {
		t.Fatalf("a save from another profile = %+v, want it refused", refused)
	}

	w.restart()
	app = w.App()
	if !reflect.DeepEqual(app.Initial.Drafts, []protocol.Draft{written}) {
		t.Fatalf("after a restart the app reads the drafts %+v, want %+v", app.Initial.Drafts, written)
	}
	if elsewhere := w.AppOn(string(side.ID)).Initial.Drafts; len(elsewhere) != 0 {
		t.Fatalf("the other profile's app reads the drafts %+v, want none", elsewhere)
	}

	emptied := protocol.Draft{Owner: owner, Generation: 3}
	if saved := keepDraft(app, emptied); !saved.Success {
		t.Fatalf("emptying the prompt = %+v", saved)
	}
	if drafts := w.App().Initial.Drafts; !reflect.DeepEqual(drafts, []protocol.Draft{emptied}) {
		t.Fatalf("after the send emptied the prompt an app reads %+v, want it empty at generation 3", drafts)
	}

	closed := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session), RequestID: protocol.Ptr("close-chat")}, "close-chat")
	if closed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("closing the chat = %+v, want ok", closed)
	}
	if drafts := w.App().Initial.Drafts; len(drafts) != 0 {
		t.Fatalf("after its chat closed an app still reads the drafts %+v", drafts)
	}
	if refused := keepDraft(app, protocol.Draft{Owner: owner, Generation: 4, Chat: written.Chat}); refused.Success {
		t.Fatalf("a save for a closed chat = %+v, want it refused", refused)
	}
}
