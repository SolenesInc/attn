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
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

// deskWorker is a program that says in which process it runs. Its control folder has one folder for the home and one for
// the outpost. There it notes its pid, and an overlap when it starts while another process of it runs beside it. It
// answers hold only once its stdin has closed, after which it saves its pid and waits for the fifo named gate, if any. A
// file named stubborn makes it outlive its stdin.
const deskWorker = `#!/bin/sh
case "$PWD" in *.outpost*) at=outpost ;; *) at=home ;; esac
ctl=%q/$at
[ -e "$ctl/crash" ] && exit 1
echo $$ >> "$ctl/pids"
[ -e "$ctl/running" ] && echo $$ >> "$ctl/overlap"
touch "$ctl/running"
held=
answer() { printf '{"run":"%%s","outcome":"ok","result":%%s}\n' "$1" "$$"; }
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  case "$line" in
    *'"command":"hold"'*) held=$id; echo held > "$ctl/holds" ;;
    *'"command":"flood"'*) head -c %d /dev/zero | tr '\0' a; echo ;;
    *) answer "$id" ;;
  esac
done
[ -n "$held" ] && answer "$held"
printf '{"put":["last","%%s"],"value":%%s}\n' "$at" "$$"
[ -p "$ctl/gate" ] && cat "$ctl/gate" > /dev/null
[ -e "$ctl/stubborn" ] && sleep 86400
rm -f "$ctl/running"
`

const workerManifest = `name  = "desk"
title = "Desk"

[data.last]

[program.worker]
run  = ["./worker"]
when = "always"

[command.who]
effect  = "act"
allow   = ["person"]
program = "worker"
result  = "integer"

[command.hold]
effect  = "act"
allow   = ["person"]
program = "worker"
result  = "integer"

[command.flood]
effect  = "act"
allow   = ["person"]
program = "worker"
result  = "integer"
`

// outpostDesk is a home whose app shows a module's tile for a file on its outpost.
type outpostDesk struct {
	t             *testing.T
	home, outpost *testworld.Stack
	pair          *testworld.OutpostPair
	app           *testworld.Peer
	profile       string
	module        string
	folder        string
	file          string
	ctl           string
}

func connectOutpostDesk(t *testing.T, prepare func(home *testworld.Stack)) *outpostDesk {
	t.Helper()
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	home.Vars = append(home.Vars, "ATTN_MODULE_CHECK_BIN="+os.Getenv("ATTN_MODULE_CHECK_BIN"))
	if prepare != nil {
		prepare(home)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.Start()
	setSetting(t, pair.App, "modules_enabled", "true")
	return &outpostDesk{t: t, home: home, outpost: outpost, pair: pair, app: pair.App, file: outpost.Path("cities.csv")}
}

func (d *outpostDesk) attn(args ...string) testworld.Result {
	d.t.Helper()
	ran := d.home.Attn(args...)
	if ran.Code != 0 {
		d.t.Fatalf("attn %q exited %d: %s", args, ran.Code, ran.Stderr)
	}
	return ran
}

func (d *outpostDesk) push(module string, files map[string]string) {
	d.t.Helper()
	d.module, d.folder = module, filepath.Join(d.t.TempDir(), module)
	mark := len(d.app.Log())
	writeModuleFiles(d.t, d.folder, files)
	d.attn("module", "push", d.folder)
	d.profile = awaitModuleSource(d.app, mark, module, 1).ProfileID
}

// newOutpostDesk pushes the module desk, whose program is deskWorker.
func newOutpostDesk(t *testing.T, prepare func(home *testworld.Stack), more map[string]string) *outpostDesk {
	t.Helper()
	d := connectOutpostDesk(t, prepare)
	d.ctl = filepath.Join(t.TempDir(), "control")
	for _, at := range []string{"home", "outpost"} {
		if err := os.MkdirAll(filepath.Join(d.ctl, at), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := syscall.Mkfifo(d.there("holds"), 0o600); err != nil {
		t.Fatal(err)
	}
	files := map[string]string{"module.toml": workerManifest, "worker": fmt.Sprintf(deskWorker, d.ctl, daemon.ModuleProgramLineMax+1)}
	for name, content := range more {
		files[name] = content
	}
	d.push("desk", files)
	return d
}

func (d *outpostDesk) there(name string) string { return filepath.Join(d.ctl, "outpost", name) }

// run asks for a command from the tile and returns what waits for its answer.
func (d *outpostDesk) run(name string, args protocol.RecordUnknown) func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	return d.runOn(&protocol.ModuleRunTile{DesktopID: "asks", TileID: "a-1-screen", Subject: map[string]any{"path": d.file, "machine": d.pair.Host}}, name, args)
}

func (d *outpostDesk) runOn(tile *protocol.ModuleRunTile, name string, args protocol.RecordUnknown) func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	request := uuid.NewString()
	d.app.Send(protocol.RunModuleCommandMessage{
		Cmd: protocol.CmdRunModuleCommand, ProfileID: d.profile, Module: d.module, Command: name, Args: args,
		RunID: uuid.NewString(), RequestID: protocol.Ptr(request), Tile: tile,
	})
	return func() protocol.RunModuleCommandResultEvent {
		d.t.Helper()
		return testworld.Await(d.app, protocol.EventRunModuleCommandResult, func(m protocol.RunModuleCommandResultEvent) bool {
			return protocol.Deref(m.RequestID) == request
		})
	}
}

// answeredBy is the pid of the process that answered the run.
func (d *outpostDesk) answeredBy(ran protocol.RunModuleCommandResultEvent) int {
	d.t.Helper()
	if !ran.Success || ran.Result == nil || ran.Result.Outcome != protocol.ModuleCommandOutcomeOk {
		d.t.Fatalf("the run answered %+v (%s), want ok", ran.Result, protocol.Deref(ran.Error))
	}
	pid, err := strconv.Atoi(jsonOf(d.t, ran.Result.Result))
	if err != nil {
		d.t.Fatal(err)
	}
	if noted := strings.Fields(d.read("pids")); !slices.Contains(noted, strconv.Itoa(pid)) {
		d.t.Fatalf("process %d answered, and the outpost started %q", pid, noted)
	}
	return pid
}

func (d *outpostDesk) who() int {
	d.t.Helper()
	return d.answeredBy(d.run("who", nil)())
}

// hold leaves a run open that the program has received.
func (d *outpostDesk) hold() func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	ended := d.run("hold", nil)
	if got := d.read("holds"); got != "held\n" {
		d.t.Fatalf("the program noted %q for the run it holds", got)
	}
	return ended
}

func (d *outpostDesk) read(name string) string {
	d.t.Helper()
	content, err := os.ReadFile(d.there(name))
	if err != nil {
		d.t.Fatal(err)
	}
	return string(content)
}

func (d *outpostDesk) awaitExit(pid int, after string) {
	d.t.Helper()
	if exited, err := procwait.Exited(pid, fakeagent.HangGuard); err != nil || !exited {
		d.t.Fatalf("after %s the program's process %d on the outpost runs on (%v)", after, pid, err)
	}
}

func (d *outpostDesk) listed() []protocol.ModuleProgramListing {
	d.t.Helper()
	var listed protocol.ModuleProgramsResult
	d.attn("module", "programs", d.module, "--json").JSON(d.t, &listed)
	return listed.Programs
}

// onOutpost is the listing of the program's one process there.
func (d *outpostDesk) onOutpost() protocol.ModuleProgramListing {
	d.t.Helper()
	listed := d.listed()
	if len(listed) != 2 || listed[0].Machine != nil || protocol.Deref(listed[1].Machine) != "outpost" || listed[1].Pid == nil {
		d.t.Fatalf("attn module programs lists %+v, want the program at the home and its process on the outpost", listed)
	}
	return listed[1]
}

func (d *outpostDesk) requireOutcome(ran protocol.RunModuleCommandResultEvent, outcome protocol.ModuleCommandOutcome, reason ...string) {
	d.t.Helper()
	if !ran.Success || ran.Result == nil || ran.Result.Outcome != outcome {
		d.t.Fatalf("the run answered %+v (%s), want %s", ran.Result, protocol.Deref(ran.Error), outcome)
	}
	for _, part := range reason {
		if got := protocol.Deref(ran.Result.Reason); !strings.Contains(got, part) {
			d.t.Fatalf("the run ended %s with the reason %q, want it to name %q", outcome, got, part)
		}
	}
}

func (d *outpostDesk) reconnect() {
	d.t.Helper()
	mark := d.app.EventCount()
	d.pair.Reconnect()
	stop := d.home.FireTimers(bridge.RetryTimer)
	awaitOutpostState(d.app, mark, d.pair.Host, protocol.OutpostStateConnected)
	stop()
}

func TestModulesShowATableOfAnOutpostsFileThroughItsProgramThere(t *testing.T) {
	t.Parallel()
	requireModuleChecker(t)
	d := connectOutpostDesk(t, nil)
	files := map[string]string{}
	for _, name := range []string{"module.toml", "table.py", "viewer.luau"} {
		content, err := os.ReadFile(filepath.Join("..", "..", "examples", "modules", "table", name))
		if err != nil {
			t.Fatal(err)
		}
		files[name] = string(content)
	}
	d.push("table", files)
	if err := os.MkdirAll(filepath.Dir(d.file), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(d.file, []byte("name,country\nOslo,Norway\nLima,Peru\n"), 0o600); err != nil {
		t.Fatal(err)
	}

	var pids []int
	for _, want := range []struct {
		row  int
		cell string
	}{{1, "Oslo"}, {2, "Lima"}} {
		ran := d.run("rows", protocol.RecordUnknown{"first": want.row, "last": want.row})()
		d.requireOutcome(ran, protocol.ModuleCommandOutcomeOk)
		if got := jsonOf(t, ran.Result.Result); !strings.Contains(got, want.cell) || !strings.Contains(got, `"count":2`) {
			t.Fatalf("row %d answered %s, want %s of 2 rows", want.row, got, want.cell)
		}
		pids = append(pids, *d.onOutpost().Pid)
	}
	if pids[0] != pids[1] {
		t.Errorf("the rows came from the processes %v, want one", pids)
	}
	if records, err := filepath.Glob(filepath.Join(d.outpost.Dir, "modules", ".processes", fmt.Sprintf("*-%d.json", pids[0]))); err != nil || len(records) != 1 {
		t.Errorf("the outpost records %q for process %d (%v), want one", records, pids[0], err)
	}
}

func TestModulesStopTheirProgramOnAnOutpostWithTheOneAtTheHomeAndKeepItWhenAScreenChanges(t *testing.T) {
	t.Parallel()
	requireModuleChecker(t)
	d := newOutpostDesk(t, nil, map[string]string{"shown.luau": "return { word = \"one\" }\n"})
	first := d.who()
	writeModuleFiles(t, d.folder, map[string]string{"shown.luau": "return { word = \"two\" }\n"})
	d.attn("module", "push", d.folder)
	if again := d.who(); again != first {
		t.Errorf("after a change of a .luau file alone process %d answered, want %d as before", again, first)
	}

	d.attn("module", "stop", "desk", "worker")
	d.awaitExit(first, "a stop")
	if stopped := d.run("who", nil)(); stopped.Success || !strings.Contains(protocol.Deref(stopped.Error), "is not running") {
		t.Errorf("a run of the stopped program answered %+v (%s), want it refused as not running", stopped.Result, protocol.Deref(stopped.Error))
	}
	d.attn("module", "start", "desk", "worker")
	second := d.who()
	if second == first {
		t.Fatalf("after a stop and a start process %d answers as before", first)
	}
	d.attn("module", "remove", "desk")
	d.awaitExit(second, "removing the module")
}

func TestAChangedProgramOnAnOutpostStartsOnceItsOldProcessIsGoneAndLosesNothing(t *testing.T) {
	t.Parallel()
	var waits <-chan struct{}
	d := newOutpostDesk(t, func(home *testworld.Stack) { waits = home.PassesOf("module-call-awaits-end") }, nil)
	if err := syscall.Mkfifo(d.there("gate"), 0o600); err != nil {
		t.Fatal(err)
	}
	held := d.hold()
	first := *d.onOutpost().Pid
	worker, err := os.ReadFile(filepath.Join(d.folder, "worker"))
	if err != nil {
		t.Fatal(err)
	}
	writeModuleFiles(t, d.folder, map[string]string{"worker": string(worker) + "# changed\n"})
	d.attn("module", "push", d.folder)

	if by := d.answeredBy(held()); by != first {
		t.Errorf("the run that was open at the change was answered by process %d, want %d", by, first)
	}
	next := d.run("who", nil)
	<-waits
	if err := os.WriteFile(d.there("gate"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if by := d.answeredBy(next()); by == first {
		t.Errorf("the run that came while process %d ended was answered by it, want the next process", first)
	}
	if overlap, err := os.ReadFile(d.there("overlap")); !os.IsNotExist(err) {
		t.Errorf("processes %q of the program ran beside another one (%v)", overlap, err)
	}
	if saved := d.attn("module", "data", "get", "desk", `["last","outpost"]`).Stdout; !strings.Contains(saved, strconv.Itoa(first)) {
		t.Errorf("the module's data has %q from the old process, want its pid %d", saved, first)
	}
}

func TestALostLinkEndsAProgramOnAnOutpostAndItsRunsAndTheNextRunStartsItAgain(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	first := d.who()
	held := d.hold()
	d.pair.Disconnect()
	d.requireOutcome(held(), protocol.ModuleCommandOutcomeUnknown)
	d.awaitExit(first, "a lost link")
	d.requireOutcome(d.run("who", nil)(), protocol.ModuleCommandOutcomeRefused, "outpost is not connected.")

	d.reconnect()
	if again := d.who(); again == first {
		t.Errorf("process %d still answers after its link was lost", first)
	}
}

func TestAStopEndsTheRunsOfAnOutpostThatIsSilentAtOnceAndItsProgramWhenItIsBack(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	first := d.who()
	held := d.hold()
	mark := d.app.EventCount()
	resume := d.pair.SSH.Pause(d.pair.Destination)
	defer resume()
	d.home.Advance(bridge.StallAfter)
	awaitOutpostState(d.app, mark, d.pair.Host, protocol.OutpostStateStalled)
	d.attn("module", "stop", "desk", "worker")
	d.requireOutcome(held(), protocol.ModuleCommandOutcomeUnknown)

	resume()
	d.awaitExit(first, "a stop behind a silent link")
	d.attn("module", "start", "desk", "worker")
	if again := d.who(); again == first {
		t.Errorf("process %d still answers after it was stopped", first)
	}
}

func TestAnOutpostsDaemonThatWasKilledLeavesNothingOfItsHomesPrograms(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	pid := d.who()
	if err := os.WriteFile(d.there("stubborn"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	d.outpost.Kill()
	d.outpost.Start()
	d.awaitExit(pid, "a restart of the outpost's daemon")
	for _, left := range []string{".outpost", ".processes/*"} {
		if found, err := filepath.Glob(filepath.Join(d.outpost.Dir, "modules", left)); err != nil || len(found) != 0 {
			t.Errorf("the outpost still holds %q (%v)", found, err)
		}
	}
}

func TestARunForAnOutpostWithoutTheProgramsCommandIsRefusedNamingBoth(t *testing.T) {
	t.Parallel()
	d := connectOutpostDesk(t, nil)
	onCall := strings.NewReplacer(`"./worker"`, `"no-such-command"`, `"always"`, `"on-call"`).Replace(workerManifest)
	d.push("desk", map[string]string{"module.toml": onCall})
	d.requireOutcome(d.run("who", nil)(), protocol.ModuleCommandOutcomeRefused, "outpost has no no-such-command,")
}

func TestAProgramOnAnOutpostThatWritesALineOverTheCapIsEndedAndTheHomesLogSaysWhy(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	pid := d.who()
	there := d.onOutpost()
	d.requireOutcome(d.run("flood", nil)(), protocol.ModuleCommandOutcomeUnknown)
	d.awaitExit(pid, "a line over the cap")
	log, err := os.ReadFile(there.Log)
	if err != nil {
		t.Fatal(err)
	}
	if want := fmt.Sprintf("a line longer than %d bytes, so attn ends the program", daemon.ModuleProgramLineMax); !strings.Contains(string(log), want) {
		t.Errorf("the program's log for the outpost reads %q, want it to say %q", log, want)
	}
}

func TestACrashedProgramAtTheHomeStopsItsProcessOnAnOutpost(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	outpostPID := d.who()
	homeRan := d.runOn(nil, "who", nil)()
	if !homeRan.Success || homeRan.Result == nil || homeRan.Result.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("home run answered %+v (%s), want ok", homeRan.Result, protocol.Deref(homeRan.Error))
	}
	homePID, err := strconv.Atoi(jsonOf(t, homeRan.Result.Result))
	if err != nil {
		t.Fatal(err)
	}

	crash := filepath.Join(d.ctl, "home", "crash")
	if err := os.WriteFile(crash, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	stop := d.home.FireTimers(stepclock.Name(supervise.TimerRestart))
	defer stop()
	mark := len(d.app.Log())
	if err := syscall.Kill(homePID, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	testworld.AwaitSince(d.app, mark, protocol.EventNotificationsUpdated, func(m protocol.NotificationsUpdatedMessage) bool {
		return strings.Contains(protocol.Deref(m.CriticalTitle), "worker of desk")
	})
	stop()

	d.awaitExit(outpostPID, "parking the program at the home")
	if stopped := d.run("who", nil)(); stopped.Success || !strings.Contains(protocol.Deref(stopped.Error), "is not running") {
		t.Errorf("a run on the outpost after home parked answered %+v (%s), want it refused as not running", stopped.Result, protocol.Deref(stopped.Error))
	}

	if err := os.Remove(crash); err != nil {
		t.Fatal(err)
	}
	d.attn("module", "start", "desk", "worker")
	if again := d.who(); again == outpostPID {
		t.Errorf("after restarting the parked program, process %d still answered", outpostPID)
	}
}
