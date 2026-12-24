package daemon_test

import (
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
	stranger := w.AppOn(side.ID)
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
	if elsewhere := w.AppOn(side.ID).Initial.Drafts; len(elsewhere) != 0 {
		t.Fatalf("the other profile's app reads the drafts %+v, want none", elsewhere)
	}
}
