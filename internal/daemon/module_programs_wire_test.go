package daemon_test

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/google/uuid"
	"github.com/victorarias/attn/internal/client"
	"github.com/victorarias/attn/internal/command"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

// feedAdapter is a module program as a person writes one: it records its pid, leaves a cache beside
// itself as Python does, puts its pid into the module's data, and exits when its stdin closes. A file named crash in its control folder makes it
// exit at once; one named stubborn makes it outlive its stdin, as an adapter that holds a session
// file would; one named farewell makes it put a last value once its stdin closes, as an adapter
// that marks what it was still sending.
const feedAdapter = `#!/bin/sh
ctl=%q
echo $$ >> "$ctl/pids"
[ -f "$ctl/crash" ] && exit 3
mkdir -p __pycache__ && echo cache > __pycache__/adapter.pyc
printf '{"put":["inbox","files"],"value":"%%s"}\n' "$ATTN_MODULE_FILES"
printf '{"put":["inbox","pid"],"value":%%s}\n' "$$"
while IFS= read -r line; do :; done
[ -f "$ctl/farewell" ] && printf '{"put":["inbox","last"],"value":"stopped while sending"}\n'
[ -f "$ctl/stubborn" ] && exec sleep 86400
exit 0
`

const feedManifest = `name  = "feed"
title = "Feed"

[data.inbox]

[data.notes]
saved = true
allow = ["person", "agent"]

[program.adapter]
run  = ["./adapter"]
when = "always"
`

func newFeedModule(t *testing.T, w *world, cli *client.Client) (ctl string) {
	t.Helper()
	ctl = w.Path("adapter-control")
	if err := os.MkdirAll(ctl, 0o755); err != nil {
		t.Fatal(err)
	}
	folder := newModuleFolder(t, cli, "feed")
	if err := os.Remove(filepath.Join(folder, "feed.luau")); err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, folder, map[string]string{"module.toml": feedManifest, "adapter": fmt.Sprintf(feedAdapter, ctl)})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"}); !applied.Applied {
		t.Fatalf("apply = %+v, want feed applied", applied)
	}
	return ctl
}

func asPerson[T any](t *testing.T, cli *client.Client, name string, args any) T {
	t.Helper()
	var out T
	if err := cli.RunCommand(name, "", args, &out); err != nil {
		t.Fatalf("%s as the person: %v", name, err)
	}
	return out
}

func feedProgram(t *testing.T, cli *client.Client) protocol.ModuleProgramListing {
	t.Helper()
	listed := asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{Module: "feed"})
	if len(listed.Programs) != 1 {
		t.Fatalf("module programs feed = %+v, want the adapter alone", listed.Programs)
	}
	return listed.Programs[0]
}

func awaitAdapterPID(app *testworld.Peer, mark int) int {
	app.T.Helper()
	event := testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "feed" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/pid"
	})
	return pidOf(app, event.Changes[0].Value)
}

// awaitConnectedAdapterPID reads the adapter's pid from what a newly connected app receives: the
// whole inbox on connect when the adapter put it before, or its put when it comes after.
func awaitConnectedAdapterPID(app *testworld.Peer) int {
	app.T.Helper()
	var pid any
	testworld.AwaitSince(app, 0, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		for _, change := range m.Changes {
			switch path := strings.Join(change.Path, "/"); {
			case path == "inbox/pid":
				pid = change.Value
			case path == "inbox":
				if inbox, ok := change.Value.(map[string]any); ok {
					pid = inbox["pid"]
				}
			}
		}
		return m.Module == "feed" && pid != nil
	})
	return pidOf(app, pid)
}

func pidOf(app *testworld.Peer, value any) int {
	app.T.Helper()
	pid, ok := value.(float64)
	if !ok {
		app.T.Fatalf("the adapter put pid %v, want a number", value)
	}
	return int(pid)
}

func (w *world) awaitArmedSince(name stepclock.Name, armings uint64) {
	w.T.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), fakeagent.HangGuard)
	defer cancel()
	if !w.clock.AwaitArmedSince(ctx, name, armings) {
		w.T.Fatalf("no %s timer armed within %s", name, fakeagent.HangGuard)
	}
}

func alivePIDs(t *testing.T, ctl string) []int {
	t.Helper()
	content, err := os.ReadFile(filepath.Join(ctl, "pids"))
	if err != nil {
		t.Fatal(err)
	}
	var alive []int
	for _, line := range strings.Fields(string(content)) {
		pid, err := strconv.Atoi(line)
		if err != nil {
			t.Fatal(err)
		}
		if procreap.ProcessAlive(pid) {
			alive = append(alive, pid)
		}
	}
	return alive
}

func TestAnAppThatConnectsWhileAProgramStartsGetsWhatTheProgramPuts(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)

	launched := w.PauseAt(pausepoint.ModuleProgramLaunched)
	started := make(chan error, 1)
	go func() {
		started <- cli.RunCommand("module start", "", command.ModuleStartArgs{Module: "feed", Program: "adapter"}, &protocol.ModuleProgramsResult{})
	}()
	launched.Await()
	connecting := w.App()
	awaitModuleSource(connecting, 0, "feed", 1)
	launched.Release()
	awaitConnectedAdapterPID(connecting)
	if err := <-started; err != nil {
		t.Fatal(err)
	}
}

func TestAModuleProgramRunsWithNoScreenIsRestartedParkedAndStaysStoppedAcrossRestarts(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateStopped || got.Pid != nil {
		t.Fatalf("an applied program nobody started = %+v, want stopped with no process", got)
	}
	if code, _ := refusedModule(t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"}); code != "person_only" {
		t.Fatalf("an agent starting the program = %s, want person_only", code)
	}

	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	first := awaitAdapterPID(app, mark)
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateRunning || protocol.Deref(got.Pid) != first {
		t.Fatalf("after the start module programs shows %+v, want running as pid %d", got, first)
	}

	armings := w.clock.Armings()
	if err := syscall.Kill(first, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	mark = len(app.Log())
	w.advance(supervise.RestartBackoff[0])
	second := awaitAdapterPID(app, mark)
	if got := feedProgram(t, cli); second == first || got.Restarts != 1 || protocol.Deref(got.Pid) != second {
		t.Fatalf("after a crash module programs shows %+v, want pid %d restarted once", got, second)
	}

	if err := os.WriteFile(filepath.Join(ctl, "crash"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	armings = w.clock.Armings()
	if err := syscall.Kill(second, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	for attempt := 2; attempt < supervise.DefaultGiveUpAfter; attempt++ {
		armings = w.clock.Armings()
		w.advance(supervise.RestartBackoff[len(supervise.RestartBackoff)-1])
		w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	}
	mark = len(app.Log())
	w.advance(supervise.RestartBackoff[len(supervise.RestartBackoff)-1])
	testworld.AwaitSince(app, mark, protocol.EventNotificationsUpdated, func(m protocol.NotificationsUpdatedMessage) bool {
		return strings.Contains(protocol.Deref(m.CriticalTitle), "adapter of feed")
	})
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateCrashed || got.Pid != nil {
		t.Fatalf("after crashing at every start module programs shows %+v, want crashed", got)
	}

	if err := os.Remove(filepath.Join(ctl, "crash")); err != nil {
		t.Fatal(err)
	}
	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)
	if stopped := asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"}); stopped.Programs[0].State != protocol.ModuleProgramStateStopped {
		t.Fatalf("module stop = %+v, want stopped", stopped.Programs)
	}

	w.restart()
	app, cli = w.App(), w.Client()
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateStopped || got.Pid != nil {
		t.Fatalf("after the person stopped it and the home restarted, module programs shows %+v, want stopped", got)
	}

	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	outliving := awaitAdapterPID(app, mark)
	if err := os.WriteFile(filepath.Join(ctl, "stubborn"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	w.stop()
	if !procreap.ProcessAlive(outliving) {
		t.Fatalf("the stubborn adapter %d exited with its home; the test needs it to outlive the home", outliving)
	}
	if err := os.Remove(filepath.Join(ctl, "stubborn")); err != nil {
		t.Fatal(err)
	}
	w.start()
	app, cli = w.App(), w.Client()
	restarted := awaitConnectedAdapterPID(app)
	if alive := alivePIDs(t, ctl); len(alive) != 1 || alive[0] != restarted {
		t.Fatalf("after the home restarted, adapter processes %v are alive, want only %d", alive, restarted)
	}
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateRunning || protocol.Deref(got.Pid) != restarted {
		t.Fatalf("after the home restarted module programs shows %+v, want running as pid %d", got, restarted)
	}
}

func TestAChangedFileStopsAProgramUntilThePersonStartsItAgain(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)

	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{"settings.json": "{}"})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateChanged {
		t.Fatalf("after a changed file was applied module programs shows %+v, want changed", got)
	}
	w.restart()
	app, cli = w.App(), w.Client()
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateChanged || got.Pid != nil {
		t.Fatalf("after the home restarted module programs shows %+v, want changed and not running", got)
	}
	mark = len(app.Log())
	if started := setProgram(app, true); !started.Success || started.Program.State == protocol.ModuleProgramStateChanged {
		t.Fatalf("the person's start from the app = %+v, want the program started", started)
	}
	pid := awaitAdapterPID(app, mark)
	if stopped := setProgram(app, false); !stopped.Success || stopped.Program.State != protocol.ModuleProgramStateStopped {
		t.Fatalf("the person's stop from the app = %+v, want stopped", stopped)
	}
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateStopped {
		t.Fatalf("after the app stopped pid %d module programs shows %+v, want stopped", pid, got)
	}
	if listing := programFiles(t, cli); !strings.HasSuffix(listing, filepath.Join(".files", "feed")) {
		t.Fatalf("the adapter's ATTN_MODULE_FILES is %q, want the module's own files folder", listing)
	}
}

func TestAQuietProgramKeepsRunningPastTheStartDeadline(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{"adapter": fmt.Sprintf("#!/bin/sh\necho $$ >> %q/pids\ncat >/dev/null\n", ctl)})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})

	started := asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"}).Programs[0]
	w.advance(supervise.StartDeadline + time.Second)
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateRunning || protocol.Deref(got.Pid) != protocol.Deref(started.Pid) || got.Restarts != 0 {
		t.Fatalf("a program that has said nothing for %s shows %+v, want still running as pid %d with no restarts", supervise.StartDeadline, got, protocol.Deref(started.Pid))
	}
}

func TestAProgramThatRunsEverySoOftenRunsAgainAfterItsInterval(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{
		"module.toml": strings.Replace(feedManifest, `when = "always"`, `every = "1m"`, 1),
		"adapter":     fmt.Sprintf("#!/bin/sh\necho $$ >> %q/pids\nprintf '{\"put\":[\"inbox\",\"pid\"],\"value\":%%s}\\n' \"$$\"\n", ctl),
	})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})

	armings := w.clock.Armings()
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	first := awaitAdapterPID(app, mark)
	w.awaitArmedSince("module-program-every", armings)
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateWaiting || got.NextStartAt == nil || !strings.Contains(protocol.Deref(got.LastExit), "exit code 0") {
		t.Fatalf("between runs module programs shows %+v, want waiting for its next run after exiting 0", got)
	}
	mark = len(app.Log())
	w.advance(time.Minute)
	if second := awaitAdapterPID(app, mark); second == first {
		t.Fatalf("the second run put pid %d, the first run's", second)
	}
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"})
	if got := feedProgram(t, cli); got.State != protocol.ModuleProgramStateStopped || got.NextStartAt != nil {
		t.Fatalf("after the stop module programs shows %+v, want stopped with no next run", got)
	}
}

func TestAProgramThatWritesALineOverTheCapIsEndedAndItsLogSaysWhy(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{"adapter": fmt.Sprintf(`#!/bin/sh
echo $$ >> %q/pids
printf '{"put":["inbox","big"],"value":"'
head -c %d /dev/zero | tr '\0' a
printf '"}\n{"put":["inbox","after"],"value":1}\n'
cat >/dev/null
`, ctl, daemon.ModuleProgramLineMax)})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})

	armings := w.clock.Armings()
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	w.awaitArmedSince(stepclock.Name(supervise.TimerRestart), armings)
	listed := feedProgram(t, cli)
	log, err := os.ReadFile(listed.Log)
	if err != nil {
		t.Fatal(err)
	}
	if want := fmt.Sprintf("a line longer than %d bytes, so attn ends the program", daemon.ModuleProgramLineMax); !strings.Contains(string(log), want) {
		t.Fatalf("the program's log reads %q, want it to say %q", log, want)
	}
	for _, path := range []string{`["inbox","big"]`, `["inbox","after"]`} {
		if got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(path)}); got.Value != nil {
			t.Fatalf("%s holds %d bytes after a line over the cap, want nothing: attn read nothing past it", path, len(fmt.Sprint(got.Value)))
		}
	}
}

func TestWhatAProgramPutsAfterItIsStoppedCountsUntilItExits(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	if err := os.WriteFile(filepath.Join(ctl, "farewell"), nil, 0o644); err != nil {
		t.Fatal(err)
	}
	mark := len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	awaitAdapterPID(app, mark)

	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"})
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/last" && m.Changes[0].Value == "stopped while sending"
	})
	if got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["inbox","last"]`)}); got.Value != "stopped while sending" {
		t.Fatalf("module data get feed [\"inbox\",\"last\"] = %v, want what the program put as it stopped", got.Value)
	}
}

func setProgram(app *testworld.Peer, running bool) protocol.ModuleProgramSetResultEvent {
	app.T.Helper()
	requestID := uuid.NewString()
	return testworld.Request(app, protocol.ModuleProgramSetMessage{Cmd: protocol.CmdModuleProgramSet, Module: "feed", Program: "adapter", Running: running, RequestID: protocol.Ptr(requestID)},
		protocol.EventModuleProgramSetResult, func(m protocol.ModuleProgramSetResultEvent) bool { return protocol.Deref(m.RequestID) == requestID })
}

func programFiles(t *testing.T, cli *client.Client) string {
	t.Helper()
	got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["inbox","files"]`)})
	files, _ := got.Value.(string)
	return files
}

func TestAProgramsPutReachesTheAppAsOneChangeAndSavedDataSurvivesARestart(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newFeedModule(t, w, cli)
	put := func(session protocol.SessionID, path, value string) error {
		var out protocol.ModuleDataChangeResult
		return cli.RunCommand("module data put", session, command.ModuleDataPutArgs{Module: "feed", Path: json.RawMessage(path), Value: value}, &out)
	}
	mark := len(app.Log())
	if err := put("", `["inbox","chats","12"]`, `{"title": "Ada", "messages": {"880": "hi"}}`); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/chats/12"
	})

	mark = len(app.Log())
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	pid := awaitAdapterPID(app, mark)
	for _, raw := range app.Log()[mark:] {
		if strings.Contains(string(raw), protocol.EventModuleDataChanged) && strings.Contains(string(raw), "chats") {
			t.Fatalf("the program's one put sent the whole inbox to the app: %s", raw)
		}
	}
	if got := runModule[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["inbox","chats"]`)}); fmt.Sprint(got.Value) != "map[12:map[messages:map[880:hi] title:Ada]]" {
		t.Fatalf(`module data get feed ["inbox","chats"] = %v, want the chat the person put`, got.Value)
	}
	if got := runModule[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["inbox","pid"]`)}); pidOf(app, got.Value) != pid {
		t.Fatalf(`module data get feed ["inbox","pid"] = %v, want the program's pid %d`, got.Value, pid)
	}

	if code, message := docRefusal(put("s1", `["inbox","chats","13"]`, `"x"`)); code != "not_allowed" || !strings.Contains(message, "agent") {
		t.Fatalf("an agent writing inbox, which only the person may write = %s %q, want not_allowed naming the agent", code, message)
	}
	if code, _ := docRefusal(put("", `["outbox","x"]`, `1`)); code != "not_declared" {
		t.Fatalf("a put to undeclared data = %s, want not_declared", code)
	}
	mark = len(app.Log())
	if err := put("s1", `["notes","today"]`, `"call Ada"`); err != nil {
		t.Fatalf("an agent writing notes, which names agents: %v", err)
	}
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "notes/today" && m.Changes[0].Value == "call Ada"
	})

	asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed", Program: "adapter"})
	w.restart()
	app, cli = w.App(), w.Client()
	connected := testworld.AwaitSince(app, 0, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool { return m.Module == "feed" })
	if len(connected.Changes) != 1 || strings.Join(connected.Changes[0].Path, "/") != "notes" || fmt.Sprint(connected.Changes[0].Value) != "map[today:call Ada]" {
		t.Fatalf("after a restart the app received %+v, want the saved notes alone and no inbox, which is not saved", connected.Changes)
	}
	if got := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["notes","today"]`)}); got.Value != "call Ada" {
		t.Fatalf(`module data get feed ["notes","today"] after a restart = %v, want the saved value`, got.Value)
	}
	folder := protocol.Deref(asPerson[protocol.ModuleShowResult](t, cli, "module show", command.ModuleShowArgs{Module: "feed"}).Module.Folder)
	saved, err := os.ReadFile(filepath.Join(filepath.Dir(folder), ".data", "feed", "notes.json"))
	if err != nil || !strings.Contains(string(saved), `"today": "call Ada"`) {
		t.Fatalf("the saved notes file holds %q (%v), want the notes as JSON a person reads", saved, err)
	}

	mark = len(app.Log())
	writeModuleFiles(t, folder, map[string]string{"module.toml": strings.Replace(feedManifest, "[data.notes]\nsaved = true\nallow = [\"person\", \"agent\"]\n", "", 1)})
	asPerson[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "notes" && m.Changes[0].Value == nil
	})
	mark = len(app.Log())
	asPerson[protocol.ModuleResult](t, cli, "module undo", command.ModuleUndoArgs{Module: "feed"})
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "notes" && fmt.Sprint(m.Changes[0].Value) == "map[today:call Ada]"
	})
}

func TestModuleDataReadWhileAProgramPutsIntoItIsWhole(t *testing.T) {
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	ctl := newFeedModule(t, w, cli)
	folder := protocol.Deref(runModule[protocol.ModuleResult](t, cli, "module edit", command.ModuleEditArgs{Module: "feed"}).Module.Folder)
	writeModuleFiles(t, folder, map[string]string{"adapter": fmt.Sprintf(`#!/bin/sh
echo $$ >> %q/pids
i=0
while [ $i -lt %d ]; do
  printf '{"put":["inbox","chats","%%s"],"value":{"title":"chat %%s"}}\n' $i $i
  i=$((i+1))
done
printf '{"put":["inbox","done"],"value":true}\n'
cat >/dev/null
`, ctl, chatsPut)})
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})

	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "adapter"})
	for {
		inbox, _ := asPerson[protocol.ModuleDataResult](t, cli, "module data get", command.ModuleDataGetArgs{Module: "feed", Path: json.RawMessage(`["inbox"]`)}).Value.(map[string]any)
		if inbox["done"] == true {
			if chats, _ := inbox["chats"].(map[string]any); len(chats) != chatsPut {
				t.Fatalf("module data get feed inbox holds %d chats after the program's last put, want %d", len(chats), chatsPut)
			}
			return
		}
	}
}

// chatsPut is how many puts the program makes while module data get reads the same list: with reads
// unguarded, 3000 failed 6 of 6 runs under -race and 500 only 3 of 6; 0.6-1.7 s a run with -race.
const chatsPut = 3000

// pairAdapter puts its pid under its program's name, and once its stdin closes, its pid under ended-<name>.
const pairAdapter = `#!/bin/sh
printf '{"put":["inbox","%s"],"value":%s}\n' "$ATTN_MODULE_PROGRAM" "$$"
while IFS= read -r line; do :; done
printf '{"put":["inbox","ended-%s"],"value":%s}\n' "$ATTN_MODULE_PROGRAM" "$$"
`

const pairManifest = `name  = "feed"
title = "Feed"

[screen.feed]
script = "feed.luau"
place  = "tile"

[data.inbox]

[program.one]
run  = ["./adapter"]
when = "always"

[program.two]
run  = ["./adapter"]
when = "always"
`

func newPairModule(t *testing.T, cli *client.Client) string {
	t.Helper()
	folder := newModuleFolder(t, cli, "feed")
	writeModuleFiles(t, folder, map[string]string{"module.toml": pairManifest, "adapter": pairAdapter})
	if err := os.Chmod(filepath.Join(folder, "adapter"), 0o755); err != nil {
		t.Fatal(err)
	}
	runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"})
	return folder
}

func pairPrograms(t *testing.T, cli *client.Client) map[string]protocol.ModuleProgramListing {
	t.Helper()
	byName := map[string]protocol.ModuleProgramListing{}
	for _, program := range asPerson[protocol.ModuleProgramsResult](t, cli, "module programs", command.ModuleProgramsArgs{Module: "feed"}).Programs {
		byName[program.Program] = program
	}
	return byName
}

func awaitProgramEnded(app *testworld.Peer, mark int, program string) {
	app.T.Helper()
	testworld.AwaitSince(app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == "feed" && len(m.Changes) == 1 && strings.Join(m.Changes[0].Path, "/") == "inbox/ended-"+program
	})
}

func applyPair(t *testing.T, cli *client.Client, folder string, files map[string]string) {
	t.Helper()
	writeModuleFiles(t, folder, files)
	if applied := runModule[protocol.ModuleApplyResult](t, cli, "module apply", command.ModuleApplyArgs{Module: "feed"}); !applied.Applied {
		t.Fatalf("apply = %+v, want a new version", applied)
	}
}

func TestModulesLeaveProgramsRunningWhenAScreenChangesAndStopOnlyTheProgramWhoseEntryChanges(t *testing.T) {
	inProcess(t, needsTrace)
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	folder := newPairModule(t, cli)
	started := asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed"}).Programs
	pids := map[string]int{}
	for _, program := range started {
		pids[program.Program] = protocol.Deref(program.Pid)
	}
	if len(pids) != 2 || pids["one"] == 0 || pids["two"] == 0 {
		t.Fatalf("module start feed = %+v, want one and two started with their processes", started)
	}

	script, err := os.ReadFile(filepath.Join(folder, "feed.luau"))
	if err != nil {
		t.Fatal(err)
	}
	applyPair(t, cli, folder, map[string]string{
		"feed.luau":   "local restyled = true\n" + string(script),
		"module.toml": strings.Replace(pairManifest, `place  = "tile"`, "place  = \"tile\"\n\n[data.notes]", 1),
	})
	for name, program := range pairPrograms(t, cli) {
		if program.State != protocol.ModuleProgramStateRunning || protocol.Deref(program.Pid) != pids[name] {
			t.Fatalf("after a version that changes only the screen and the data, %s is %+v, want still running as pid %d", name, program, pids[name])
		}
	}

	mark := len(app.Log())
	applyPair(t, cli, folder, map[string]string{"module.toml": strings.Replace(pairManifest, "[program.two]\nrun  = [\"./adapter\"]", "[program.two]\nrun  = [\"./adapter\", \"--quiet\"]", 1)})
	awaitProgramEnded(app, mark, "two")
	listed := pairPrograms(t, cli)
	if one := listed["one"]; one.State != protocol.ModuleProgramStateRunning || protocol.Deref(one.Pid) != pids["one"] {
		t.Fatalf("after a version that changes two's entry, one is %+v, want still running as pid %d", one, pids["one"])
	}
	if two := listed["two"]; two.State != protocol.ModuleProgramStateChanged {
		t.Fatalf("after a version that changes two's entry, two is %+v, want changed", two)
	}

	mark = len(app.Log())
	applyPair(t, cli, folder, map[string]string{"adapter": pairAdapter + "exit 0\n"})
	awaitProgramEnded(app, mark, "one")
	for name, program := range pairPrograms(t, cli) {
		if program.State != protocol.ModuleProgramStateChanged {
			t.Fatalf("after a version that changes the adapter, %s is %+v, want changed", name, program)
		}
	}

	singleManifest := `name  = "feed"
title = "Feed"

[screen.feed]
script = "feed.luau"
place  = "tile"

[data.inbox]

[program.one]
run  = ["./adapter"]
when = "always"
`
	applyPair(t, cli, folder, map[string]string{
		"module.toml": singleManifest,
		"adapter":     pairAdapter,
		"feed.luau":   "local ui = require(\"@rune/ui\")\nlocal helper = require(\"./helper\")\nreturn { render = function() return ui.text(helper.text) end }\n",
		"helper.luau": "return { text = \"v1\" }\n",
	})
	started = asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "one"}).Programs
	pid1 := protocol.Deref(started[0].Pid)
	if started[0].State != protocol.ModuleProgramStateRunning || pid1 == 0 {
		t.Fatalf("start non-Luau program = %+v, want running with pid", started[0])
	}

	applyPair(t, cli, folder, map[string]string{"helper.luau": "return { text = \"v2\" }\n"})
	if got := pairPrograms(t, cli)["one"]; got.State != protocol.ModuleProgramStateRunning || protocol.Deref(got.Pid) != pid1 {
		t.Fatalf("when only module.toml names luau, helper.luau edit changed one = %+v, want still running with pid %d", got, pid1)
	}

	mark = len(app.Log())
	applyPair(t, cli, folder, map[string]string{"adapter": pairAdapter + "# runs luau helper.luau\n"})
	awaitProgramEnded(app, mark, "one")
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "one"})

	mark = len(app.Log())
	applyPair(t, cli, folder, map[string]string{"helper.luau": "return { text = \"v3\" }\n"})
	awaitProgramEnded(app, mark, "one")
	if got := pairPrograms(t, cli)["one"]; got.State != protocol.ModuleProgramStateChanged {
		t.Fatalf("with wrapper mentioning luau, helper.luau edit left one = %+v, want changed", got)
	}

	luauRunManifest := strings.Replace(singleManifest, `run  = ["./adapter"]`, `run  = ["./adapter", "x.luau"]`, 1)
	applyPair(t, cli, folder, map[string]string{
		"module.toml": luauRunManifest,
		"adapter":     pairAdapter,
		"x.luau":      "return 1\n",
	})
	asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed", Program: "one"})
	mark = len(app.Log())
	applyPair(t, cli, folder, map[string]string{"helper.luau": "return { text = \"v4\" }\n"})
	awaitProgramEnded(app, mark, "one")
	if got := pairPrograms(t, cli)["one"]; got.State != protocol.ModuleProgramStateChanged {
		t.Fatalf("with run line naming luau, helper.luau edit left one = %+v, want changed", got)
	}
}

func TestModulesLetThePersonStartAndStopEveryProgramOfAModuleAtOnce(t *testing.T) {
	inProcess(t, needsTrace)
	requireModuleChecker(t)
	w := newWorld(t)
	app, cli := w.App(), w.Client()
	placeSessions(t, w, app, cli, "s1")
	setSetting(t, app, "modules_enabled", "true")
	newPairModule(t, cli)
	if code, _ := refusedModule(t, cli, "module start", command.ModuleStartArgs{Module: "feed"}); code != "person_only" {
		t.Fatalf("an agent starting every program = %s, want person_only", code)
	}
	for name, program := range pairPrograms(t, cli) {
		if program.State != protocol.ModuleProgramStateStopped {
			t.Fatalf("after the agent's refused start, %s is %+v, want stopped", name, program)
		}
	}

	started := asPerson[protocol.ModuleProgramsResult](t, cli, "module start", command.ModuleStartArgs{Module: "feed"}).Programs
	if len(started) != 2 || started[0].Program != "one" || started[1].Program != "two" {
		t.Fatalf("module start feed = %+v, want one and two", started)
	}
	for _, program := range started {
		if program.State != protocol.ModuleProgramStateRunning || program.Pid == nil {
			t.Fatalf("module start feed lists %+v, want it running", program)
		}
	}

	mark := len(app.Log())
	stopped := asPerson[protocol.ModuleProgramsResult](t, cli, "module stop", command.ModuleStopArgs{Module: "feed"}).Programs
	awaitProgramEnded(app, mark, "one")
	awaitProgramEnded(app, mark, "two")
	if len(stopped) != 2 {
		t.Fatalf("module stop feed = %+v, want one and two", stopped)
	}
	for _, program := range stopped {
		if program.State != protocol.ModuleProgramStateStopped {
			t.Fatalf("module stop feed lists %+v, want it stopped", program)
		}
	}
	w.restart()
	cli = w.Client()
	for name, program := range pairPrograms(t, cli) {
		if program.State != protocol.ModuleProgramStateStopped || program.Pid != nil {
			t.Fatalf("after the stop and a restart of the home, %s is %+v, want stopped", name, program)
		}
	}
}
