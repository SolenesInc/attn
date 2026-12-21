package main_test

import (
	"bytes"
	"encoding/base64"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAViewShotFromAnOutpostSessionPutsThePictureOnTheOutpostAndAHoverReachesTheWindow(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	folder := outpost.Path("shell")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	view := filepath.Join(folder, "view.md")
	if err := os.WriteFile(view, []byte("# Board\n\nThe cards.\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	remote := outpost.App()
	copied := remote.EventCount()
	requireStdout(t, home.Attn("settings", "set", "surfaces_enabled", "true"), "true")
	testworld.AwaitSince(remote, copied, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool {
		return protocol.Deref(m.ChangedKey) == "surfaces_enabled"
	})
	id := home.Spawn(pair.App, fakeagent.Claude, folder, func(m *protocol.SpawnSessionMessage) { m.Host = &pair.Host })
	outpost.LaunchedCarrying(pair.App.Terminal(id))
	window := home.TrustedApp()
	as := func(args ...string) testworld.Invocation {
		return testworld.Invocation{Args: args, Terminal: pair.App.Terminal(id), Dir: folder}
	}

	if opened := outpost.Run(as("open", "view.md")); opened.Code != 0 {
		t.Fatalf("attn open on the outpost exited %d: %s", opened.Code, opened.Stderr)
	}
	testworld.Await(window, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return protocol.Deref(m.Host) == pair.Host && m.Path == view
	})
	var picture bytes.Buffer
	if err := png.Encode(&picture, image.NewRGBA(image.Rect(0, 0, 4, 3))); err != nil {
		t.Fatal(err)
	}
	mark := len(window.Log())
	shot := make(chan testworld.Result, 1)
	go func() { shot <- outpost.Run(as("view", "shot", "--path", "view.md")) }()
	request := testworld.AwaitSince[protocol.ViewTileRequestMessage](window, mark, protocol.EventViewTileRequest, nil)
	window.Send(protocol.ViewTileResultMessage{
		Cmd: protocol.CmdViewTileResult, RequestID: request.RequestID, Success: true,
		Png: protocol.Ptr(base64.StdEncoding.EncodeToString(picture.Bytes())),
	})
	if got := <-shot; got.Code != 0 {
		t.Fatalf("view shot on the outpost exited %d: %s", got.Code, got.Stderr)
	}
	saved, err := os.ReadFile(filepath.Join(folder, "view.shot.png"))
	if err != nil || !bytes.Equal(saved, picture.Bytes()) {
		t.Fatalf("the outpost holds %d bytes beside the view, want the app's picture: %v", len(saved), err)
	}

	mark = len(window.Log())
	pressed := make(chan testworld.Result, 1)
	go func() { pressed <- outpost.Run(as("view", "press", "--path", "view.md", "--hover", "3,2")) }()
	request = testworld.AwaitSince[protocol.ViewTileRequestMessage](window, mark, protocol.EventViewTileRequest, nil)
	window.Send(protocol.ViewTileResultMessage{Cmd: protocol.CmdViewTileResult, RequestID: request.RequestID, Success: true})
	if got := <-pressed; got.Code != 0 {
		t.Fatalf("view press on the outpost exited %d: %s", got.Code, got.Stderr)
	}
	if want := (protocol.ViewTilePoint{X: 3, Y: 2}); request.Hover == nil || *request.Hover != want {
		t.Fatalf("the window was asked to hover at %+v, want %+v", request.Hover, want)
	}
}
