package daemon_test

import (
	"math"
	"slices"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func desktopRequest(app *testworld.Peer, cmd any, requestID string) protocol.ProfileActionResultMessage {
	app.T.Helper()
	return testworld.Request(app, cmd, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == requestID })
}

func changedDesktop(t *testing.T, result protocol.ProfileActionResultMessage, desktopID string) protocol.Desktop {
	t.Helper()
	return desktopNamed(t, result.Desktops, desktopID)
}

func desktopNamed(t *testing.T, desktops []protocol.Desktop, desktopID string) protocol.Desktop {
	t.Helper()
	for _, desktop := range desktops {
		if desktop.ID == desktopID {
			return desktop
		}
	}
	t.Fatalf("no desktop %s among %d", desktopID, len(desktops))
	return protocol.Desktop{}
}

func spawnSideBySide(t *testing.T, w *world, app *testworld.Peer, cwd string) (protocol.Desktop, string, string) {
	t.Helper()
	first, desktopID, firstPane := w.RequestSpawn(app, shellHarness, cwd)
	second, _, secondPane := w.RequestSpawn(app, shellHarness, cwd)
	if !first.Success || !second.Success {
		t.Fatalf("spawning two shells failed: %s / %s", protocol.Deref(first.Error), protocol.Deref(second.Error))
	}
	desktop := awaitDesktop(app, desktopID, func(d protocol.Desktop) bool {
		leaves := desktopTree(t, d).leafIDs()
		return slices.Contains(leaves, firstPane) && slices.Contains(leaves, secondPane)
	})
	return desktop, firstPane, secondPane
}

func TestASplitRatioTheUserSetStaysLockedAsPanesComeAndGoAndAcrossARestart(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	cwd := w.Path("shop")
	desktop, firstPane, secondPane := spawnSideBySide(t, w, app, cwd)
	stackID := uuid.NewString()
	stacked := desktopRequest(app, protocol.DesktopMoveLeafMessage{
		Cmd: protocol.CmdDesktopMoveLeaf, SourceDesktopID: desktop.ID, TargetDesktopID: protocol.Ptr(desktop.ID),
		LeafID: secondPane, AnchorID: protocol.Ptr(firstPane), Edge: protocol.Ptr(protocol.LayoutDockEdgeBottom), RequestID: stackID,
	}, stackID)
	if !stacked.Success {
		t.Fatalf("stacking the second shell failed: %s", protocol.Deref(stacked.Error))
	}
	desktop = changedDesktop(t, stacked, desktop.ID)
	split, _, ok := desktopTree(t, desktop).splitHolding(secondPane)
	if !ok || split.Direction != "horizontal" {
		t.Fatalf("the two shells share no stack: %s", desktop.TreeJson)
	}

	for _, c := range []struct {
		split   string
		success bool
	}{
		{"split-that-does-not-exist", false},
		{split.SplitID, true},
	} {
		requestID := uuid.NewString()
		result := desktopRequest(app, protocol.DesktopSetSplitRatioMessage{
			Cmd: protocol.CmdDesktopSetSplitRatio, DesktopID: desktop.ID, SplitID: c.split, Ratio: 0.3, RequestID: requestID,
		}, requestID)
		if result.Success != c.success {
			t.Fatalf("setting the ratio of %s answered success=%v (%s), want %v", c.split, result.Success, protocol.Deref(result.Error), c.success)
		}
		if result.Success {
			desktop = changedDesktop(t, result, desktop.ID)
		}
	}

	third := w.Spawn(app, shellHarness, cwd)
	if closed := closeFromApp(app, third); !closed.Accepted {
		t.Fatalf("closing the third shell failed: %s", protocol.Deref(closed.Error))
	}
	for _, when := range []string{"after a pane came and went", "after a restart"} {
		if when == "after a restart" {
			w.restart()
		}
		latest := desktopNamed(t, w.App().Initial.Desktops, desktop.ID)
		if slices.Contains(desktopTree(t, latest).leafIDs(), "pane-"+third) {
			t.Fatalf("%s the closed shell still has a pane: %s", when, latest.TreeJson)
		}
		locked, found := desktopTree(t, latest).split(split.SplitID)
		if !found || !locked.RatioLocked || math.Abs(locked.Ratio-0.3) > 0.01 {
			t.Errorf("%s the split is %+v, want it locked at 0.3", when, locked)
		}
	}
}

func TestASplitRatioSetInATallStackMovesOnlyItsTwoTilesAndARatioOf0SharesTheStackAgain(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	cwd := w.Path("shop")
	spawned, desktopID, pane := w.RequestSpawn(app, shellHarness, cwd)
	if !spawned.Success {
		t.Fatalf("spawning the first shell failed: %s", protocol.Deref(spawned.Error))
	}
	panes := []string{pane}
	for len(panes) < 4 {
		below, _, pane := w.RequestSpawn(app, shellHarness, cwd, func(m *protocol.SpawnSessionMessage) {
			m.Placement = &protocol.SessionPlacement{
				DesktopID: protocol.Ptr(desktopID), Direction: protocol.Ptr(protocol.LayoutSplitDirectionHorizontal), AnchorPaneID: protocol.Ptr(panes[len(panes)-1]),
			}
		})
		if !below.Success {
			t.Fatalf("opening shell %d below failed: %s", len(panes)+1, protocol.Deref(below.Error))
		}
		panes = append(panes, pane)
	}
	desktop := awaitDesktop(app, desktopID, func(d protocol.Desktop) bool {
		return slices.Equal(desktopTree(t, d).leafIDs(), panes)
	})
	if shares := desktopTree(t, desktop).stackShares(); !sharesNear(shares, []float64{0.25, 0.25, 0.25, 0.25}) {
		t.Fatalf("the four shells stack as %v: %s", shares, desktop.TreeJson)
	}
	lowest, _, _ := desktopTree(t, desktop).splitHolding(panes[3])

	for _, c := range []struct {
		ratio float64
		want  []float64
	}{
		{0.9, []float64{0.25, 0.25, 0.45, 0.05}},
		{0, []float64{0.25, 0.25, 0.25, 0.25}},
	} {
		requestID := uuid.NewString()
		result := desktopRequest(app, protocol.DesktopSetSplitRatioMessage{
			Cmd: protocol.CmdDesktopSetSplitRatio, DesktopID: desktop.ID, SplitID: lowest.SplitID, Ratio: c.ratio, RequestID: requestID,
		}, requestID)
		if !result.Success {
			t.Fatalf("setting the lowest ratio to %v failed: %s", c.ratio, protocol.Deref(result.Error))
		}
		desktop = changedDesktop(t, result, desktop.ID)
		if shares := desktopTree(t, desktop).stackShares(); !sharesNear(shares, c.want) {
			t.Errorf("after a ratio of %v the stack shares %v, want %v: %s", c.ratio, shares, c.want, desktop.TreeJson)
		}
	}
}

func TestMovingATileInItsStackTradesPlacesWithItsNeighbourAndEveryTileKeepsItsHeight(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	cwd := w.Path("shop")
	spawned, desktopID, pane := w.RequestSpawn(app, shellHarness, cwd)
	if !spawned.Success {
		t.Fatalf("spawning the first shell failed: %s", protocol.Deref(spawned.Error))
	}
	panes := []string{pane}
	for len(panes) < 3 {
		below, _, pane := w.RequestSpawn(app, shellHarness, cwd, func(m *protocol.SpawnSessionMessage) {
			m.Placement = &protocol.SessionPlacement{
				DesktopID: protocol.Ptr(desktopID), Direction: protocol.Ptr(protocol.LayoutSplitDirectionHorizontal), AnchorPaneID: protocol.Ptr(panes[len(panes)-1]),
			}
		})
		if !below.Success {
			t.Fatalf("opening shell %d below failed: %s", len(panes)+1, protocol.Deref(below.Error))
		}
		panes = append(panes, pane)
	}
	desktop := awaitDesktop(app, desktopID, func(d protocol.Desktop) bool {
		return slices.Equal(desktopTree(t, d).leafIDs(), panes)
	})
	lowest, _, _ := desktopTree(t, desktop).splitHolding(panes[2])
	requestID := uuid.NewString()
	set := desktopRequest(app, protocol.DesktopSetSplitRatioMessage{
		Cmd: protocol.CmdDesktopSetSplitRatio, DesktopID: desktopID, SplitID: lowest.SplitID, Ratio: 0.8, RequestID: requestID,
	}, requestID)
	if !set.Success {
		t.Fatalf("setting the lowest ratio failed: %s", protocol.Deref(set.Error))
	}
	desktop = changedDesktop(t, set, desktopID)
	heights := map[string]float64{panes[0]: 1.0 / 3, panes[1]: 2.0 / 3 * 0.8, panes[2]: 2.0 / 3 * 0.2}
	move := func(leaf string, down bool) protocol.ProfileActionResultMessage {
		requestID := uuid.NewString()
		return desktopRequest(app, protocol.DesktopMoveInStackMessage{
			Cmd: protocol.CmdDesktopMoveInStack, DesktopID: desktopID, LeafID: leaf, Down: down, RequestID: requestID,
		}, requestID)
	}

	for _, c := range []struct {
		leaf    string
		down    bool
		success bool
		order   []string
	}{
		{panes[2], true, false, panes},
		{panes[2], false, true, []string{panes[0], panes[2], panes[1]}},
		{panes[2], false, true, []string{panes[2], panes[0], panes[1]}},
		{panes[2], false, false, []string{panes[2], panes[0], panes[1]}},
		{panes[0], true, true, []string{panes[2], panes[1], panes[0]}},
	} {
		result := move(c.leaf, c.down)
		if result.Success != c.success {
			t.Fatalf("moving %s down=%v answered success=%v (%s), want %v", c.leaf, c.down, result.Success, protocol.Deref(result.Error), c.success)
		}
		if result.Success {
			desktop = changedDesktop(t, result, desktopID)
		}
		tree := desktopTree(t, desktop)
		want := make([]float64, len(c.order))
		for i, leaf := range c.order {
			want[i] = heights[leaf]
		}
		if !slices.Equal(tree.leafIDs(), c.order) || !sharesNear(tree.stackShares(), want) {
			t.Fatalf("after moving %s down=%v the stack is %v sharing %v, want %v sharing %v", c.leaf, c.down, tree.leafIDs(), tree.stackShares(), c.order, want)
		}
	}

	w.restart()
	latest := desktopTree(t, desktopNamed(t, w.App().Initial.Desktops, desktopID))
	if order := []string{panes[2], panes[1], panes[0]}; !slices.Equal(latest.leafIDs(), order) {
		t.Fatalf("after a restart the stack is %v, want %v", latest.leafIDs(), order)
	}
}

func sharesNear(got, want []float64) bool {
	if len(got) != len(want) {
		return false
	}
	for i := range got {
		if math.Abs(got[i]-want[i]) > 1e-6 {
			return false
		}
	}
	return true
}

func TestMovingAPaneWithinItsDesktopResplitsAroundTheDropTarget(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	desktop, firstPane, secondPane := spawnSideBySide(t, w, app, w.Path("shop"))
	move := func(anchor string, edge protocol.LayoutDockEdge) protocol.ProfileActionResultMessage {
		requestID := uuid.NewString()
		return desktopRequest(app, protocol.DesktopMoveLeafMessage{
			Cmd: protocol.CmdDesktopMoveLeaf, SourceDesktopID: desktop.ID, TargetDesktopID: protocol.Ptr(desktop.ID),
			LeafID: firstPane, AnchorID: protocol.Ptr(anchor), Edge: protocol.Ptr(edge), LeafShare: protocol.Ptr(0.5), RequestID: requestID,
		}, requestID)
	}

	if selfDrop := move(firstPane, protocol.LayoutDockEdgeRight); selfDrop.Success {
		t.Fatal("dropping a pane on itself was accepted")
	}

	moved := move(secondPane, protocol.LayoutDockEdgeBottom)
	if !moved.Success {
		t.Fatalf("moving the pane below its neighbour failed: %s", protocol.Deref(moved.Error))
	}
	after := changedDesktop(t, moved, desktop.ID)
	root := desktopTree(t, after)
	if root.Type != "split" || root.Direction != "horizontal" || !slices.Equal(root.leafIDs(), []string{secondPane, firstPane}) {
		t.Errorf("after dropping %s below %s the tree is %s, want a top/bottom split of the two", firstPane, secondPane, after.TreeJson)
	}
	if len(after.Panes) != 2 {
		t.Errorf("after the move the panes are %+v, want both agents kept", after.Panes)
	}
}

func (n layoutNode) columns() []layoutNode {
	if n.Type != "split" || n.Direction != "vertical" {
		return []layoutNode{n}
	}
	return append(n.Children[0].columns(), n.Children[1].columns()...)
}

func TestATileStepsOutOfItsStackBesideASiblingAndJoinsTheBottomOfAColumnSharingItEvenly(t *testing.T) {
	w := newWorld(t)
	app := w.App()
	desktop, a, c := spawnSideBySide(t, w, app, w.Path("shop"))
	below, _, b := w.RequestSpawn(app, shellHarness, w.Path("shop"), func(m *protocol.SpawnSessionMessage) {
		m.Placement = &protocol.SessionPlacement{
			DesktopID: protocol.Ptr(desktop.ID), Direction: protocol.Ptr(protocol.LayoutSplitDirectionHorizontal), AnchorPaneID: protocol.Ptr(a),
		}
	})
	if !below.Success {
		t.Fatalf("opening a shell below %s failed: %s", a, protocol.Deref(below.Error))
	}
	awaitDesktop(app, desktop.ID, func(d protocol.Desktop) bool { return len(desktopTree(t, d).leafIDs()) == 3 })

	for _, step := range []struct {
		anchor string
		edge   protocol.LayoutDockEdge
		want   [][]string
	}{
		{a, protocol.LayoutDockEdgeRight, [][]string{{a}, {b}, {c}}},
		{c, protocol.LayoutDockEdgeBottom, [][]string{{a}, {c, b}}},
		{c, protocol.LayoutDockEdgeLeft, [][]string{{a}, {b}, {c}}},
		{a, protocol.LayoutDockEdgeBottom, [][]string{{a, b}, {c}}},
	} {
		requestID := uuid.NewString()
		moved := desktopRequest(app, protocol.DesktopMoveLeafMessage{
			Cmd: protocol.CmdDesktopMoveLeaf, SourceDesktopID: desktop.ID, TargetDesktopID: protocol.Ptr(desktop.ID),
			LeafID: b, AnchorID: protocol.Ptr(step.anchor), Edge: protocol.Ptr(step.edge), RequestID: requestID,
		}, requestID)
		if !moved.Success {
			t.Fatalf("moving %s to the %s of %s failed: %s", b, step.edge, step.anchor, protocol.Deref(moved.Error))
		}
		var columns [][]string
		for _, column := range desktopTree(t, changedDesktop(t, moved, desktop.ID)).columns() {
			columns = append(columns, column.leafIDs())
			if shares := column.stackShares(); !sharesNear(shares, slices.Repeat([]float64{1 / float64(len(shares))}, len(shares))) {
				t.Errorf("after moving %s to the %s of %s a column shares %v, want even", b, step.edge, step.anchor, shares)
			}
		}
		if !slices.EqualFunc(columns, step.want, slices.Equal) {
			t.Fatalf("after moving %s to the %s of %s the columns are %v, want %v", b, step.edge, step.anchor, columns, step.want)
		}
	}
}

func TestMovingATileInItsStackPassesOverATilePoppedOutOfIt(t *testing.T) {
	bottom := protocol.LayoutDockEdgeBottom
	inBubble(t, func(t *testing.T, w *world) {
		app := w.App()
		profileID := app.SelectedProfile()
		row := rowDesktop{t: t, w: w, app: app, profileID: profileID, desktopID: viewProfile(t, w, profileID).profile.CurrentDesktopID}
		row.dockBrowser("a", "", protocol.LayoutDockEdgeRight)
		row.dockBrowser("p", "a", bottom)
		row.dockBrowser("b", "p", bottom)
		id := uuid.NewString()
		if popped := profileRequest(app, protocol.DesktopPopOutLeafMessage{Cmd: protocol.CmdDesktopPopOutLeaf, RequestID: id, DesktopID: row.desktopID, LeafID: "p", Frame: protocol.TileWindowFrame{X: 10, Y: 20, Width: 500, Height: 400}}, id); !popped.Success {
			t.Fatal(protocol.Deref(popped.Error))
		}

		id = uuid.NewString()
		moved := profileRequest(app, protocol.DesktopMoveInStackMessage{Cmd: protocol.CmdDesktopMoveInStack, RequestID: id, DesktopID: row.desktopID, LeafID: "a", Down: true}, id)
		if !moved.Success {
			t.Fatal(protocol.Deref(moved.Error))
		}
		if got, want := desktopTree(t, row.desktop()).leafIDs(), []string{"b", "p", "a"}; !slices.Equal(got, want) {
			t.Fatalf("moving a down past popped-out p gives %v, want %v", got, want)
		}
	})
}
