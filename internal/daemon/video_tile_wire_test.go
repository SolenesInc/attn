package daemon_test

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAVideoTileComesBackOnTheRecordingItWasOpenedOnAndTheMachineThatHoldsIt(t *testing.T) {
	inWorld(t, func(t *testing.T, w *world) {
		counted := &countedOutpostCalls{calls: map[string]int{}}
		startFarOutpostWith(t, w, nil, bridge.Handlers{daemon.BridgeCall: counted.answer})
		app, cli := w.App(), w.Client()
		placeSessions(t, w, app, cli, "s1")
		app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: "far", Destination: farDestination})
		host := testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
			return len(m.Outposts) == 1 && m.Outposts[0].State == protocol.OutpostStateConnected
		}).Outposts[0].ID
		on := func(path string) string {
			params, err := json.Marshal(map[string]string{"host": host, "path": path})
			if err != nil {
				t.Fatal(err)
			}
			return string(params)
		}
		params := func(tileID string) string {
			return desktopTree(t, currentDesktop(t, w)).tiles()[tileID].TileParams
		}
		shown := func() string {
			t.Helper()
			var at struct{ Host, Path string }
			docked := params("tile-video")
			if err := json.Unmarshal([]byte(docked), &at); err != nil {
				t.Fatalf("the video tile's params %q: %v", docked, err)
			}
			return at.Host + ":" + at.Path
		}
		desktop := currentDesktop(t, w)
		dockTile(t, app, desktop, "tile-video", "video", on("/far/demo.mp4"))
		if got := shown(); got != host+":/far/demo.mp4" {
			t.Fatalf("the video tile shows %s, want /far/demo.mp4 on %s", got, host)
		}
		dockTile(t, app, desktop, "tile-home", "video", "/home/me/demo.mp4")
		if got := params("tile-home"); got != "/home/me/demo.mp4" {
			t.Fatalf("a recording on the home docks with %s, want its plain path", got)
		}
		moved := desktopAction(app, protocol.DesktopUpdateTileMessage{
			Cmd: protocol.CmdDesktopUpdateTile, DesktopID: desktop.ID, TileID: "tile-video", TileParams: protocol.Ptr(on("/far/other.mp4")),
		})
		if moved.Success || !strings.Contains(protocol.Deref(moved.Error), "keeps its file") {
			t.Fatalf("pointing a video tile at another recording = %+v, want it refused", moved)
		}

		w.restart()
		app = w.App()
		connected := func(outposts []protocol.OutpostInfo) bool {
			return len(outposts) == 1 && outposts[0].State == protocol.OutpostStateConnected
		}
		if !connected(app.Initial.Outposts) {
			testworld.Await(app, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool {
				return connected(m.Outposts)
			})
		}
		if got := shown(); got != host+":/far/demo.mp4" {
			t.Fatalf("after a restart the video tile shows %s, want /far/demo.mp4 on %s", got, host)
		}
		if got := params("tile-home"); got != "/home/me/demo.mp4" {
			t.Fatalf("after a restart a recording on the home has %s, want its plain path", got)
		}
	})
}
