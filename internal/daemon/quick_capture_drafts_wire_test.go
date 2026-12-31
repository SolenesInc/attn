package daemon_test

import (
	"bytes"
	"reflect"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAQuickCaptureNotSentOutlivesARestartWithItsFilesInItsOwnProfile(t *testing.T) {
	w := newWorld(t)
	app, otherApp := w.TrustedApp(), w.App()
	side := createProfile(app, "Side")
	stranger := w.AppOn(string(side.ID))
	capture, shot := uuid.NewString(), uuid.NewString()
	data := quickCapturePNG(t)
	uploadQuickCapture(t, app, capture, shot, data[:8], false)

	owner := protocol.DraftOwner{Kind: protocol.DraftKindQuickCapture, ID: app.SelectedProfile()}
	draft := protocol.Draft{Owner: owner, Generation: 1, QuickCapture: &protocol.QuickCaptureDraft{
		CaptureID: capture, Text: "Look at this", MemberID: protocol.Ptr("fern"), Attachments: []string{shot},
	}}
	if saved := keepDraft(app, draft); !saved.Success {
		t.Fatalf("saving the capture = %+v", saved)
	}
	fileIs := func(ready bool) func(protocol.DraftUpdatedMessage) bool {
		return func(m protocol.DraftUpdatedMessage) bool {
			return m.Draft.Owner == owner && len(m.Draft.Files) == 1 && m.Draft.Files[0].Ready == ready
		}
	}
	testworld.Await(otherApp, protocol.EventDraftUpdated, fileIs(false))
	uploadQuickCapture(t, app, capture, shot, data, true)
	whole := testworld.Await(otherApp, protocol.EventDraftUpdated, fileIs(true)).Draft
	if file := whole.Files[0].Attachment; file.Name != "screenshot.png" || file.MediaType != "image/png" || file.Bytes != len(data) {
		t.Fatalf("the capture's file = %+v", file)
	}

	if refused := keepDraft(stranger, protocol.Draft{Owner: owner, Generation: 9}); refused.Success {
		t.Fatalf("a save from another profile = %+v, want it refused", refused)
	}

	w.restart()
	if drafts := w.App().Initial.Drafts; !reflect.DeepEqual(drafts, []protocol.Draft{whole}) {
		t.Fatalf("after a restart the app reads the drafts %+v, want %+v", drafts, whole)
	}
	if elsewhere := w.AppOn(string(side.ID)).Initial.Drafts; len(elsewhere) != 0 {
		t.Fatalf("the other profile's app reads the drafts %+v, want none", elsewhere)
	}
}

func TestFilesOfAQuickCaptureGoWithTheOneThatTakesItsPlace(t *testing.T) {
	w := newWorld(t)
	app := w.TrustedApp()
	data := quickCapturePNG(t)
	begun, taken := uuid.NewString(), uuid.NewString()
	whole, half, sent := uuid.NewString(), uuid.NewString(), uuid.NewString()
	uploadQuickCapture(t, app, begun, whole, data, true)
	uploadQuickCapture(t, app, begun, half, data[:8], false)
	uploadQuickCapture(t, app, begun, sent, data, true)
	if _, err := app.QuickCapture(protocol.QuickCaptureSendMessage{Cmd: protocol.CmdQuickCaptureSend, CaptureID: begun, Mailbox: toTheChief(), AttachmentIds: []string{sent}}); err != nil {
		t.Fatal(err)
	}

	owner := protocol.DraftOwner{Kind: protocol.DraftKindQuickCapture, ID: app.SelectedProfile()}
	keepDraft(app, protocol.Draft{Owner: owner, Generation: 1, QuickCapture: &protocol.QuickCaptureDraft{CaptureID: taken, Attachments: []string{whole, half, sent}}})
	ready := map[string]bool{}
	for _, file := range w.App().Initial.Drafts[0].Files {
		ready[file.Attachment.ID] = file.Ready
	}
	if want := (map[string]bool{whole: true, half: false}); !reflect.DeepEqual(ready, want) {
		t.Fatalf("the files of the capture that took over = %v, want %v", ready, want)
	}

	uploadQuickCapture(t, app, taken, half, data, true)
	msg := protocol.QuickCaptureSendMessage{Cmd: protocol.CmdQuickCaptureSend, CaptureID: taken, Mailbox: toTheChief(), AttachmentIds: []string{whole, half}}
	if _, err := app.QuickCapture(msg); err != nil {
		t.Fatal(err)
	}
	w.restart()
	app = w.TrustedApp()
	if again, err := app.QuickCapture(msg); err != nil || len(again.Record.Attachments) != 2 {
		t.Fatalf("the capture sent again = %+v, %v, want its two files", again, err)
	}
	for _, id := range msg.AttachmentIds {
		if got := w.ReadFile(app, testworld.AttachmentOf(id)); !bytes.Equal(got, data) {
			t.Fatalf("file %s opens as %d bytes, want %d", id, len(got), len(data))
		}
	}
	msg.CaptureID, msg.AttachmentIds = uuid.NewString(), []string{sent}
	if _, err := app.QuickCapture(msg); err == nil {
		t.Fatal("a file already sent went with another capture")
	}
}
