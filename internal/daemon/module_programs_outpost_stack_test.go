package daemon_test

import (
	"encoding/json"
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
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/procwait"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/supervise"
	"github.com/victorarias/attn/internal/testworld"
)

// deskWorker is a program that says in which process it runs. Its control folder has one folder for the home and one for
// the outpost. There it notes its pid, each command that it receives, and an overlap when it starts while another process of it runs beside it. It
// answers hold only once its stdin has closed, after which it saves its pid and waits for the fifo named gate, if any.
// Until the fifo named release is opened it answers neither ask, for which it then saves its pid and first reads its
// module's data through attn, nor leave, after which it saves its pid and exits. A file named stubborn makes it outlive
// its stdin.
const deskWorker = `#!/bin/sh
case "$PWD" in *.outpost*) at=outpost ;; *) at=home ;; esac
ctl=%q/$at
[ -e "$ctl/crash" ] && exit 1
echo $$ >> "$ctl/pids"
[ -e "$ctl/running" ] && echo $$ >> "$ctl/overlap"
touch "$ctl/running"
held=
save() { printf '{"put":["last","%%s"],"value":%%s}\n' "$at" "$$"; }
answer() { printf '{"run":"%%s","outcome":"ok","result":%%s}\n' "$1" "$$"; }
while IFS= read -r line; do
  id=$(printf '%%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '%%s\n' "$line" | sed -n 's/.*"command":"\([^"]*\)".*/\1/p' >> "$ctl/commands"
  case "$line" in
    *'"command":"hold"'*) held=$id; echo held > "$ctl/holds" ;;
    *'"command":"ask"'*) asked=$id; echo held > "$ctl/holds"; cat "$ctl/release"; echo '{"get":["last"]}'; save ;;
    *'"got":'*) answer "$asked" ;;
    *'"command":"leave"'*) echo held > "$ctl/holds"; cat "$ctl/release"; answer "$id"; save; exit 0 ;;
    *'"command":"flood"'*) head -c %d /dev/zero | tr '\0' a; echo ;;
    *) answer "$id" ;;
  esac
done
[ -n "$held" ] && answer "$held"
save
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
program = "worker"
result  = "integer"

[command.hold]
program = "worker"
result  = "integer"

[command.ask]
program = "worker"
result  = "integer"

[command.leave]
program = "worker"
result  = "integer"

[command.flood]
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
	d.attn("module", "install", d.folder)
	d.profile = string(awaitModuleSource(d.app, mark, module, 1).ProfileID)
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
	for _, fifo := range []string{"holds", "release"} {
		if err := syscall.Mkfifo(d.there(fifo), 0o600); err != nil {
			t.Fatal(err)
		}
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
	return d.runOn(&protocol.ModuleRunTile{DesktopID: "asks", TileID: "a-1-screen", Subject: map[string]any{"attn": "file", "path": d.file, "machine": d.pair.Host}}, name, args)
}

func (d *outpostDesk) runOn(tile *protocol.ModuleRunTile, name string, args protocol.RecordUnknown) func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	request := uuid.NewString()
	d.app.Send(protocol.RunModuleCommandMessage{
		Cmd: protocol.CmdRunModuleCommand, ProfileID: protocol.ProfileRef(d.profile), Module: d.module, Command: name, Args: args,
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

func (d *outpostDesk) hold() func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	return d.open("hold")
}

// open leaves a run open that the program has received.
func (d *outpostDesk) open(command string) func() protocol.RunModuleCommandResultEvent {
	d.t.Helper()
	ended := d.run(command, nil)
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

// release lets the program go on with the run that it holds.
func (d *outpostDesk) release() {
	d.t.Helper()
	if err := os.WriteFile(d.there("release"), nil, 0o600); err != nil {
		d.t.Fatal(err)
	}
}

func (d *outpostDesk) disconnect() {
	d.t.Helper()
	mark := d.app.EventCount()
	d.pair.Disconnect()
	awaitOutpostState(d.app, mark, d.pair.Host, protocol.OutpostStateLost)
}

func (d *outpostDesk) savedThere() string {
	d.t.Helper()
	return strings.TrimSpace(d.attn("module", "data", "get", d.module, `["last","outpost"]`).Stdout)
}

func (d *outpostDesk) requireRunning(pid int, while string) {
	d.t.Helper()
	if !procreap.ProcessAlive(pid) {
		d.t.Fatalf("%s the program's process %d on the outpost has ended", while, pid)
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
	d.attn("module", "install", d.folder)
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
	d.attn("module", "install", d.folder)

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

func TestAProgramOnAnOutpostLivesThroughALostLinkAndAnswersItsOpenRunOnce(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	first := d.who()
	asked := d.open("ask")
	d.disconnect()
	d.requireOutcome(d.run("who", nil)(), protocol.ModuleCommandOutcomeRefused, "outpost is not connected.")
	d.release()

	d.reconnect()
	if by := d.answeredBy(asked()); by != first {
		t.Errorf("process %d answered the run that was open while the link was away, want %d", by, first)
	}
	if by := d.who(); by != first {
		t.Errorf("after the link came back process %d answers, want %d as before", by, first)
	}
	if started := strings.Fields(d.read("pids")); len(started) != 1 {
		t.Errorf("the outpost started the processes %v, want one", started)
	}
	if got := d.read("commands"); got != "who\nask\nwho\n" {
		t.Errorf("the program received the commands %q, want each once and none that was refused", got)
	}
}

func TestAnAnswerOfTheHomeThatWasLostWithTheLinkReachesTheProgramOnItsOutpost(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	asked := d.open("ask")
	d.pair.SSH.PauseInput(d.pair.Destination)
	mark := d.app.EventCount()
	d.release()
	testworld.AwaitSince(d.app, mark, protocol.EventModuleDataChanged, func(m protocol.ModuleDataChangedEvent) bool {
		return m.Module == d.module
	})
	d.disconnect()
	d.pair.SSH.LoseHeldInput(d.pair.Destination)
	d.reconnect()
	d.answeredBy(asked())
}

func TestAStopOrAChangeWhileTheLinkIsAwayEndsTheRunsAtOnceAndTheProgramWhenItIsBack(t *testing.T) {
	for _, c := range []struct {
		name string
		do   func(d *outpostDesk)
	}{
		{name: "a stop", do: func(d *outpostDesk) { d.attn("module", "stop", "desk", "worker") }},
		{name: "a change", do: func(d *outpostDesk) {
			worker, err := os.ReadFile(filepath.Join(d.folder, "worker"))
			if err != nil {
				d.t.Fatal(err)
			}
			writeModuleFiles(d.t, d.folder, map[string]string{"worker": string(worker) + "# changed\n"})
			d.attn("module", "install", d.folder)
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			d := newOutpostDesk(t, nil, nil)
			first := d.who()
			held := d.hold()
			d.disconnect()
			c.do(d)
			d.requireOutcome(held(), protocol.ModuleCommandOutcomeUnknown)
			d.requireRunning(first, "before the outpost can hear of "+c.name)

			d.reconnect()
			d.awaitExit(first, c.name+" while the link was away")
			if saved := d.savedThere(); strings.Contains(saved, strconv.Itoa(first)) {
				t.Errorf("the module's data has %q from the process that was no longer wanted", saved)
			}
			d.attn("module", "start", "desk", "worker")
			if again := d.who(); again == first {
				t.Errorf("process %d still answers after %s", first, c.name)
			}
		})
	}
}

func TestAProgramThatEndedWhileTheLinkWasAwayGivesTheHomeWhatItWrote(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	left := d.open("leave")
	first := *d.onOutpost().Pid
	d.disconnect()
	d.release()
	d.awaitExit(first, "its own end")

	d.reconnect()
	if by := d.answeredBy(left()); by != first {
		t.Errorf("process %d answered, want %d, which ended while the link was away", by, first)
	}
	if again := d.who(); again == first {
		t.Errorf("process %d still answers after it ended", first)
	}
	if saved := d.savedThere(); saved != strconv.Itoa(first) {
		t.Errorf("the module's data has %q from the program that ended, want its pid %d", saved, first)
	}
}

func TestARunWhoseProgramIsGoneWhenTheLinkIsBackEndsUnknown(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	held := d.hold()
	first := *d.onOutpost().Pid
	d.disconnect()
	d.outpost.Kill()
	d.outpost.Start()
	d.awaitExit(first, "a restart of the outpost's daemon")

	d.reconnect()
	d.requireOutcome(held(), protocol.ModuleCommandOutcomeUnknown, "the program ended before it answered")
	if again := d.who(); again == first {
		t.Errorf("process %d still answers after its daemon restarted", first)
	}
	if got := d.read("commands"); got != "hold\nwho\n" {
		t.Errorf("the program received the commands %q, want the run that ended unknown only once", got)
	}
}

func TestAHeldProgramEndsWithTheHomeThatWantsIt(t *testing.T) {
	for _, c := range []struct {
		name string
		do   func(d *outpostDesk)
	}{
		{name: "the home's daemon restarts", do: func(d *outpostDesk) {
			d.home.Kill()
			d.home.Start()
		}},
		{name: "the outpost leaves its home", do: func(d *outpostDesk) {
			if left := d.outpost.Attn("enrollment", "leave"); left.Code != 0 {
				d.t.Fatalf("enrollment leave exited %d: %s", left.Code, left.Stderr)
			}
		}},
		{name: "the outpost leaves its home while the link is away", do: func(d *outpostDesk) {
			d.disconnect()
			if left := d.outpost.Attn("enrollment", "leave"); left.Code != 0 {
				d.t.Fatalf("enrollment leave exited %d: %s", left.Code, left.Stderr)
			}
		}},
		{name: "the home removes the outpost", do: func(d *outpostDesk) {
			d.app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: d.pair.Host})
		}},
	} {
		t.Run(c.name, func(t *testing.T) {
			t.Parallel()
			d := newOutpostDesk(t, nil, nil)
			pid := d.who()
			c.do(d)
			d.awaitExit(pid, c.name)
		})
	}
}

func TestRemovingAnOutpostWhoseLinkIsAwayEndsItsOpenRuns(t *testing.T) {
	t.Parallel()
	d := newOutpostDesk(t, nil, nil)
	held := d.hold()
	d.disconnect()
	d.app.Send(protocol.RemoveOutpostMessage{Cmd: protocol.CmdRemoveOutpost, ID: d.pair.Host})
	d.requireOutcome(held(), protocol.ModuleCommandOutcomeUnknown)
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

func TestAProgramOnAnOutpostReadsItsProfilesGardenWithAttn(t *testing.T) {
	t.Parallel()
	d := connectOutpostDesk(t, nil)
	d.profile = d.app.SelectedProfile()

	const manifest = `name = "reader"
title = "Reader"

[program.worker]
run = ["./worker"]
when = "on-call"

[command.read-garden]
program = "worker"
result = "string"
`
	const worker = `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  out=$(attn seed search lantern --profile "$ATTN_MODULE_PROFILE" --json 2>&1)
  code=$?
  summary=$(printf '%s' "$out" | tr '\n' ' ' | sed 's/\\/\\\\/g; s/"/\\"/g')
  printf '{"run":"%s","outcome":"ok","result":"rc=%d profile=%s wrapper=%s out=%s"}\n' "$id" "$code" "$ATTN_MODULE_PROFILE" "$ATTN_WRAPPER_PATH" "$summary"
done
`
	d.push("reader", map[string]string{
		"module.toml": manifest,
		"worker":      worker,
	})
	d.module = "reader"

	reqID := uuid.NewString()
	d.app.Send(protocol.ProfileCreateMessage{
		Cmd:       "profile_create",
		RequestID: reqID,
		Name:      "Second",
	})
	made := testworld.Await(d.app, protocol.EventProfileActionResult, func(m protocol.ProfileActionResultMessage) bool {
		return m.RequestID == reqID
	})
	if !made.Success || made.Profile == nil {
		t.Fatalf("create second profile failed: %+v", made)
	}
	secondProfile := made.Profile.ID

	planted := d.attn("seed", "plant", "Outpost lantern seed", "--profile", d.profile, "--json")
	var seed struct {
		ID string `json:"id"`
	}
	if err := json.Unmarshal([]byte(planted.Stdout), &seed); err != nil {
		t.Fatalf("unmarshal planted seed %q: %v", planted.Stdout, err)
	}
	d.attn("seed", "plant", "Other profile lantern seed", "--profile", string(secondProfile), "--json")
	d.attn("module", "start", "reader", "worker", "--profile", d.profile)

	ran := d.run("read-garden", nil)()
	if !ran.Success || ran.Result == nil || ran.Result.Outcome != protocol.ModuleCommandOutcomeOk {
		t.Fatalf("outpost read-garden answered %+v (%s), want ok", ran.Result, protocol.Deref(ran.Error))
	}
	var got string
	if err := json.Unmarshal([]byte(jsonOf(t, ran.Result.Result)), &got); err != nil {
		t.Fatalf("unmarshal result: %v", err)
	}
	if !strings.Contains(got, "rc=0") {
		t.Fatalf("outpost program attn seed search failed: %s", got)
	}
	if !strings.Contains(got, "profile="+d.profile) {
		t.Fatalf("outpost program missing ATTN_MODULE_PROFILE=%s: %s", d.profile, got)
	}
	if !strings.Contains(got, seed.ID) || strings.Contains(got, "Other profile lantern seed") {
		t.Fatalf("outpost program search returned wrong seeds (want only %s): %s", seed.ID, got)
	}
}
