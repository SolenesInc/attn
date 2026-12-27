package main_test

import (
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const countingManifest = `name  = "mail"
title = "Mail"

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.unread]
effect  = "read"
allow   = ["person", "agent"]
program = "adapter"
result  = { count = "integer" }

[command.send]
effect  = "act"
allow   = ["person", "agent"]
program = "adapter"
result  = { count = "integer" }
`

const countingAdapter = `#!/bin/sh
n=0
while IFS= read -r line; do
  n=$((n+1))
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%s","outcome":"ok","result":{"count":%d}}\n' "$id" "$n"
done
`

func TestAnAgentOnAnOutpostReadsThroughAttnRecordAndActsOnlyThroughAttnDo(t *testing.T) {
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
	var made protocol.ModuleResult
	person("module", "new", "mail", "--json").JSON(t, &made)
	if err := os.Remove(filepath.Join(*made.Module.Folder, "mail.luau")); err != nil {
		t.Fatal(err)
	}
	for name, content := range map[string]string{"module.toml": countingManifest, "adapter": countingAdapter} {
		if err := fakeagent.WriteExecutable(filepath.Join(*made.Module.Folder, name), []byte(content), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	person("module", "push", *made.Module.Folder)
	person("module", "start", "mail")
	_, claude := o.spawn(fakeagent.Claude, o.outpost.Path("shop"))
	tools := claudeToolEndpoint(t, claude)
	run := func(tool, command string) string {
		t.Helper()
		status, reply := tools.post(t, tool, map[string]any{"script": `return "count " + module_run({module: "mail", command: "` + command + `"}).result.count`})
		if status != http.StatusOK {
			t.Fatalf("%s of %s answered %d %s", tool, command, status, reply)
		}
		return string(reply)
	}

	if reply := run("attn_record", "unread"); !strings.Contains(reply, "count 1") || strings.Contains(reply, "changed:") {
		t.Errorf("a read through attn_record on the outpost answered %s, want it to run and list no change", reply)
	}
	if reply := run("attn_record", "send"); !strings.Contains(reply, "attn_do") || strings.Contains(reply, "count 2") {
		t.Errorf("an act through attn_record on the outpost answered %s, want it refused naming attn_do", reply)
	}
	if reply := run("attn_do", "send"); !strings.Contains(reply, "count 2") {
		t.Errorf("an act through attn_do on the outpost answered %s, want the program's second call", reply)
	}
	folders, err := filepath.Glob(filepath.Join(o.outpost.Dir, "modules", "*", "mail"))
	if err != nil || len(folders) != 0 {
		t.Errorf("the outpost has the module folders %q (%v), want none", folders, err)
	}
}
