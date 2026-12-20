package daemon_test

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/pausepoint"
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
  id=$(printf '%%s\n' "$line" | sed 's/.*"call":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" >> %[1]q/calls
  case "$line" in
    *'"text":"refuse"'*) printf '{"done":"%%s","outcome":"refused","reason":"no such chat"}\n' "$id" ;;
    *'"text":"unsure"'*) printf '{"done":"%%s","outcome":"unknown","reason":"Telegram did not confirm the send"}\n' "$id" ;;
    *'"text":"die"'*) exit 3 ;;
    *'"text":"hang"'*) printf '{"put":["inbox","hanging"],"value":"%%s"}\n' "$id" ;;
    *) printf '{"done":"%%s","outcome":"ok"}\n' "$id" ;;
  esac
done
`

const deskManifest = `name  = "desk"
title = "Desk"

[data.inbox]

[program.adapter]
run   = ["./adapter"]
start = "always"

[command.reply]
effect  = "act"
by      = ["person"]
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
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "desk"})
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
	return strings.Count(string(content), fmt.Sprintf(`"call":%q`, runID))
}

func TestAModuleCommandAnswersOkRefusedOrUnknownAndNeverRunsARunTwice(t *testing.T) {
	inProcess(t, needsDaemonHook)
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
	storeClosing, programEnded := w.PauseAt(pausepoint.DaemonStoreClosing), w.PassesOf(pausepoint.ModuleProgramEnded)
	stopped := w.beginStop(t)
	storeClosing.Await()
	<-programEnded
	storeClosing.Release()
	stopped()
	w.start()
	app = w.App()
	ranAs(t, runReply(app, profile, "r-hang", "hang"), protocol.ModuleCommandOutcomeUnknown, "attn restarted while it ran")
	if n := callsOf(t, calls, "r-hang"); n != 1 {
		t.Fatalf("the program received run r-hang %d times, want once: a run the home stopped watching is unknown, not run again", n)
	}
}
