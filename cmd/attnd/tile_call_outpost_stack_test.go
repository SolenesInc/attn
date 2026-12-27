package main_test

import (
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

func TestAnAgentOnAnOutpostCallsTheHomesTilesByTheEffectTheHomeDecides(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	person := func(args ...string) testworld.Result {
		t.Helper()
		ran := o.home.Run(testworld.Invocation{Args: args})
		if ran.Code != 0 {
			t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
		}
		return ran
	}
	person("settings", "set", "modules_enabled", "true")
	person("settings", "set", "tile_calls_enabled", "true")
	var made protocol.ModuleResult
	person("module", "new", "mail", "--json").JSON(t, &made)
	if err := os.Remove(filepath.Join(*made.Module.Folder, "mail.luau")); err != nil {
		t.Fatal(err)
	}
	manifest := countingManifest + "\n[screen.inbox]\nsurface = \"inbox\"\nplace = \"tile\"\n\n[data.inbox]\n"
	for name, content := range map[string]string{"module.toml": manifest, "adapter": countingAdapter} {
		if err := fakeagent.WriteExecutable(filepath.Join(*made.Module.Folder, name), []byte(content), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	person("module", "push", *made.Module.Folder)
	person("module", "start", "mail")
	started, desktop, _ := o.home.RequestSpawn(o.pair.App, fakeagent.Claude, o.outpost.Path("shop"), func(m *protocol.SpawnSessionMessage) { m.Host = &o.pair.Host })
	claude := o.outpost.LaunchedCarrying(o.pair.App.Terminal(string(started.ID)))
	for id, tile := range map[string][2]string{
		"tile-mail": {"module", `{"module":"mail","screen":"inbox"}`},
		"tile-seed": {"seed", o.seed},
	} {
		request := uuid.NewString()
		docked := testworld.Request(o.pair.App, protocol.DesktopDockTileMessage{
			Cmd: protocol.CmdDesktopDockTile, RequestID: request, DesktopID: desktop, Edge: protocol.LayoutDockEdgeRight,
			TileID: id, TileKind: tile[0], TileParams: protocol.Ptr(tile[1]),
		}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == request })
		if !docked.Success {
			t.Fatalf("docking %s: %s", id, protocol.Deref(docked.Error))
		}
	}
	tools := claudeToolEndpoint(t, claude)
	for _, tc := range []struct{ name, tool, script, want string }{
		{"the home's tiles", "attn_record", `return tile_ls().tiles.map(t => t.tile).filter(t => t.startsWith("tile-")).sort().join()`, "tile-mail,tile-seed"},
		{"a module's read", "attn_record", `return "count " + tile_call({tile: "tile-mail", method: "unread"}).count`, "count 1"},
		{"a module's act through attn_record", "attn_record", `return "count " + tile_call({tile: "tile-mail", method: "send"}).count`, "attn_do"},
		{"a module's act through attn_do", "attn_do", `return "count " + tile_call({tile: "tile-mail", method: "send"}).count`, "count 2"},
		{"a built-in read", "attn_record", `return tile_call({tile: "tile-seed", method: "show"}).seed.title`, "Work done on the outpost"},
		{"a built-in act through attn_record", "attn_record", `return tile_call({tile: "tile-seed", method: "park", args: {reason: "Later"}})`, "attn_do"},
		{"a tile the profile lacks", "attn_record", `return tile_show({tile: "tile-nowhere"})`, "not_found"},
	} {
		if status, reply := tools.post(t, tc.tool, map[string]any{"script": tc.script}); status != http.StatusOK || !strings.Contains(string(reply), tc.want) {
			t.Errorf("%s: %s on the outpost answered %d %s, want %s", tc.name, tc.tool, status, reply, tc.want)
		}
	}
}
