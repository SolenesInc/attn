package daemon_test

import (
	"encoding/json"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

const pollProgram = `
[program.poll]
run   = ["./poll"]
every = "1m"
`

const pollScript = "#!/bin/sh\nprintf '{\"put\":[\"inbox\",\"polled\"],\"value\":%s}\\n' \"$$\"\n"

type screenPrograms map[string]protocol.ModuleProgramStatus

func screenProgramsOf(programs []protocol.ModuleScreenProgram) screenPrograms {
	states := screenPrograms{}
	for _, program := range programs {
		states[program.Program] = program.State
	}
	return states
}

func awaitScreenPrograms(app *testworld.Peer, mark int, want screenPrograms) {
	app.T.Helper()
	testworld.AwaitSince(app, mark, protocol.EventModulePrograms, func(m protocol.ModuleProgramsEvent) bool {
		return m.Module == "feed" && maps.Equal(screenProgramsOf(m.Programs), want)
	})
}

// awaitConnectedProgramStarted returns once a newly connected app knows that a program of when = "always" has started:
// with its modules when it started before, or from the event that says so when it starts after. Any other program is
// listed as started before it runs.
func awaitConnectedProgramStarted(app *testworld.Peer, module, program string) {
	app.T.Helper()
	started := func(programs []protocol.ModuleScreenProgram) bool {
		return screenProgramsOf(programs)[program] == protocol.ModuleProgramStatusStarted
	}
	if slices.ContainsFunc(awaitEveryModule(app, 0), func(loaded protocol.ModuleLoaded) bool {
		return loaded.Module == module && started(loaded.Programs)
	}) {
		return
	}
	testworld.AwaitSince(app, 0, protocol.EventModulePrograms, func(m protocol.ModuleProgramsEvent) bool {
		return m.Module == module && started(m.Programs)
	})
}

func awaitPolled(app *testworld.Peer, mark int) {
	app.T.Helper()
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "feed" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/polled"
	})
}

func programsMessagesSince(t *testing.T, app *testworld.Peer, mark int) int {
	t.Helper()
	count := 0
	for _, raw := range app.Log()[mark:] {
		var header struct {
			Event string `json:"event"`
		}
		if err := json.Unmarshal(raw, &header); err != nil {
			t.Fatal(err)
		}
		if header.Event == protocol.EventModulePrograms {
			count++
		}
	}
	return count
}

func TestAScreenHearsAProgramStartStopChangeAndCrashButNothingAsATimedOneRuns(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := moduleFolder(t, cli, "feed")
	writeModuleFiles(t, folder, map[string]string{"module.toml": feedManifest + pollProgram, "poll": pollScript})
	if err := os.Chmod(filepath.Join(folder, "poll"), 0o755); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	runFolder(t, cli, "feed")
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStopped, "poll": protocol.ModuleProgramStatusStopped})

	armings := w.clock.Armings()
	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "poll"})
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStopped, "poll": protocol.ModuleProgramStatusStarted})
	awaitPolled(app, mark)
	w.awaitArmedSince("module-program-every", armings)
	quiet := len(app.Log())
	for run := 0; run < 2; run++ {
		armings, mark = w.clock.Armings(), len(app.Log())
		w.advance(time.Minute)
		awaitPolled(app, mark)
		w.awaitArmedSince("module-program-every", armings)
	}
	if n := programsMessagesSince(t, app, quiet); n != 0 {
		t.Fatalf("the home sent %d program states across two runs of poll, want none: its state stayed started", n)
	}

	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStarted, "poll": protocol.ModuleProgramStatusStarted})

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"settings.json": "{}"})
	runFolder(t, cli, "feed")
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusChanged, "poll": protocol.ModuleProgramStatusChanged})

	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed"})
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStarted, "poll": protocol.ModuleProgramStatusStarted})
	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"})
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusStopped, "poll": protocol.ModuleProgramStatusStarted})

	if err := os.WriteFile(filepath.Join(ctl, "crash"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	armings = w.clock.Armings()
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	for attempt := 1; attempt < supervise.DefaultGiveUpAfter; attempt++ {
		armings = w.clock.Armings()
		w.advance(supervise.RestartBackoff[len(supervise.RestartBackoff)-1])
		w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	}
	mark = len(app.Log())
	w.advance(supervise.RestartBackoff[len(supervise.RestartBackoff)-1])
	awaitScreenPrograms(app, mark, screenPrograms{"adapter": protocol.ModuleProgramStatusCrashed, "poll": protocol.ModuleProgramStatusStarted})

	connected := awaitEveryModule(w.App(), 0)
	feed := connected[slices.IndexFunc(connected, func(m protocol.ModuleLoaded) bool { return m.Module == "feed" })]
	if got, want := screenProgramsOf(feed.Programs), (screenPrograms{"adapter": protocol.ModuleProgramStatusCrashed, "poll": protocol.ModuleProgramStatusStarted}); !maps.Equal(got, want) {
		t.Fatalf("an app connecting now was sent the program states %v, want %v", got, want)
	}
}
