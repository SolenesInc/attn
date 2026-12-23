package daemon_test

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"image"
	"image/color/palette"
	_ "image/jpeg"
	"image/png"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/protocol/homegateway"
	"github.com/victorarias/attn/internal/testworld"
)

func pasteIntoChat(app *testworld.Peer, session string, picture []byte) (string, error) {
	return pastePictureInto(app, protocol.AttachmentOwnerKindChat, session, picture)
}

func pastePictureInto(app *testworld.Peer, owner protocol.AttachmentOwnerKind, session string, picture []byte) (string, error) {
	id := uuid.NewString()
	_, err := app.Attachment(protocol.AttachmentPutMessage{
		Cmd: protocol.CmdAttachmentPut, Owner: protocol.AttachmentOwner{Kind: owner, ID: session},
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

func TestAMessageThatNamesItsPicturesReachesEveryHarnessWithEachPictureNamed(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.TrustedApp()
			session := fake.idle(t, w, app)
			var ids, encoded []string
			for seed := range uint64(2) {
				picture := testworld.NoisePNG(t, seed+1, 40, 30)
				id, err := pasteIntoChat(app, session, picture)
				if err != nil {
					t.Fatalf("paste into the chat: %v", err)
				}
				ids, encoded = append(ids, id), append(encoded, base64.StdEncoding.EncodeToString(picture))
			}
			const words = "is [Picture 1] like [Picture 2]?"
			requireTalked(t, "words that name two pictures", talkToChat(app, "words-1", protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: "words-1", SessionID: protocol.SessionID(session), Text: words, Pictures: ids}))
			told, images := fake.received(t, w)
			names, whole := strings.CutPrefix(told, words)
			if !whole || strings.Join(strings.Fields(names), " ") != "[Picture 1] [Picture 2]" && names != "[Picture 1][Picture 2]" {
				t.Fatalf("the agent took %q, want the words whole and then each picture's name", told)
			}
			if !slices.Equal(images, encoded) {
				t.Fatalf("the agent took %d images, want both pictures in the order the words name them", len(images))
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
			opens := func(id string) bool { return testworld.OpenFile(app, testworld.AttachmentOf(id)).Success }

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

			if got := w.ReadFile(app, testworld.AttachmentOf(first)); !bytes.Equal(got, picture) {
				t.Fatalf("a sent picture opens as %d bytes, want the %d pasted", len(got), len(picture))
			}
			cleaned := w.PassesOf(pausepoint.ChatAgentEndHandled)
			closeSession(t, w.Client(), session, "done")
			awaitClosed(app, session)
			<-cleaned
			for _, id := range []string{first, second} {
				if opens(id) {
					t.Fatalf("the picture %s outlived its chat", id)
				}
			}
			if left, err := filepath.Glob(filepath.Join(w.Dir, "chat-pictures", session, "*")); err != nil || len(left) != 0 {
				t.Fatalf("the closed chat left %v (%v)", left, err)
			}
			if !opens(theirs) {
				t.Fatal("closing a chat removed another chat's picture")
			}
		})
	}
}

func (p *testPhone) picture(session, id string) (mimeType string, data []byte, refusal string) {
	p.t.Helper()
	for {
		request := uuid.NewString()
		var answer struct {
			homegateway.HomeGatewayChatPictureChunk
			Message string `json:"message"`
		}
		if err := json.Unmarshal(p.request(homegateway.HomeGatewayChatPicture{Cmd: "chat_picture", RequestID: request, SessionID: session, PictureID: id, Offset: len(data)}, request), &answer); err != nil {
			p.t.Fatal(err)
		}
		if answer.Event != "chat_picture_chunk" {
			return "", nil, answer.Message
		}
		chunk, err := base64.StdEncoding.DecodeString(answer.DataBase64)
		if err != nil || len(chunk) == 0 {
			p.t.Fatalf("the home sent %d bytes of the picture at %d (%v), want more of its %d", len(chunk), len(data), err, answer.Size)
		}
		if data = append(data, chunk...); len(data) == answer.Size {
			return answer.MimeType, data, ""
		}
	}
}

func TestAPhoneShowsAChatsPicturesAndSendsTheOnesItsStopGaveBackOnceWhenTheirReplyIsLost(t *testing.T) {
	for _, fake := range chatFakes() {
		t.Run(fake.name, func(t *testing.T) {
			w := newWorld(t, fake.harness)
			app := w.TrustedApp()
			setSetting(t, app, "phone_access_enabled", "true")
			session := fake.idle(t, w, app)
			other := fake.idle(t, w, app)
			phone, _ := welcomedPhone(t, w, app.SelectedProfile())
			screen := watchChatOver(t, phone, session, "phone-1", nil)
			paste := func(session string, seed uint64) (string, []byte) {
				t.Helper()
				picture := testworld.NoisePNG(t, seed, 200, 150)
				id, err := pasteIntoChat(app, session, picture)
				if err != nil {
					t.Fatalf("paste into the chat: %v", err)
				}
				return id, picture
			}
			send := func(request, text, picture string) {
				t.Helper()
				requireTalked(t, "a picture from the desktop", talkToChat(app, request, protocol.ChatSendMessage{Cmd: protocol.CmdChatSend, RequestID: request, SessionID: protocol.SessionID(session), Text: text, Pictures: []string{picture}, AfterTurn: protocol.Ptr(true)}))
			}
			encoded := base64.StdEncoding.EncodeToString

			held, _ := fake.held(t)
			shown, shownBytes := paste(session, 1)
			send("words-1", held, shown)
			fake.received(t, w)
			if mimeType, data, refusal := phone.picture(session, shown); mimeType != "image/png" || !bytes.Equal(data, shownBytes) {
				t.Fatalf("the phone read %d bytes of %q (%s), want the desktop's picture of %d", len(data), mimeType, refusal, len(shownBytes))
			}

			running := screen.awaitState(func(s protocol.ChatState) bool { return s.StopTarget != nil })
			second, secondBytes := paste(session, 2)
			third, thirdBytes := paste(session, 3)
			send("words-2", "match this", second)
			send("words-3", "", third)
			requirePhoneTalked(t, "stop", phone.stopChat(session, "stop-1", running.StopTarget))
			fake.stopped(t, w, session)
			screen.awaitState(statusIs(protocol.ChatStatusIdle))

			again := homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "again-1", SessionID: session, Pictures: []string{second, third}}
			phone.send(again)
			if words, images := fake.received(t, w); words != "" || !slices.Equal(images, []string{encoded(secondBytes), encoded(thirdBytes)}) {
				t.Fatalf("the agent took %q with %d images, want the two returned pictures alone and in order", words, len(images))
			}
			phone.leave()
			phone = phone.back()
			screen = screen.resumeOver(phone, session)
			requireSubmitted(t, "the pictures whose reply was lost, sent again", phone.submit(again))
			const after = "then the docs"
			requireSubmitted(t, "words after the pictures", phone.submitAfterTurn(session, "after-1", after))
			waiting := screen.awaitState(func(s protocol.ChatState) bool {
				return slices.ContainsFunc(s.Inbox, func(in protocol.ChatQueuedInput) bool { return in.Text == after }) ||
					slices.ContainsFunc(screen.rows, func(r chatRow) bool { return r.Tag == "user" && r.Text == after })
			}).Inbox
			arrived, _ := picturesOf(t, app, session)
			for _, in := range waiting {
				arrived = append(arrived, in.Pictures)
			}
			arrived = slices.DeleteFunc(arrived, func(pictures []protocol.ChatPicture) bool { return len(pictures) != 2 })
			if len(arrived) != 1 {
				t.Fatalf("pictures sent twice under one request reached the chat %d times, want once", len(arrived))
			}

			theirs, _ := paste(other, 4)
			if r := phone.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "theirs", SessionID: session, Text: "look", Pictures: []string{theirs}}); r.Delivered {
				t.Error("the phone sent another chat's picture")
			}
			if r := phone.submitToChat(session, "nothing", " "); r.Delivered {
				t.Error("a message with no words and no picture was taken")
			}
			if _, data, refusal := phone.picture(session, theirs); data != nil || refusal == "" {
				t.Errorf("the phone read %d bytes of another chat's picture, want a refusal", len(data))
			}
			elsewhere, _ := welcomedPhone(t, w, createProfile(app, "Elsewhere").ID)
			if _, data, refusal := elsewhere.picture(session, shown); data != nil || refusal == "" {
				t.Errorf("a phone of another profile read %d bytes of the picture, want a refusal", len(data))
			}
			if r := elsewhere.submit(homegateway.SubmitPrompt{Cmd: "submit_prompt", RequestID: "elsewhere", SessionID: session, Pictures: []string{shown}}); r.Delivered {
				t.Error("a phone of another profile sent the chat's picture")
			}
		})
	}
}

func flatPNG(t *testing.T, width, height int) []byte {
	t.Helper()
	var encoded bytes.Buffer
	if err := png.Encode(&encoded, image.NewPaletted(image.Rect(0, 0, width, height), palette.Plan9)); err != nil {
		t.Fatal(err)
	}
	return encoded.Bytes()
}

func TestAPhoneGetsASmallerCopyOfALargePictureWhichLeavesWithItsChat(t *testing.T) {
	fake := acpChatFake(fakeagent.Codex)
	w := newWorld(t, fake.harness)
	copying := w.PauseEvery(pausepoint.ChatPictureCopying)
	app := w.TrustedApp()
	setSetting(t, app, "phone_access_enabled", "true")
	session := fake.idle(t, w, app)
	phone, _ := welcomedPhone(t, w, app.SelectedProfile())
	other, _ := welcomedPhone(t, w, app.SelectedProfile())
	var pasted []string
	for _, large := range []struct {
		name    string
		picture []byte
		width   int
		height  int
	}{
		{"many bytes", testworld.NoisePNG(t, 1, 1200, 600), 1200, 600},
		{"few bytes and many pixels", flatPNG(t, 3600, 1800), 3600, 1800},
	} {
		id, err := pasteIntoChat(app, session, large.picture)
		if err != nil {
			t.Fatalf("paste %s into the chat: %v", large.name, err)
		}
		pasted = append(pasted, id)
		first := homegateway.HomeGatewayChatPicture{Cmd: "chat_picture", RequestID: "first", SessionID: session, PictureID: id}
		phone.send(first)
		copying.Await()
		other.send(first)
		phone.send(homegateway.HomeGatewayPing{Cmd: "ping"})
		var pong homegateway.HomeGatewayPong
		phone.next("pong", &pong)
		requireSubmitted(t, "words sent while the home makes the copy", phone.submitToChat(session, large.name, large.name))
		copying.Release()
		mimeType, data, refusal := phone.picture(session, id)
		shown, format, err := image.DecodeConfig(bytes.NewReader(data))
		if err != nil || mimeType != "image/"+format {
			t.Fatalf("%s: the phone read %d bytes of %q (%s) that decode as %q: %v", large.name, len(data), mimeType, refusal, format, err)
		}
		fewerBytes, fewerPixels := len(data) < len(large.picture), shown.Width < large.width
		if !fewerBytes && !fewerPixels || shown.Width/2 != shown.Height {
			t.Errorf("%s: the phone read %d bytes at %d by %d, want a smaller picture of the same shape than %d bytes at %d by %d", large.name, len(data), shown.Width, shown.Height, len(large.picture), large.width, large.height)
		}
		if _, theirs, refusal := other.picture(session, id); !bytes.Equal(theirs, data) {
			t.Errorf("%s: two phones that asked at once read %d and %d bytes (%s), want the same copy", large.name, len(data), len(theirs), refusal)
		}
	}

	kept := func() []string {
		t.Helper()
		var files []string
		for _, id := range pasted {
			found, err := filepath.Glob(filepath.Join(w.Dir, "attachments", "*", id+"*"))
			if err != nil {
				t.Fatal(err)
			}
			files = append(files, found...)
		}
		return files
	}
	if files := kept(); len(files) != 2*len(pasted) {
		t.Fatalf("the open chat keeps %v, want each of its %d pictures with its copy", files, len(pasted))
	}
	cleaned := w.PassesOf(pausepoint.ChatAgentEndHandled)
	closeSession(t, w.Client(), session, "done")
	awaitClosed(app, session)
	<-cleaned
	if left := kept(); len(left) != 0 {
		t.Fatalf("the closed chat left %v", left)
	}
}
