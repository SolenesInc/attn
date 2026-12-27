package main_test

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const pipedManifest = `name  = "files"
title = "Files"

[screen.list]
surface = "shown"
place   = "tile"

[data.shown]

[program.fs]
run  = ["./fs"]
when = "always"

[event.selected]
value = { path = "string" }
`

const pipedProgram = `#!/bin/sh
exec 3<>%q
while IFS= read -r said <&3; do printf '%%s\n' "$said"; done &
while IFS= read -r line; do :; done
kill $!
`

func TestAnAgentOnAnOutpostWaitsForAnEventOfAHomeTileUntilItsLimitOrTheLinkDrops(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	folder, say := filepath.Join(t.TempDir(), "files"), makeFifo(t, filepath.Join(t.TempDir(), "say"))
	if err := os.MkdirAll(folder, 0o755); err != nil {
		t.Fatal(err)
	}
	for name, content := range map[string]string{"module.toml": pipedManifest, "fs": fmt.Sprintf(pipedProgram, say)} {
		if err := fakeagent.WriteExecutable(filepath.Join(folder, name), []byte(content), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for _, args := range [][]string{
		{"settings", "set", "modules_enabled", "true"}, {"settings", "set", "tile_calls_enabled", "true"},
		{"module", "push", folder}, {"module", "start", "files"},
	} {
		if ran := o.home.Run(testworld.Invocation{Args: args}); ran.Code != 0 {
			t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
		}
	}
	started, desktop, _ := o.home.RequestSpawn(o.pair.App, fakeagent.Claude, o.outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Host = &o.pair.Host })
	tools := claudeToolEndpoint(t, o.outpost.LaunchedCarrying(o.pair.App.Terminal(string(started.ID))))
	request := uuid.NewString()
	docked := testworld.Request(o.pair.App, protocol.DesktopDockTileMessage{
		Cmd: protocol.CmdDesktopDockTile, RequestID: request, DesktopID: desktop, Edge: protocol.LayoutDockEdgeRight,
		TileID: "tile-files", TileKind: "module", TileParams: protocol.Ptr(`{"module":"files","screen":"list"}`),
	}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == request })
	if !docked.Success {
		t.Fatalf("docking the tile: %s", protocol.Deref(docked.Error))
	}

	for _, tc := range []struct {
		name, want string
		end        func()
	}{
		{"the event", "heard /x/a.csv", func() { writeFifo(t, say, `{"event":"selected","value":{"path":"/x/a.csv"}}`+"\n") }},
		{"the script's limit", "call_limit", func() { o.outpost.FirePending("agent-script-call") }},
		{"the link to the home dropping", "home_lost", o.pair.Disconnect},
	} {
		type answer struct {
			reply []byte
			err   error
		}
		answered := make(chan answer, 1)
		go func() {
			_, reply, err := tools.send("attn_record", map[string]any{"script": `return "heard " + tile_wait({tile: "tile-files", event: "selected"}).path`})
			answered <- answer{reply, err}
		}()
		o.home.AwaitTimer("tile-wait")
		tc.end()
		if got := <-answered; got.err != nil || !strings.Contains(string(got.reply), tc.want) {
			t.Errorf("%s ended the wait with %s, %v, want %s", tc.name, got.reply, got.err, tc.want)
		}
		ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
		if !o.home.Clock().AwaitDisarmed(ctx, "tile-wait") {
			t.Errorf("after %s the home still holds the wait", tc.name)
		}
		cancel()
	}
}
