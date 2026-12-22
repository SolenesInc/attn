package daemon_test

import (
	"encoding/base64"
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func pasteIntoChat(app *testworld.Peer, session string, picture []byte) (string, error) {
	id := uuid.NewString()
	_, err := app.Attachment(protocol.AttachmentPutMessage{
		Cmd: protocol.CmdAttachmentPut, Owner: protocol.AttachmentOwner{Kind: protocol.AttachmentOwnerKindChat, ID: session},
		AttachmentID: id, Name: "Screenshot.png", DataBase64: base64.StdEncoding.EncodeToString(picture), Final: true,
	})
	return id, err
}

func picturesOf(t *testing.T, app *testworld.Peer, session string) (sent, withdrawn [][]protocol.ChatPicture) {
	t.Helper()
	raw, failure := testworld.ChatRows(app, protocol.ChatRowsMessage{SessionID: protocol.SessionID(session)})
	if failure != "" {
		t.Fatalf("read the chat's rows: %s", failure)
	}
	var page struct {
		Rows []struct {
			Tag       string                        `json:"_tag"`
			Pictures  []protocol.ChatPicture        `json:"pictures"`
			Withdrawn []protocol.ChatWithdrawnInput `json:"withdrawn"`
		} `json:"rows"`
	}
	if err := json.Unmarshal(raw, &page); err != nil {
		t.Fatal(err)
	}
	for _, row := range page.Rows {
		if row.Tag == "user" {
			sent = append(sent, row.Pictures)
		}
		for _, w := range row.Withdrawn {
			withdrawn = append(withdrawn, w.Pictures)
		}
	}
	return sent, withdrawn
}

func TestAPictureSentWhileAChatWorksJoinsItsRun(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.TrustedApp()
			session := fake.idle(t, w, app)
			held, release := fake.held(t)
			requireTalked(t, "the first send", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: held}))
			fake.prompted(t, w, session)
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

			picture := testworld.NoisePNG(t, 1, 40, 30)
			id, err := pasteIntoChat(app, session, picture)
			if err != nil {
				t.Fatalf("paste into the chat: %v", err)
			}
			const words = "match this layout"
			requireTalked(t, "a send while the chat works", talkToChat(app, "words-2", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-2", SessionID: protocol.SessionID(session), Text: words, Pictures: []string{id}}))
			if images := fake.steered(t, w, session, words, release); !slices.Equal(images, []string{base64.StdEncoding.EncodeToString(picture)}) {
				t.Fatalf("the working agent took %d images, want the picture sent with the words", len(images))
			}
		})
	}
}

func TestAPicturePastedIntoAChatReachesItsAgentWithTheWordsAndShowsInTheMessageUntilTheChatCloses(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.TrustedApp()
			session := fake.idle(t, w, app)
			other := fake.idle(t, w, app)
			picture := testworld.NoisePNG(t, 1, 40, 30)
			encoded := base64.StdEncoding.EncodeToString(picture)
			paste := func(session string) string {
				t.Helper()
				id, err := pasteIntoChat(app, session, picture)
				if err != nil {
					t.Fatalf("paste into the chat: %v", err)
				}
				return id
			}
			send := func(request, text string, pictures ...string) protocol.ChatResultMessage {
				t.Helper()
				return talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: text, Pictures: pictures, AfterTurn: protocol.Ptr(true)})
			}
			readBack := func(id string) error {
				got, err := app.Attachment(protocol.AttachmentGetMessage{Cmd: protocol.CmdAttachmentGet, AttachmentID: id})
				if err == nil && got.Download.DataBase64 != encoded {
					t.Fatalf("the picture %s reads back changed", id)
				}
				return err
			}

			held, _ := fake.held(t)
			first := paste(session)
			requireTalked(t, "words with a picture", send("words-1", held, first))
			if words, images := fake.received(t, w); words != held || !slices.Equal(images, []string{encoded}) {
				t.Fatalf("the agent took %q with %d images, want the words with the pasted picture", words, len(images))
			}
			testworld.AwaitSession(app, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })

			second := paste(session)
			requireTalked(t, "a picture alone while the chat works", send("words-2", "", second))
			stopping := len(app.Log())
			requireTalked(t, "stop", talkToChat(app, "stop-1", protocol.ChatStopMessage{Cmd: protocol.CmdChatStop, RequestID: "stop-1", SessionID: protocol.SessionID(session)}))
			fake.stopped(t, w, session)
			testworld.AwaitSessionSince(app, stopping, session, func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle })
			shown := func(id string) []protocol.ChatPicture {
				return []protocol.ChatPicture{{ID: id, MediaType: "image/png", Width: 40, Height: 30}}
			}
			sent, withdrawn := picturesOf(t, app, session)
			if len(sent) != 1 || !slices.Equal(sent[0], shown(first)) || len(withdrawn) != 1 || !slices.Equal(withdrawn[0], shown(second)) {
				t.Fatalf("the chat shows the pictures %v and took back %v, want the first shown and the second taken back", sent, withdrawn)
			}
			requireTalked(t, "the picture the stop took back, sent again", send("words-3", "", second))
			if words, images := fake.received(t, w); words != "" || !slices.Equal(images, []string{encoded}) {
				t.Fatalf("the agent took %q with %d images, want the picture alone", words, len(images))
			}

			theirs := paste(other)
			if r := send("words-4", "look", theirs); r.Success || !strings.Contains(protocol.Deref(r.Error), theirs) {
				t.Fatalf("sending another chat's picture answered %+v, want a refusal naming it", r)
			}
			if r := send("words-5", "/compact", first); r.Success {
				t.Fatalf("/compact with a picture was taken, want a refusal so the picture is not lost")
			}
			if _, err := pasteIntoChat(app, uuid.NewString(), picture); err == nil {
				t.Fatal("a picture for a chat that does not exist was kept")
			}

			if err := readBack(first); err != nil {
				t.Fatalf("a sent picture does not read back: %v", err)
			}
			cleaned := w.PassesOf(pausepoint.ChatAgentEndHandled)
			closeSession(t, w.Client(), session, "done")
			awaitClosed(app, session)
			<-cleaned
			for _, id := range []string{first, second} {
				if readBack(id) == nil {
					t.Fatalf("the picture %s outlived its chat", id)
				}
			}
			if left, err := filepath.Glob(filepath.Join(w.Dir, "chat-pictures", session, "*")); err != nil || len(left) != 0 {
				t.Fatalf("the closed chat left %v (%v)", left, err)
			}
			if err := readBack(theirs); err != nil {
				t.Fatalf("closing a chat removed another chat's picture: %v", err)
			}
		})
	}
}
