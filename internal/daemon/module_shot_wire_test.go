package daemon_test

import (
	"bytes"
	"cmp"
	"encoding/base64"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func appShowingTile(app *testworld.Peer, picture string, refusals map[string]protocol.TileRefusal) func(shown string, tiles int) []string {
	answered := map[string]bool{}
	return func(shown string, tiles int) []string {
		var asked []string
		for len(asked) < tiles {
			request := testworld.AwaitSince(app, 0, protocol.EventTileRequest, func(m protocol.TileRequestMessage) bool {
				return !answered[m.RequestID]
			})
			answered[request.RequestID] = true
			asked = append(asked, request.TileID)
			reply := protocol.TileResultMessage{Cmd: protocol.CmdTileResult, RequestID: request.RequestID}
			if request.TileID != shown {
				reply.Refused = protocol.Ptr(cmp.Or(refusals[request.TileID], protocol.TileRefusalNotShown))
				app.Send(reply)
				continue
			}
			reply.Success = true
			if request.Action == protocol.TileActionShot {
				reply.Png = protocol.Ptr(picture)
			}
			app.Send(reply)
			break
		}
		return asked
	}
}

func TestAShotAndAPressOfAModuleScreenReachWhicheverOfItsTilesAWindowShows(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		app, cli := w.TrustedApp(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		here, anchor := placedPane(t, w, "s1")
		out := filepath.Join(t.TempDir(), "screen.png")
		const screen = "sessions/sessions"
		shot := func(client *client.Client, name string) (protocol.SurfaceShotResult, error) {
			var result protocol.SurfaceShotResult
			err := client.RunCommand("surface shot", "s1", command.SurfaceShotArgs{Surface: name, To: out}, &result)
			return result, err
		}
		refused := func(name, code string, said ...string) {
			t.Helper()
			_, err := shot(cli, name)
			if err == nil {
				t.Fatalf("surface shot %s was not refused", name)
			}
			gotCode, message := docRefusal(err)
			if gotCode != code || slices.ContainsFunc(said, func(want string) bool { return !strings.Contains(message, want) }) {
				t.Fatalf("surface shot %s: %s %q, want %s saying %q", name, gotCode, message, code, said)
			}
		}

		refused(screen, "", "modules_enabled")
		setSetting(t, app, "modules_enabled", "true")
		refused("nothing/sessions", "not_found", "nothing")
		refused("sessions/nothing", "not_found", "has no screen nothing", "sessions")
		refused(screen, "not_shown", "no tile shows", "attn module open")

		elsewhere := createDesktop(app, app.SelectedProfile())
		params := protocol.Ptr(`{"module":"sessions","screen":"sessions"}`)
		for _, dock := range []protocol.DesktopDockTileMessage{
			{AnchorID: protocol.Ptr(anchor), Edge: protocol.LayoutDockEdgeRight, TileID: "tile-here", TileKind: "module", TileParams: params},
			{Edge: protocol.LayoutDockEdgeRight, TileID: "tile-elsewhere", TileKind: "module", TileParams: params},
		} {
			desktop := here
			if dock.AnchorID == nil {
				desktop = elsewhere
			}
			if docked := dockOnDesktop(app, desktop, dock); !docked.Success {
				t.Fatalf("docking %s: %s", dock.TileID, protocol.Deref(docked.Error))
			}
		}

		var encoded bytes.Buffer
		if err := png.Encode(&encoded, image.NewRGBA(image.Rect(0, 0, 3, 2))); err != nil {
			t.Fatal(err)
		}
		refusals := map[string]protocol.TileRefusal{
			"tile-here":      protocol.TileRefusalOtherDesktop,
			"tile-elsewhere": protocol.TileRefusalOtherDesktop,
		}
		windows := appShowingTile(app, base64.StdEncoding.EncodeToString(encoded.Bytes()), refusals)

		for _, shown := range []string{"tile-here", "tile-elsewhere"} {
			done := make(chan error, 1)
			var taken protocol.SurfaceShotResult
			go func() {
				var err error
				taken, err = shot(w.Client(), screen)
				done <- err
			}()
			windows(shown, 2)
			if err := <-done; err != nil {
				t.Fatalf("surface shot with %s shown: %v", shown, err)
			}
			if written, err := os.ReadFile(out); err != nil || !bytes.Equal(written, encoded.Bytes()) || taken.Width != 3 || taken.Height != 2 {
				t.Fatalf("surface shot with %s shown saved %+v, %v, want the app's 3x2 picture", shown, taken, err)
			}

			go func() {
				done <- w.Client().RunCommand("surface press", "s1", command.SurfacePressArgs{Surface: screen, Keys: []string{"Down"}}, &protocol.SurfacePressResult{})
			}()
			windows(shown, 2)
			if err := <-done; err != nil {
				t.Fatalf("surface press with %s shown: %v", shown, err)
			}
		}

		for _, on := range []struct {
			theUsersDesktop protocol.TileRefusal
			said            []string
		}{
			{protocol.TileRefusalOtherDesktop, []string{"the desktop the user is on", "Desktop 1 and Desktop 2", "attn module open"}},
			{protocol.TileRefusalWindowHidden, []string{"hidden, minimized or covered", "Try again"}},
			{protocol.TileRefusalCovered, []string{"a panel or a dialog", "Try again"}},
		} {
			refusals["tile-here"] = on.theUsersDesktop
			done := make(chan struct{})
			go func() {
				defer close(done)
				refused(screen, "not_shown", on.said...)
			}()
			if asked := windows("", 2); len(asked) != 2 {
				t.Fatalf("with no tile shown the app was asked about %v, want both tiles", asked)
			}
			<-done
		}
	})
}
