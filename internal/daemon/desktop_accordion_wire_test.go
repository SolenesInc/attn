package daemon_test

import (
	"strings"
	"testing"

	"github.com/google/uuid"

	"github.com/victorarias/attn/internal/protocol"
)

func (r rowDesktop) accordion(leaf string, on bool) protocol.ProfileActionResultMessage {
	r.t.Helper()
	id := uuid.NewString()
	return profileRequest(r.app, protocol.DesktopSetAccordionMessage{Cmd: protocol.CmdDesktopSetAccordion, RequestID: id, DesktopID: r.desktopID, LeafID: leaf, On: on}, id)
}

func (r rowDesktop) folding() string {
	r.t.Helper()
	var columns []string
	for _, column := range columnsOf(desktopTree(r.t, r.desktop())) {
		ids := column.leafIDs()
		stack := strings.Join(ids, "/")
		if column.tiles()[ids[0]].Accordion {
			stack = "[" + stack + "]"
		}
		columns = append(columns, stack)
	}
	return strings.Join(columns, " ")
}

func TestAnAccordionStackKeepsItsSettingWhereverItsTilesGoAndThroughARestart(t *testing.T) {
	right, bottom, top := protocol.LayoutDockEdgeRight, protocol.LayoutDockEdgeBottom, protocol.LayoutDockEdgeTop
	inBubble(t, func(t *testing.T, w *world) {
		app := w.App()
		profileID := app.SelectedProfile()
		row := rowDesktop{t: t, w: w, app: app, profileID: profileID, desktopID: viewProfile(t, w, profileID).profile.CurrentDesktopID}
		want := func(after, folding string) {
			t.Helper()
			if got := row.folding(); got != folding {
				t.Fatalf("after %s the row is %q, want %q", after, got, folding)
			}
		}
		ok := func(result protocol.ProfileActionResultMessage) {
			t.Helper()
			if !result.Success {
				t.Fatal(protocol.Deref(result.Error))
			}
		}
		row.dockBrowser("a", "", right)
		row.dockBrowser("b", "a", bottom)
		row.dockBrowser("c", "b", right)

		if refused := row.accordion("c", true); refused.Success {
			t.Fatal("a tile alone in its column was made an accordion")
		}
		ok(row.accordion("b", true))
		want("turning it on from the stack's lower tile", "[a/b] c")

		row.moveOK(protocol.DesktopMoveLeafMessage{LeafID: "a", AnchorID: protocol.Ptr("c"), Edge: protocol.Ptr(right), WholeColumn: protocol.Ptr(true)})
		want("carrying the stack past c", "c [a/b]")

		id := uuid.NewString()
		ok(profileRequest(row.app, protocol.DesktopMoveInStackMessage{Cmd: protocol.CmdDesktopMoveInStack, RequestID: id, DesktopID: row.desktopID, LeafID: "a", Down: true}, id))
		want("moving its first tile down", "c [b/a]")

		row.dockBrowser("d", "a", bottom)
		want("opening a tile below", "c [b/a/d]")

		ok(desktopAction(row.app, protocol.DesktopRemoveLeafMessage{Cmd: protocol.CmdDesktopRemoveLeaf, DesktopID: row.desktopID, LeafID: "b"}))
		want("closing its first tile", "c [a/d]")

		w.restart()
		row.app = w.AppOn(profileID)
		want("a restart", "c [a/d]")

		row.moveOK(protocol.DesktopMoveLeafMessage{LeafID: "d", AnchorID: protocol.Ptr("a"), Edge: protocol.Ptr(right)})
		want("taking a tile out of a stack of two", "c [a] d")
		row.moveOK(protocol.DesktopMoveLeafMessage{LeafID: "d", AnchorID: protocol.Ptr("a"), Edge: protocol.Ptr(bottom)})
		want("stacking a tile again", "c [a/d]")

		row.moveOK(protocol.DesktopMoveLeafMessage{LeafID: "d", AnchorID: protocol.Ptr("a"), Edge: protocol.Ptr(top)})
		want("dragging the lower of two tiles above the other", "c [d/a]")

		ok(row.accordion("a", false))
		want("turning it off", "c d/a")
	})
}
