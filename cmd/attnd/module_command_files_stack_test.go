package main_test

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const takesManifest = `name  = "takes"
title = "Takes"

[screen.both]
surface = "shown"
place   = "tile"

[data.shown]

[program.keeper]
run  = ["./keeper"]
when = "always"

[command.compare]
effect  = "record"
allow   = ["person", "agent"]
program = "keeper"
args    = { left = "file", right = "file" }
`

const takesKeeper = `#!/bin/sh
while IFS= read -r line; do
  printf '%%s\n' "$line" >> %q
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%%s","outcome":"ok"}\n' "$id"
done
`

func TestAnAgentOnAnOutpostHandsFilesToAModulesCommandByTheirPath(t *testing.T) {
	t.Parallel()
	o := newOutpostTools(t, fakeagent.Claude)
	folder, calls := filepath.Join(t.TempDir(), "takes"), filepath.Join(t.TempDir(), "calls")
	person := func(args ...string) {
		t.Helper()
		if ran := o.home.Run(testworld.Invocation{Args: args}); ran.Code != 0 {
			t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
		}
	}
	for _, enabled := range []string{"modules_enabled", "tile_calls_enabled", "surfaces_enabled"} {
		person("settings", "set", enabled, "true")
	}
	writeFileAt(t, filepath.Join(folder, "keeper"), fmt.Sprintf(takesKeeper, calls))
	if err := os.Chmod(filepath.Join(folder, "keeper"), 0o755); err != nil {
		t.Fatal(err)
	}
	writeFileAt(t, filepath.Join(folder, "module.toml"), takesManifest)
	person("module", "push", folder)
	person("module", "start", "takes")

	shop := o.outpost.Path("shop")
	session, _ := o.spawn(fakeagent.Claude, shop)
	for _, name := range []string{"first.mp4", "cut/second.mp4"} {
		writeFileAt(t, filepath.Join(shop, name), "take "+name)
	}
	run := func(args ...string) testworld.Result {
		t.Helper()
		return o.outpost.Run(testworld.Invocation{Terminal: o.pair.App.Terminal(session), Dir: filepath.Join(shop, "cut"), Args: args})
	}
	heard := func() map[string]map[string]string {
		t.Helper()
		content, err := os.ReadFile(calls)
		if err != nil {
			t.Fatal(err)
		}
		lines := strings.Split(strings.TrimSpace(string(content)), "\n")
		var call struct {
			Args map[string]map[string]string `json:"args"`
		}
		if err := json.Unmarshal([]byte(lines[len(lines)-1]), &call); err != nil {
			t.Fatal(err)
		}
		return call.Args
	}
	const takes = `{"left": "../first.mp4", "right": "second.mp4"}`

	if ran := run("module", "run", "takes", "compare", takes); ran.Code != 0 {
		t.Fatalf("attn module run on the outpost exited %d: %s", ran.Code, ran.Stderr)
	}
	getsCopies := func(how string) {
		t.Helper()
		for side, name := range map[string]string{"left": "first.mp4", "right": "cut/second.mp4"} {
			file := heard()[side]
			if content, err := os.ReadFile(file["path"]); err != nil || string(content) != "take "+name || filepath.Base(file["path"]) != filepath.Base(name) {
				t.Errorf("by %s the program got %v for %s, want a file it can read at the home (%v)", how, file, side, err)
			}
		}
	}
	getsCopies("attn module run")

	var opened protocol.ModuleOpenResult
	run("module", "open", "takes", "both", "--json").JSON(t, &opened)
	if ran := run("tile", "call", opened.DesktopID+"/"+opened.TileID, "compare", takes); ran.Code != 0 {
		t.Fatalf("attn tile call on the outpost exited %d: %s", ran.Code, ran.Stderr)
	}
	getsCopies("attn tile call")

	refused := run("module", "run", "takes", "compare", `{"left": "gone.mp4", "right": "second.mp4"}`)
	if want := "args.left: there is no file at " + filepath.Join(shop, "cut", "gone.mp4") + " on "; refused.Code == 0 || !strings.Contains(refused.Stderr, want) {
		t.Errorf("a missing file exited %d: %s, want it refused saying %q", refused.Code, refused.Stderr, want)
	}
}
