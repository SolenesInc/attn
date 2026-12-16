package daemon_test

import (
	"net"
	"os"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
)

func TestAnArtifactTileOpensAnArtifactOfItsProfileAndComesBackAfterARestart(t *testing.T) {
	w := newWorld(t, fakeagent.Claude)
	app := w.App()
	_, port, err := net.SplitHostPort(w.WSAddr)
	if err != nil {
		t.Fatal(err)
	}
	a := artifactWorld{t: t, w: w, port: port}
	if err := os.MkdirAll(w.Path("shop"), 0o700); err != nil {
		t.Fatal(err)
	}
	setSetting(t, app, "artifacts_enabled", "true")
	spawned, desktopID, pane := w.RequestSpawn(app, fakeagent.Claude, w.Path("shop"))
	agent := string(spawned.ID)
	w.Launched(agent)
	card, err := a.publish(agent, "card.html", "<!doctype html><p>card</p>", map[string]any{"states": "a,b"})
	if err != nil {
		t.Fatal(err)
	}
	gone, err := a.publish(agent, "gone.html", "<!doctype html><p>gone</p>", nil)
	if err != nil {
		t.Fatal(err)
	}
	var withdrawn protocol.ArtifactWithdrawResult
	if err := w.Client().RunCommand("artifact withdraw", protocol.SessionID(agent), map[string]any{"artifact": "gone"}, &withdrawn); err != nil {
		t.Fatal(err)
	}

	tileID := "tile-artifact-" + card.Artifact.ID
	link := card.Artifact.Address + "#b"
	if docked := dockOnDesktop(app, desktopOfDelegate(t, w, desktopID), protocol.DesktopDockTileMessage{
		TileID: tileID, TileKind: "artifact", TileParams: protocol.Ptr(link), AnchorID: protocol.Ptr(pane), Edge: protocol.LayoutDockEdgeRight,
	}); !docked.Success {
		t.Fatalf("docking an artifact tile: %s", protocol.Deref(docked.Error))
	}
	if leaves := desktopTree(t, desktopOfDelegate(t, w, desktopID)).leafIDs(); len(leaves) != 2 || leaves[0] != pane || leaves[1] != tileID {
		t.Errorf("the desktop holds %v, want the agent's pane and the artifact tile to its right", leaves)
	}
	again := card.Artifact.Address + "#a"
	if updated := desktopAction(app, protocol.DesktopUpdateTileMessage{Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktopID, TileID: tileID, TileParams: protocol.Ptr(again)}); !updated.Success {
		t.Fatalf("pointing the tile at another state: %s", protocol.Deref(updated.Error))
	}

	w.restart()
	app = w.App()
	if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[tileID]; got.TileKind != "artifact" || got.TileParams != again {
		t.Fatalf("after a restart the desktop holds tile %+v, want an artifact tile at %s", got, again)
	}

	side := w.AppOn(createProfile(app, "Side").ID)
	_, sideDesktop, _ := w.RequestSpawn(side, shellHarness, w.Path("side"))
	for _, tc := range []struct {
		name   string
		params string
		want   string
	}{
		{"a link that is not an artifact's", "https://example.com/", "not \"https://example.com/\""},
		{"an artifact address without an id", "attn://artifact/#b", "an artifact tile opens a link"},
		{"an artifact nobody published", "attn://artifact/art-zzzzzz", "no artifact art-zzzzzz"},
		{"a withdrawn artifact", gone.Artifact.Address, "artifact " + gone.Artifact.ID + " was withdrawn"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			refused := dockOnDesktop(app, desktopOfDelegate(t, w, desktopID), protocol.DesktopDockTileMessage{TileID: "tile-artifact-other", TileKind: "artifact", TileParams: protocol.Ptr(tc.params), Edge: protocol.LayoutDockEdgeRight})
			if refused.Success || !strings.Contains(protocol.Deref(refused.Error), tc.want) {
				t.Fatalf("docking at %q answered %+v, want it refused naming %q", tc.params, refused, tc.want)
			}
			updated := desktopAction(app, protocol.DesktopUpdateTileMessage{Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktopID, TileID: tileID, TileParams: protocol.Ptr(tc.params)})
			if updated.Success || !strings.Contains(protocol.Deref(updated.Error), tc.want) {
				t.Fatalf("pointing the tile at %q answered %+v, want it refused naming %q", tc.params, updated, tc.want)
			}
		})
	}
	t.Run("an artifact of another profile", func(t *testing.T) {
		refused := dockOnDesktop(side, protocol.Desktop{ID: sideDesktop}, protocol.DesktopDockTileMessage{TileID: tileID, TileKind: "artifact", TileParams: protocol.Ptr(link), Edge: protocol.LayoutDockEdgeRight})
		if want := "no artifact " + card.Artifact.ID + " in this desktop's profile"; refused.Success || !strings.Contains(protocol.Deref(refused.Error), want) {
			t.Fatalf("docking another profile's artifact answered %+v, want it refused naming %q", refused, want)
		}
	})
	if got := desktopTree(t, desktopOfDelegate(t, w, desktopID)).tiles()[tileID]; got.TileParams != again {
		t.Errorf("refused changes left the tile at %q, want %s", got.TileParams, again)
	}
}
