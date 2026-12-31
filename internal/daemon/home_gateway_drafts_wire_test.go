package daemon_test

import (
	"encoding/json"
	"reflect"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func (p *testPhone) saveDraft(session string, generation int, text string, pictures ...string) homegateway.HomeGatewayChatDraftSaveResult {
	p.t.Helper()
	requestID := uuid.NewString()
	command := homegateway.HomeGatewayChatDraftSave{Cmd: "chat_draft_save", RequestID: requestID, SessionID: session, Generation: generation, Text: text, Pictures: append([]string{}, pictures...)}
	var result homegateway.HomeGatewayChatDraftSaveResult
	if err := json.Unmarshal(p.request(command, requestID), &result); err != nil || result.Event != "chat_draft_save_result" {
		p.t.Fatalf("the home answered %+v with %+v (%v), want a chat_draft_save_result", command, result, err)
	}
	return result
}

func (p *testPhone) drafts() []homegateway.HomeGatewayChatDraft {
	p.t.Helper()
	var all homegateway.HomeGatewayChatDrafts
	p.next("chat_drafts", &all)
	return all.Drafts
}

func (p *testPhone) hearsDraft(want homegateway.HomeGatewayChatDraft) {
	p.t.Helper()
	var changed homegateway.HomeGatewayChatDraftChanged
	p.next("chat_draft", &changed)
	if !reflect.DeepEqual(changed.Draft, want) {
		p.t.Fatalf("the phone hears of the draft %+v, want %+v", changed.Draft, want)
	}
}

func TestAPhoneAndTheAppsShareAChatsUnsentMessage(t *testing.T) {
	fake := chatFakes()[0]
	w := newWorld(t, fake.harness)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	session, untouched := fake.idle(t, w, app), fake.idle(t, w, app)
	side := createProfile(app, "Side")
	picture, err := pasteIntoChat(app, session, testworld.NoisePNG(t, 1, 40, 30))
	if err != nil {
		t.Fatalf("paste into the chat: %v", err)
	}

	owner := protocol.DraftOwner{Kind: protocol.DraftKindChat, ID: session}
	shown := protocol.ChatDraftPicture{Number: 1, Picture: protocol.ChatPicture{ID: picture, MediaType: "image/png", Width: 40, Height: 30}}
	onPhone := []homegateway.HomeGatewayChatDraftPicture{{ID: picture, Width: 40, Height: 30}}
	formatted := protocol.Draft{Owner: owner, Generation: 1, Chat: &protocol.ChatDraft{
		Text: "Match Picture 1", Markdown: protocol.Ptr("**Match** [Picture 1]"),
		Marks:    []protocol.ChatDraftMark{{Start: 0, End: 5, Kind: protocol.ChatDraftMarkKindBold}, {Start: 6, End: 15, Kind: protocol.ChatDraftMarkKindChip, Value: &picture}},
		Pictures: []protocol.ChatDraftPicture{shown},
	}}
	if saved := keepDraft(app, formatted); !saved.Success {
		t.Fatalf("saving the prompt = %+v", saved)
	}

	phone := connectPhone(t, w, "phone", app.SelectedProfile())
	phone.welcomed()
	want := homegateway.HomeGatewayChatDraft{SessionID: session, Generation: 1, Text: "**Match** [Picture 1]", Pictures: onPhone}
	if drafts := phone.drafts(); !reflect.DeepEqual(drafts, []homegateway.HomeGatewayChatDraft{want}) {
		t.Fatalf("a phone that connects reads the drafts %+v, want %+v alone", drafts, want)
	}

	plain := protocol.Draft{Owner: owner, Generation: 2, Chat: &protocol.ChatDraft{Text: "Never mind"}}
	if saved := keepDraft(app, plain); !saved.Success {
		t.Fatalf("saving the prompt again = %+v", saved)
	}
	phone.hearsDraft(homegateway.HomeGatewayChatDraft{SessionID: session, Generation: 2, Text: "Never mind", Pictures: []homegateway.HomeGatewayChatDraftPicture{}})

	if saved := phone.saveDraft(session, 3, "Match [Picture 1] *now*", picture); saved.Error != nil || saved.Generation != 3 {
		t.Fatalf("the phone's save = %+v", saved)
	}
	fromPhone := protocol.Draft{Owner: owner, Generation: 3, Chat: &protocol.ChatDraft{Markdown: protocol.Ptr("Match [Picture 1] *now*"), Pictures: []protocol.ChatDraftPicture{shown}}}
	draftAwaited(app, fromPhone)
	if late := phone.saveDraft(session, 3, "late"); !protocol.Deref(late.Stale) || late.Generation != 3 {
		t.Fatalf("a save at generation 3 after 3 = %+v, want it refused as stale, naming generation 3", late)
	}
	if refused := phone.saveDraft(session, 4, "whose?", uuid.NewString()); refused.Error == nil || protocol.Deref(refused.Closed) {
		t.Fatalf("a save with a picture that is not in the chat = %+v, want an error of a chat still open", refused)
	}
	if emptied := phone.saveDraft(session, 4, ""); emptied.Error != nil {
		t.Fatalf("emptying the message = %+v", emptied)
	}
	draftAwaited(app, protocol.Draft{Owner: owner, Generation: 4})
	if first := phone.saveDraft(untouched, 1, "a first message"); first.Error != nil {
		t.Fatalf("the first save of another chat = %+v", first)
	}

	stranger := connectPhone(t, w, "side-phone", string(side.ID))
	stranger.welcomed()
	if drafts := stranger.drafts(); len(drafts) != 0 {
		t.Fatalf("another profile's phone reads the drafts %+v, want none", drafts)
	}
	if refused := stranger.saveDraft(session, 9, "not mine"); refused.Error == nil {
		t.Fatalf("a save from another profile's phone = %+v, want it refused", refused)
	}

	closed := outcomeOf(app, protocol.UnregisterMessage{Cmd: protocol.CmdUnregister, ID: protocol.SessionID(session), RequestID: protocol.Ptr("close-chat")}, "close-chat")
	if closed.Outcome != protocol.CommandOutcomeOk {
		t.Fatalf("closing the chat = %+v, want ok", closed)
	}
	if refused := phone.saveDraft(session, 5, "too late"); refused.Error == nil || !protocol.Deref(refused.Closed) {
		t.Fatalf("a save for a closed chat = %+v, want it told closed", refused)
	}
}
