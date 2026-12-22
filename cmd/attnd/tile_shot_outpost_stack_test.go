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

func TestASurfaceShotFromAnOutpostSessionPutsThePictureOnTheOutpostAndAHoverReachesTheWindow(t *testing.T) {
	t.Parallel()
	home, outpost := testworld.NewStack(t, testworld.WithoutAgentKit()), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	folder := outpost.Path("shell")
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(folder, "board.surface.json"), []byte(`{"title": "Board", "nodes": [{"id": "cards", "k": "text", "p": {"text": "The cards."}}]}`), 0o644); err != nil {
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

	var opened protocol.SurfaceOpenResult
	outpost.Run(as("surface", "open", "board.surface.json", "--json")).JSON(t, &opened)
	var picture bytes.Buffer
	if err := png.Encode(&picture, image.NewRGBA(image.Rect(0, 0, 4, 3))); err != nil {
		t.Fatal(err)
	}
	mark := len(window.Log())
	shot := make(chan testworld.Result, 1)
	go func() { shot <- outpost.Run(as("surface", "shot", opened.Surface)) }()
	request := testworld.AwaitSince[protocol.TileRequestMessage](window, mark, protocol.EventTileRequest, nil)
	window.Send(protocol.TileResultMessage{
		Cmd: protocol.CmdTileResult, RequestID: request.RequestID, Success: true,
		Png: protocol.Ptr(base64.StdEncoding.EncodeToString(picture.Bytes())),
	})
	if got := <-shot; got.Code != 0 {
		t.Fatalf("surface shot on the outpost exited %d: %s", got.Code, got.Stderr)
	}
	saved, err := os.ReadFile(filepath.Join(folder, opened.Surface+".shot.png"))
	if err != nil || !bytes.Equal(saved, picture.Bytes()) {
		t.Fatalf("the outpost holds %d bytes in the session's folder, want the app's picture: %v", len(saved), err)
	}

	mark = len(window.Log())
	pressed := make(chan testworld.Result, 1)
	go func() { pressed <- outpost.Run(as("surface", "press", opened.Surface, "--hover", "3,2")) }()
	request = testworld.AwaitSince[protocol.TileRequestMessage](window, mark, protocol.EventTileRequest, nil)
	window.Send(protocol.TileResultMessage{Cmd: protocol.CmdTileResult, RequestID: request.RequestID, Success: true})
	if got := <-pressed; got.Code != 0 {
		t.Fatalf("surface press on the outpost exited %d: %s", got.Code, got.Stderr)
	}
	if want := (protocol.TilePoint{X: 3, Y: 2}); request.Hover == nil || *request.Hover != want {
		t.Fatalf("the window was asked to hover at %+v, want %+v", request.Hover, want)
	}
}
