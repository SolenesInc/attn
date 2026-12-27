package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/modules"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

// callAdapter answers every call ok. It records its pid, and notes its own pid as an overlap when it
// starts while another of its processes still runs. Once its stdin closes it puts its pid as ending,
// and with a file named linger in its control folder it stays until the fifo named gate is opened,
// as an adapter that flushes a journal before it exits.
const callAdapter = `#!/bin/sh
ctl=%q
echo $$ >> "$ctl/pids"
[ -e "$ctl/running" ] && echo $$ >> "$ctl/overlap"
touch "$ctl/running"
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%%s","outcome":"ok"}\n' "$id"
done
linger=
[ -e "$ctl/linger" ] && linger=1
printf '{"put":["inbox","ending"],"value":%%s}\n' "$$"
[ -n "$linger" ] && cat "$ctl/gate" > /dev/null
rm -f "$ctl/running"
`

const callManifest = `name  = "desk"
title = "Desk"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "on-call"

[command.reply]
effect  = "act"
allow   = ["person"]
program = "adapter"
`

func callPIDs(t *testing.T, ctl string) []int {
	t.Helper()
	content, err := os.ReadFile(filepath.Join(ctl, "pids"))
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		t.Fatal(err)
	}
	var pids []int
	for _, line := range strings.Fields(string(content)) {
		pid, err := strconv.Atoi(line)
		if err != nil {
			t.Fatal(err)
		}
		pids = append(pids, pid)
	}
	return pids
}

func TestAProgramThatStartsOnACallRunsOneProcessOnlyWhileACallIsOpen(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := w.Path("call-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	folder := newModuleFolder(t, cli, "desk")
	if err := os.Remove(filepath.Join(folder, "desk.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": callManifest, "adapter": fmt.Sprintf(callAdapter, ctl)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	runFolder(t, cli, "desk")
	profile := awaitModuleSource(app, mark, "desk", 1).ProfileID
	listed := func() protocol.ModuleProgramListing {
		t.Helper()
		programs := asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{Module: "desk"}).Programs
		if len(programs) != 1 {
			t.Fatalf("module programs desk = %+v, want the adapter alone", programs)
		}
		return programs[0]
	}

	if pushed := listed(); pushed.State != protocol.ModuleProgramStateWaiting || pushed.Pid != nil {
		t.Fatalf("after the first push module programs lists %+v, want it waiting for a call with no process", pushed)
	}
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "desk", Program: "adapter"})
	if stopped := runReply(app, profile, "r-stopped", "hello"); stopped.Success || !strings.Contains(protocol.Deref(stopped.Error), "is not running") {
		t.Fatalf("a call while the adapter is stopped = %+v, want it refused as not running", stopped)
	}
	started := asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "desk", Program: "adapter"}).Programs
	if len(started) != 1 || started[0].State != protocol.ModuleProgramStateWaiting || started[0].Pid != nil || !started[0].OnCall {
		t.Fatalf("module start desk adapter = %+v, want it waiting for a call with no process", started)
	}
	if pids := callPIDs(t, ctl); pids != nil {
		t.Fatalf("processes %v ran before any call, want none", pids)
	}

	ended := w.PassesOf(pausepoint.ModuleProgramEnded)
	ranAs(t, runReply(app, profile, "r-1", "hello"), protocol.ModuleCommandOutcomeOk, "")
	<-ended
	first := callPIDs(t, ctl)
	if len(first) != 1 || procreap.ProcessAlive(first[0]) {
		t.Fatalf("after one call the processes were %v, alive: %v; want one that ended once it answered", first, len(first) == 1 && procreap.ProcessAlive(first[0]))
	}
	if after := listed(); after.State != protocol.ModuleProgramStateWaiting || after.Pid != nil {
		t.Fatalf("after its call ended the adapter is %+v, want waiting with no process", after)
	}

	if err := os.WriteFile(filepath.Join(ctl, "linger"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	gate := filepath.Join(ctl, "gate")
	if err := syscall.Mkfifo(gate, 0o644); err != nil {
		t.Fatal(err)
	}
	mark = len(app.Log())
	ranAs(t, runReply(app, profile, "r-2", "hello"), protocol.ModuleCommandOutcomeOk, "")
	ending := testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "desk" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/ending" && pidOf(app, m.Changes[0].Value) != first[0]
	})
	second := pidOf(app, ending.Changes[0].Value)
	awaits := w.PassesOf(pausepoint.ModuleCallAwaitsEnd)
	requestID := uuid.NewString()
	app.Send(protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: profile, Module: "desk", Command: "reply",
		Args: protocol.RecordUnknown{"text": "hello"}, RunID: "r-3", RequestID: protocol.Ptr(requestID)})
	<-awaits
	if pids := callPIDs(t, ctl); len(pids) != 2 || !procreap.ProcessAlive(second) {
		t.Fatalf("while process %d ends, a call that came saw processes %v, want only the ending one", second, pids)
	}
	if err := os.Remove(filepath.Join(ctl, "linger")); err != nil {
		t.Fatal(err)
	}
	secondEnded := w.PauseAt(pausepoint.ModuleProgramEnded)
	opened, err := os.OpenFile(gate, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	opened.Close()
	secondEnded.Await()
	ended = w.PassesOf(pausepoint.ModuleProgramEnded)
	secondEnded.Release()
	ranAs(t, testworld.AwaitSince(app, mark, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool {
		return protocol.Deref(m.RequestID) == requestID
	}), protocol.ModuleCommandOutcomeOk, "")
	<-ended
	all := callPIDs(t, ctl)
	if len(all) != 3 || slices.Contains(all[:2], all[2]) {
		t.Fatalf("three calls ran in processes %v, want a new one for the call that came while the second ended", all)
	}
	if overlap, err := os.ReadFile(filepath.Join(ctl, "overlap")); !os.IsNotExist(err) {
		t.Fatalf("process %s started while another still ran (%v), want never two at once", strings.TrimSpace(string(overlap)), err)
	}

	if err := os.WriteFile(filepath.Join(ctl, "linger"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	mark = len(app.Log())
	ranAs(t, runReply(app, profile, "r-4", "hello"), protocol.ModuleCommandOutcomeOk, "")
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "desk" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/ending" && pidOf(app, m.Changes[0].Value) != all[2]
	})
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "desk", Program: "adapter"})
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "desk", Program: "adapter"})
	awaits = w.PassesOf(pausepoint.ModuleCallAwaitsEnd)
	requestID = uuid.NewString()
	app.Send(protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: profile, Module: "desk", Command: "reply",
		Args: protocol.RecordUnknown{"text": "hello"}, RunID: "r-5", RequestID: protocol.Ptr(requestID)})
	<-awaits
	if err := os.Remove(filepath.Join(ctl, "linger")); err != nil {
		t.Fatal(err)
	}
	opened, err = os.OpenFile(gate, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	opened.Close()
	ranAs(t, testworld.AwaitSince(app, mark, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool {
		return protocol.Deref(m.RequestID) == requestID
	}), protocol.ModuleCommandOutcomeOk, "")
	if overlap, err := os.ReadFile(filepath.Join(ctl, "overlap")); !os.IsNotExist(err) {
		t.Fatalf("after a stop and a start, process %s started while the stopped one still ran (%v), want it to wait", strings.TrimSpace(string(overlap)), err)
	}

	writeModuleFiles(t, folder, map[string]string{"module.toml": strings.Replace(callManifest, `when = "on-call"`, `every = "5m"`, 1)})
	code, message := refusedFolder(t, cli, "desk")
	if code != string(modules.CodeBadManifest) || !strings.Contains(message, `program "adapter" runs every 5m0s and takes no calls`) {
		t.Fatalf("applying a command for a program that runs every 5m: refusal %s %q, want bad_manifest naming on-call", code, message)
	}
}
