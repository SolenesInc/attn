package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

// deskAdapter answers each call by its text: "refuse" is refused, "unsure" is unknown with the
// adapter's own reason, as when the service it sends to never confirmed, "die" makes it crash before
// it answers, "hang" never answers but puts the run id in its data, and anything else is done.
const deskAdapter = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" >> %[1]q/calls
  case "$line" in
    *'"text":"refuse"'*) printf '{"run":"%%s","outcome":"refused","reason":"no such chat"}\n' "$id" ;;
    *'"text":"unsure"'*) printf '{"run":"%%s","outcome":"unknown","reason":"Telegram did not confirm the send"}\n' "$id" ;;
    *'"text":"die"'*) exit 3 ;;
    *'"text":"hang"'*) printf '{"put":["inbox","hanging"],"value":"%%s"}\n' "$id" ;;
    *) printf '{"run":"%%s","outcome":"ok"}\n' "$id" ;;
  esac
done
`

const deskManifest = `name  = "desk"
title = "Desk"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.reply]
effect  = "act"
allow   = ["person"]
program = "adapter"
`

func newDeskModule(t *testing.T, w *world, app *testworld.Peer, cli *client.Client) (calls, profile string) {
	t.Helper()
	ctl := w.Path("desk-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	folder := newModuleFolder(t, cli, "desk")
	if err := os.Remove(filepath.Join(folder, "desk.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": deskManifest, "adapter": fmt.Sprintf(deskAdapter, ctl)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	runFolder(t, cli, "desk")
	profile = awaitModuleSource(app, mark, "desk", 1).ProfileID
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "desk", Program: "adapter"})
	return filepath.Join(ctl, "calls"), profile
}

func runReply(app *testworld.Peer, profile, runID, text string) protocol.RunModuleCommandResultEvent {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.RunModuleCommandMessage{
		Cmd: protocol.CmdRunModuleCommand, ProfileID: profile, Module: "desk", Command: "reply",
		Args: protocol.RecordUnknown{"text": text}, RunID: runID, RequestID: protocol.Ptr(requestID),
	}, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool { return protocol.Deref(m.RequestID) == requestID })
}

func ranAs(t *testing.T, ran protocol.RunModuleCommandResultEvent, outcome protocol.ModuleCommandOutcome, reason string) {
	t.Helper()
	if !ran.Success || ran.Result == nil || ran.Result.Outcome != outcome || protocol.Deref(ran.Result.Reason) != reason {
		var got protocol.ModuleCommandRunResult
		if ran.Result != nil {
			got = *ran.Result
		}
		t.Fatalf("the run answered %s with reason %q (%s), want %s with reason %q", got.Outcome, protocol.Deref(got.Reason), protocol.Deref(ran.Error), outcome, reason)
	}
}

func callsOf(t *testing.T, calls, runID string) int {
	t.Helper()
	content, err := os.ReadFile(calls)
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	return strings.Count(string(content), fmt.Sprintf(`"run":%q`, runID))
}

func TestAModuleCommandAnswersOkRefusedOrUnknownAndNeverRunsARunTwice(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	calls, profile := newDeskModule(t, w, app, cli)

	ranAs(t, runReply(app, profile, "r-ok", "on my way"), protocol.ModuleCommandOutcomeOk, "")
	ranAs(t, runReply(app, profile, "r-refused", "refuse"), protocol.ModuleCommandOutcomeRefused, "no such chat")
	ranAs(t, runReply(app, profile, "r-unsure", "unsure"), protocol.ModuleCommandOutcomeUnknown, "Telegram did not confirm the send")
	ranAs(t, runReply(app, profile, "r-ok", "on my way"), protocol.ModuleCommandOutcomeOk, "")
	if n := callsOf(t, calls, "r-ok"); n != 1 {
		t.Fatalf("the program received run r-ok %d times, want once: a repeated run id answers from its record", n)
	}

	if code, _ := refusedModule(t, cli, "module run", command.ModuleRunArgs{Module: "desk", Command: "reply", Args: `{"text": "hi"}`, Run: "r-agent"}); code != "not_allowed" {
		t.Fatalf("an agent session ran reply, which names only the person: refusal %q, want not_allowed", code)
	}
	if n := callsOf(t, calls, "r-agent"); n != 0 {
		t.Fatalf("the program received the refused agent's run %d times, want never", n)
	}
	viaCLI := asPerson[protocol.ModuleCommandRunResult](t, cli, "module run", command.ModuleRunArgs{Module: "desk", Command: "reply", Args: `{"text": "from the terminal"}`})
	if viaCLI.Outcome != protocol.ModuleCommandOutcomeOk || viaCLI.RunID == "" {
		t.Fatalf("attn module run as the person = %+v, want ok under a new run id", viaCLI)
	}

	armings := w.clock.Armings()
	ranAs(t, runReply(app, profile, "r-die", "die"), protocol.ModuleCommandOutcomeUnknown, "the program ended before it answered")
	w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	w.advance(supervise.RestartBackoff[0])
	ranAs(t, runReply(app, profile, "r-die", "die"), protocol.ModuleCommandOutcomeUnknown, "the program ended before it answered")
	if n := callsOf(t, calls, "r-die"); n != 1 {
		t.Fatalf("the program received run r-die %d times, want once: attn repeats nothing by itself", n)
	}

	mark := len(app.Log())
	requestID := uuid.NewString()
	app.Send(protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: profile, Module: "desk", Command: "reply",
		Args: protocol.RecordUnknown{"text": "hang"}, RunID: "r-hang", RequestID: protocol.Ptr(requestID)})
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/hanging" && m.Changes[0].Value == "r-hang"
	})
	w.stopMidWork()
	w.start()
	app = w.App()
	ranAs(t, runReply(app, profile, "r-hang", "hang"), protocol.ModuleCommandOutcomeUnknown, "attn restarted while it ran")
	if n := callsOf(t, calls, "r-hang"); n != 1 {
		t.Fatalf("the program received run r-hang %d times, want once: a run the home stopped watching is unknown, not run again", n)
	}
}

// heldAdapter answers a "hold" only once a "release" comes, and puts the id of the run it holds in its data.
const heldAdapter = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" >> %[1]q/calls
  case "$line" in
    *'"command":"hold"'*) held=$id; printf '{"put":["inbox","held"],"value":"%%s"}\n' "$id" ;;
    *'"command":"release"'*) printf '{"run":"%%s","outcome":"ok","result":"held"}\n{"run":"%%s","outcome":"ok"}\n' "$held" "$id" ;;
    *) printf '{"run":"%%s","outcome":"ok"}\n' "$id" ;;
  esac
done
`

const heldManifest = `name  = "%s"
title = "Held"

[data.inbox]

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.hold]
effect  = "record"
allow   = ["person"]
program = "adapter"
result  = "string"

[command.other]
effect  = "record"
allow   = ["person"]
program = "adapter"

[command.release]
effect  = "record"
allow   = ["person"]
program = "adapter"
`

func TestACommandThatComesWhileAChangedProgramStartsAgainIsAnsweredByItsNewProcess(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl, folder := w.Path("desk-control"), w.Path("desk")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	adapter := fmt.Sprintf(callAdapter, ctl)
	writeModuleFiles(t, folder, map[string]string{"module.toml": deskManifest, "adapter": adapter})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	pushModule(t, cli, folder)
	profile := awaitModuleSource(app, 0, "desk", 1).ProfileID
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "desk", Program: "adapter"})
	ranAs(t, runReply(app, profile, "r-1", "hello"), protocol.ModuleCommandOutcomeOk, "")
	if err := os.WriteFile(filepath.Join(ctl, "linger"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	gate := filepath.Join(ctl, "gate")
	if err := syscall.Mkfifo(gate, 0o644); err != nil {
		t.Fatal(err)
	}
	askWhileItEnds := func(runID string) protocol.RunModuleCommandResultEvent {
		t.Helper()
		mark, requestID := len(app.Log()), uuid.NewString()
		awaits := w.PassesOf(pausepoint.ModuleCallAwaitsEnd)
		app.Send(protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: profile, Module: "desk", Command: "reply",
			Args: protocol.RecordUnknown{"text": "hello"}, RunID: runID, RequestID: protocol.Ptr(requestID)})
		<-awaits
		opened, err := os.OpenFile(gate, os.O_WRONLY, 0)
		if err != nil {
			t.Fatal(err)
		}
		opened.Close()
		return testworld.AwaitSince(app, mark, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool { return protocol.Deref(m.RequestID) == requestID })
	}

	writeModuleFiles(t, folder, map[string]string{"adapter": adapter + "# changed\n"})
	pushModule(t, cli, folder)
	ranAs(t, askWhileItEnds("r-2"), protocol.ModuleCommandOutcomeOk, "")
	if pids := callPIDs(t, ctl); len(pids) != 2 || procreap.ProcessAlive(pids[0]) || !procreap.ProcessAlive(pids[1]) {
		t.Fatalf("after a push that changed the adapter its processes were %v, want a new one that answered and the first one ended", pids)
	}

	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "desk", Program: "adapter"})
	if stopped := askWhileItEnds("r-3"); stopped.Success || !strings.Contains(protocol.Deref(stopped.Error), "is not running") {
		t.Fatalf("a command that came while a stopped adapter ended = %+v, want it refused as not running", stopped)
	}
	if pids := callPIDs(t, ctl); len(pids) != 2 {
		t.Fatalf("a command started the stopped adapter: its processes were %v", pids)
	}
}

func newHeldModule(t *testing.T, w *world, app *testworld.Peer, cli *client.Client, name string) (calls, profile string) {
	t.Helper()
	ctl := w.Path(name + "-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	folder := newModuleFolder(t, cli, name)
	if err := os.Remove(filepath.Join(folder, name+".luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": fmt.Sprintf(heldManifest, name), "adapter": fmt.Sprintf(heldAdapter, ctl)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	runFolder(t, cli, name)
	profile = awaitModuleSource(app, mark, name, 1).ProfileID
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: name, Program: "adapter"})
	return filepath.Join(ctl, "calls"), profile
}

func TestARunIDIsRefusedForAnotherCommandWhileItsRunIsHeldAndAfterItEnds(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	calls, profile := newHeldModule(t, w, app, cli, "holder")
	otherCalls, _ := newHeldModule(t, w, app, cli, "bystander")

	run := func(module, name, runID string) protocol.RunModuleCommandMessage {
		return protocol.RunModuleCommandMessage{Cmd: protocol.CmdRunModuleCommand, ProfileID: profile,
			Module: module, Command: name, RunID: runID, RequestID: protocol.Ptr(uuid.NewString())}
	}
	answered := func(asked protocol.RunModuleCommandMessage) func(protocol.RunModuleCommandResultEvent) bool {
		return func(e protocol.RunModuleCommandResultEvent) bool {
			return protocol.Deref(e.RequestID) == *asked.RequestID
		}
	}
	refusesOthers := func(when string) {
		t.Helper()
		for _, other := range []struct{ module, command string }{{"holder", "other"}, {"bystander", "hold"}} {
			asked := run(other.module, other.command, "r-held")
			got := testworld.Request(app, asked, protocol.EventRunModuleCommandResult, answered(asked))
			if got.Success || got.Result != nil || !strings.Contains(protocol.Deref(got.Error), "command hold of holder") {
				t.Fatalf("%s of %s under the id of a run of hold of holder %s: success %t, error %q, want a refusal that names that run", other.command, other.module, when, got.Success, protocol.Deref(got.Error))
			}
		}
	}

	mark := len(app.Log())
	first, retry := run("holder", "hold", "r-held"), run("holder", "hold", "r-held")
	app.Send(first)
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/held" && m.Changes[0].Value == "r-held"
	})
	app.Send(retry)
	refusesOthers("while it is held")

	release := run("holder", "release", "r-release")
	app.Send(release)
	for _, asked := range []protocol.RunModuleCommandMessage{first, retry} {
		got := testworld.AwaitSince(app, mark, protocol.EventRunModuleCommandResult, answered(asked))
		ranAs(t, got, protocol.ModuleCommandOutcomeOk, "")
		if got.Result.Command != "hold" || got.Result.Result != "held" {
			t.Fatalf("a caller of the held run got %+v, want hold with result held", *got.Result)
		}
	}
	refusesOthers("after it ended")

	if n := callsOf(t, calls, "r-held"); n != 1 {
		t.Fatalf("holder received run r-held %d times, want once", n)
	}
	if n := callsOf(t, otherCalls, "r-held"); n != 0 {
		t.Fatalf("bystander received run r-held %d times, want never", n)
	}
}
