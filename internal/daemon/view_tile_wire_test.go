package daemon_test

import (
	"bytes"
	"encoding/base64"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func encodedPicture(t *testing.T, width, height int) string {
	t.Helper()
	var out bytes.Buffer
	if err := png.Encode(&out, image.NewRGBA(image.Rect(0, 0, width, height))); err != nil {
		t.Fatal(err)
	}
	return base64.StdEncoding.EncodeToString(out.Bytes())
}

func viewTileRequests(p *testworld.Peer) int {
	count := 0
	for _, event := range p.Received() {
		if event.Event == protocol.EventViewTileRequest {
			count++
		}
	}
	return count
}

// viewTileCall runs a view shot or press as session s1 while the app at shower answers its request
// with what answer returns.
func viewTileCall(t *testing.T, cli *client.Client, shower *testworld.Peer, name string, args, out any, answer func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage) (protocol.ViewTileRequestMessage, error) {
	t.Helper()
	mark := len(shower.Log())
	done := make(chan error, 1)
	go func() { done <- cli.RunCommand(name, "s1", args, out) }()
	request := testworld.AwaitSince[protocol.ViewTileRequestMessage](shower, mark, protocol.EventViewTileRequest, nil)
	reply := answer(request)
	reply.Cmd, reply.RequestID = protocol.CmdViewTileResult, request.RequestID
	shower.Send(reply)
	return request, <-done
}

func refusedSaying(t *testing.T, what string, err error, want string) {
	t.Helper()
	if err == nil || !strings.Contains(err.Error(), want) {
		t.Errorf("%s: error %v, want one saying %q", what, err, want)
	}
}

func TestViewShotAndPressAskTheAppThatShowsTheTileInTheCallersProfile(t *testing.T) {
	t.Setenv("ATTN_BROWSER_HOST_TOKEN", browserHostToken)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "views_enabled", "true")
	setSetting(t, app, "scripted_tiles_enabled", "true")
	shower := calloutAppPeer(w.World, "", browserHostToken)
	selectProfile(shower, app.SelectedProfile())
	folder := w.Path("board")
	view := filepath.Join(folder, "view.md")
	writeViewFolder(t, folder, map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})
	unopened := filepath.Join(w.Path("unopened"), "view.md")
	writeViewFolder(t, filepath.Dir(unopened), map[string]string{"view.md": boardView, "board.luau": boardScript, "cards.json": `[]`})

	var shot protocol.ViewShotResult
	refusedSaying(t, "a shot of a view no window shows", cli.RunCommand("view shot", "s1", command.ViewShotArgs{Path: unopened}, &shot), "no window shows")
	var pressed protocol.ViewPressResult
	refusedSaying(t, "a press in a view no window shows", cli.RunCommand("view press", "s1", command.ViewPressArgs{Path: unopened, Keys: []string{"j"}}, &pressed), "no window shows")

	if _, err := cli.OpenMarkdown(view, "s1"); err != nil {
		t.Fatalf("open: %v", err)
	}
	tile := awaitRunTile(shower, view, 0, func(v *protocol.ViewDocument) bool { return scriptOf(v) != nil })

	picture := encodedPicture(t, 3, 2)
	request, err := viewTileCall(t, cli, shower, "view shot", command.ViewShotArgs{Path: view}, &shot, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Success: true, Png: protocol.Ptr(picture)}
	})
	if err != nil {
		t.Fatalf("view shot: %v", err)
	}
	if request.Action != protocol.ViewTileActionShot || request.DesktopID != tile.DesktopID || request.TileID != tile.TileID {
		t.Errorf("the app was asked for %s of %s/%s, want a shot of %s/%s", request.Action, request.DesktopID, request.TileID, tile.DesktopID, tile.TileID)
	}
	beside := filepath.Join(folder, "view.shot.png")
	saved, _ := os.ReadFile(beside)
	if shot != (protocol.ViewShotResult{File: beside, Width: 3, Height: 2}) || base64.StdEncoding.EncodeToString(saved) != picture {
		t.Errorf("view shot = %+v with %d bytes saved, want the app's 3x2 picture at %s", shot, len(saved), beside)
	}
	elsewhere := filepath.Join(w.Path("pictures"), "first.png")
	if err := os.MkdirAll(filepath.Dir(elsewhere), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := viewTileCall(t, cli, shower, "view shot", command.ViewShotArgs{Path: view, To: elsewhere}, &shot, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Success: true, Png: protocol.Ptr(picture)}
	}); err != nil || shot.File != elsewhere {
		t.Errorf("view shot to %s = %+v (%v), want the picture there", elsewhere, shot, err)
	}

	request, err = viewTileCall(t, cli, shower, "view press", command.ViewPressArgs{Path: view, Keys: []string{"shift+left", "j", "enter"}}, &pressed, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Success: true, Missed: []string{"j"}}
	})
	if err != nil || !reflect.DeepEqual(request.Keys, []string{"Shift+Left", "j", "Enter"}) || !reflect.DeepEqual(pressed.Missed, []string{"j"}) {
		t.Errorf("view press of keys asked the app to press %q and answered %+v (%v), want Shift+Left, j and Enter, with j missed", request.Keys, pressed, err)
	}
	request, err = viewTileCall(t, cli, shower, "view press", command.ViewPressArgs{Path: view, From: "10,20", To: "200.5,20"}, &pressed, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Success: true}
	})
	if want := (protocol.ViewTileDrag{From: protocol.ViewTilePoint{X: 10, Y: 20}, To: protocol.ViewTilePoint{X: 200.5, Y: 20}}); err != nil || request.Drag == nil || *request.Drag != want {
		t.Errorf("view press of a drag asked the app for %+v (%v), want %+v", request.Drag, err, want)
	}
	request, err = viewTileCall(t, cli, shower, "view press", command.ViewPressArgs{Path: view, Hover: "120,80.5"}, &pressed, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Success: true}
	})
	if want := (protocol.ViewTilePoint{X: 120, Y: 80.5}); err != nil || request.Hover == nil || *request.Hover != want || request.At != nil || request.Drag != nil {
		t.Errorf("view press of a hover asked the app for hover %+v, at %+v, drag %+v (%v), want hover %+v alone", request.Hover, request.At, request.Drag, err, want)
	}
	_, err = viewTileCall(t, cli, shower, "view press", command.ViewPressArgs{Path: view, At: "5,5"}, &pressed, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Refused: protocol.Ptr(protocol.ViewTileRefusalNeedsScript)}
	})
	refusedSaying(t, "a point pressed in a tile without a script", err, "press keys in it instead")
	_, err = viewTileCall(t, cli, shower, "view shot", command.ViewShotArgs{Path: view}, &shot, func(protocol.ViewTileRequestMessage) protocol.ViewTileResultMessage {
		return protocol.ViewTileResultMessage{Refused: protocol.Ptr(protocol.ViewTileRefusalNotShown)}
	})
	refusedSaying(t, "a shot the app's window does not draw", err, "no window shows")

	asked := viewTileRequests(shower)
	refusedSaying(t, "a key attn does not know", cli.RunCommand("view press", "s1", command.ViewPressArgs{Path: view, Keys: []string{"Tab"}}, &pressed), "unknown key")
	refusedSaying(t, "half a drag", cli.RunCommand("view press", "s1", command.ViewPressArgs{Path: view, From: "1,1"}, &pressed), "both")

	other := createProfile(app, "Other")
	if err := w.InjectSession("s-other", "s-other", w.Path("other-work"), "claude", other.ID); err != nil {
		t.Fatalf("inject other session: %v", err)
	}
	refusedSaying(t, "a shot by a session of another profile", cli.RunCommand("view shot", "s-other", command.ViewShotArgs{Path: view}, &shot), "no window shows")
	refusedSaying(t, "a press by a session of another profile", cli.RunCommand("view press", "s-other", command.ViewPressArgs{Path: view, Keys: []string{"j"}}, &pressed), "no window shows")

	mark := len(shower.Log())
	done := make(chan error, 1)
	go func() { done <- cli.RunCommand("view shot", "s1", command.ViewShotArgs{Path: view}, &shot) }()
	testworld.AwaitSince[protocol.ViewTileRequestMessage](shower, mark, protocol.EventViewTileRequest, nil)
	if got := viewTileRequests(shower); got != asked+1 {
		t.Errorf("the app was asked %d more times by refused calls, want none", got-asked-1)
	}
	shower.Close()
	refusedSaying(t, "a shot whose app left before it answered", <-done, "disconnected")
}
