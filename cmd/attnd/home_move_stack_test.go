package main_test

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"maps"
	"net/http"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"reflect"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/analytics"
	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/enrollment"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/homemove"
	"github.com/victorarias/attn/internal/pausepoint"
	"github.com/victorarias/attn/internal/profiles"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/testworld"
)

type movingPair struct {
	*testworld.OutpostPair
	t       *testing.T
	shellH  fakeagent.Harness
	onHome  string
	onOut   string
	pidHome string
	pidOut  string
}

func machineTools(t *testing.T, s *testworld.Stack, tools map[string]string) {
	t.Helper()
	bin := filepath.Join(s.Dir, "machine-bin")
	if err := os.MkdirAll(bin, 0o700); err != nil {
		t.Fatal(err)
	}
	for name, body := range tools {
		if err := os.WriteFile(filepath.Join(bin, name), []byte("#!/bin/sh\n"+body+"\n"), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	path := os.Getenv("PATH")
	for _, v := range s.Vars {
		if strings.HasPrefix(v, "PATH=") {
			path = strings.TrimPrefix(v, "PATH=")
		}
	}
	s.Vars = append(s.Vars, "PATH="+bin+":"+path)
}

// systemctlFake logs each call to log, and answers is-enabled from the last enable or disable it logged for that
// unit, as systemd keeps that state across daemon restarts.
func systemctlFake(log string) string {
	return `echo "$@" >> '` + log + `'
if [ "$1 $2" = "--user start" ] && [ "$3" != "--no-block" ] && [ -p '` + log + `.starts' ]; then
	echo "$3" > '` + log + `.starts'
fi
if [ "$1 $2 $3" = "--user is-enabled --quiet" ]; then
	last=$(grep -E -- "^--user (enable|disable) $4$" '` + log + `' | tail -n 1)
	[ "$last" = "--user enable $4" ]
fi`
}

// unitStarts yields each unit that something on s asked systemd to start and waited for, so the test runs it as
// systemd would, after that ask.
func unitStarts(t *testing.T, s *testworld.Stack) <-chan string {
	t.Helper()
	fifo := filepath.Join(s.Dir, "systemctl.log.starts")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatal(err)
	}
	reader, err := os.OpenFile(fifo, os.O_RDWR, 0)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = reader.Close() })
	starts := make(chan string, 16)
	go func() {
		lines := bufio.NewScanner(reader)
		for lines.Scan() {
			starts <- lines.Text()
		}
	}()
	return starts
}

// forgetEnabled has systemd on s forget that attn.service is enabled, as an install stopped between writing the unit
// and enabling it leaves it.
func forgetEnabled(t *testing.T, s *testworld.Stack) {
	t.Helper()
	log, err := os.OpenFile(filepath.Join(s.Dir, "systemctl.log"), os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	defer log.Close()
	if _, err := log.WriteString("--user disable attn.service\n"); err != nil {
		t.Fatal(err)
	}
}

// requireUnitEnabled fails unless the last systemctl call on s that enabled or disabled attn.service enabled it.
func requireUnitEnabled(t *testing.T, s *testworld.Stack) {
	t.Helper()
	if last, calls := lastEnablement(s); last != "enable" {
		t.Fatalf("the new home's unit is not enabled; systemctl calls:\n%s", calls)
	}
}

// lastEnablement is enable or disable, whichever the last systemctl call on s for attn.service was, with every call.
func lastEnablement(s *testworld.Stack) (string, string) {
	calls, _ := os.ReadFile(filepath.Join(s.Dir, "systemctl.log"))
	last := ""
	for _, line := range strings.Split(string(calls), "\n") {
		if verb, ok := strings.CutSuffix(strings.TrimPrefix(line, "--user "), " attn.service"); ok && (verb == "enable" || verb == "disable") {
			last = verb
		}
	}
	return last, string(calls)
}

func healthyMachine(t *testing.T, s *testworld.Stack) {
	s.Vars = append(s.Vars, "XDG_CONFIG_HOME="+s.Path("xdg-config"))
	machineTools(t, s, map[string]string{
		"gh":        "exit 0",
		"loginctl":  "echo yes",
		"systemctl": systemctlFake(filepath.Join(s.Dir, "systemctl.log")),
	})
}

func newMovingPair(t *testing.T, setupTarget func(*testworld.Stack)) *movingPair {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	if setupTarget != nil {
		setupTarget(outpost)
	}
	pair.Start()
	m := &movingPair{OutpostPair: pair, t: t, shellH: fakeagent.Harness(protocol.SessionAgentShell)}
	m.onHome = home.Spawn(pair.App, m.shellH, home.Path("shell"))
	m.onOut = home.Spawn(pair.App, m.shellH, outpost.Path("shell"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	m.pidHome, m.pidOut = home.Path("h.pid"), outpost.Path("o.pid")
	m.echo(pair.App, "before")
	return m
}

func (m *movingPair) echo(app *testworld.Peer, tag string) (string, string) {
	m.t.Helper()
	app.TypeLine(m.onHome, "echo $$ > "+m.pidHome+"; echo "+tag+"-home-$((1+1))")
	app.TypeLine(m.onOut, "echo $$ > "+m.pidOut+"; echo "+tag+"-out-$((2+2))")
	app.AwaitScreen(m.onHome, tag+"-home-2")
	app.AwaitScreen(m.onOut, tag+"-out-4")
	return pidOf(m.t, m.pidHome), pidOf(m.t, m.pidOut)
}

// requireStepsPrinted fails unless attn home move printed each step as it began, and the copy's bytes once it ended.
func requireStepsPrinted(t *testing.T, stderr, to string) {
	t.Helper()
	lines := strings.Split(stderr, "\n")
	at := slices.Index(lines, "Stop changes")
	if at < 0 || len(lines) < at+5 {
		t.Fatalf("attn home move printed:\n%s", stderr)
	}
	sent, total, cut := strings.Cut(strings.TrimPrefix(lines[at+2], "  "), " of ")
	if !slices.Equal(lines[at:at+2], []string{"Stop changes", "Copy to " + to}) || !cut || sent != total ||
		!slices.Equal(lines[at+3:at+5], []string{"Build database", "Switch roles"}) {
		t.Fatalf("attn home move printed:\n%s", stderr)
	}
}

// requireCopyProgress fails unless the move id, which request asked for, began its steps in order and counted the
// copy's bytes up to their total after the copy began and before the build did. The move's answer must have come.
func requireCopyProgress(t *testing.T, app *testworld.Peer, request, id string) {
	t.Helper()
	var steps, copied []string
	var sent, total int
	for _, raw := range app.Log() {
		var p protocol.HomeMoveProgressMessage
		if json.Unmarshal(raw, &p) != nil || p.Event != protocol.EventHomeMoveProgress || p.RequestID != request {
			continue
		}
		if p.ID != id {
			t.Fatalf("progress of move %q; the move is %q", p.ID, id)
		}
		if p.Bytes == nil {
			steps = append(steps, p.Step)
			continue
		}
		copied = append(copied, fmt.Sprintf("%s %d/%d", p.Step, *p.Bytes, protocol.Deref(p.Total)))
		if p.Step != "copy" || len(steps) == 0 || steps[len(steps)-1] != "copy" || *p.Bytes < sent || (total != 0 && protocol.Deref(p.Total) != total) {
			t.Fatalf("copy progress %v after the steps %v", copied, steps)
		}
		sent, total = *p.Bytes, protocol.Deref(p.Total)
	}
	if !slices.Equal(steps, []string{"fence", "copy", "build", "commit"}) || total == 0 || sent != total {
		t.Fatalf("steps %v and copy progress %v", steps, copied)
	}
}

func homeMoveJSON(t *testing.T, s *testworld.Stack, args ...string) protocol.HomeMove {
	t.Helper()
	result := s.Attn(append([]string{"home"}, append(args, "--json")...)...)
	var move protocol.HomeMove
	if err := json.Unmarshal([]byte(result.Stdout), &move); err != nil {
		t.Fatalf("attn home %v: %+v (%v)", args, result, err)
	}
	return move
}

func awaitConnected(t *testing.T, app *testworld.Peer, machine string) {
	t.Helper()
	awaitOutpost(t, app, machine, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
}

func awaitOutpost(t *testing.T, app *testworld.Peer, machine string, want func(protocol.OutpostInfo) bool) {
	t.Helper()
	shows := func(rows []protocol.OutpostInfo) bool {
		return slices.ContainsFunc(rows, func(r protocol.OutpostInfo) bool { return r.ID == machine && want(r) })
	}
	if !shows(app.Initial.Outposts) {
		testworld.Await(app, protocol.EventOutpostsUpdated, func(msg protocol.OutpostsUpdatedMessage) bool { return shows(msg.Outposts) })
	}
}

func role(t *testing.T, s *testworld.Stack) enrollment.Status {
	t.Helper()
	status, err := enrollment.Load(s.Dir)
	if err != nil {
		t.Fatal(err)
	}
	return status
}

func TestHomeMoveKeepsTerminalsAndMovesBack(t *testing.T) {
	m := newMovingPair(t, nil)
	home, outpost := m.Home, m.Outpost
	homeMachine := role(t, home).MachineID
	beforeH, beforeO := m.echo(m.App, "start")

	awaitMachineNotebook(t, m.App, m.Host, protocol.OutpostNotebookStateInSync)
	moving := home.Attn("home", "move", "outpost", "--via", "oldhome", "--json")
	var move protocol.HomeMove
	if err := json.Unmarshal([]byte(moving.Stdout), &move); err != nil || move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %+v (%v)", moving, err)
	}
	requireStepsPrinted(t, moving.Stderr, "outpost")
	home.AwaitStopped()
	outpost.AwaitStopped()
	checking := outpost.PauseAt(pausepoint.HomeMoveChecking)
	homeFinished := home.PassesOf(pausepoint.HomeMoveFinished)
	home.Start()
	outpost.Start()
	if !role(t, outpost).IsHome() || role(t, home).IsHome() {
		t.Fatalf("roles after the move: home %+v, outpost %+v", role(t, home), role(t, outpost))
	}
	forgetEnabled(t, outpost)
	outpost.Stop()
	outpost.Start()
	requireUnitEnabled(t, outpost)
	app := outpost.App()
	awaitConnected(t, app, homeMachine)
	if a, b := m.echo(app, "moved"); a != beforeH || b != beforeO {
		t.Fatalf("pids after the move: %s->%s, %s->%s", beforeH, a, beforeO, b)
	}
	<-homeFinished
	if done := homeMoveJSON(t, home, "status"); done.Step != "done" {
		t.Fatalf("the old home's move once it bridged to the new home: %s", describeMove(done))
	}
	if refused := home.Attn("home", "rollback"); refused.Code == 0 || !strings.Contains(refused.Stderr, "attn home move") {
		t.Fatalf("rollback of a done move: exit %d\n%s%s", refused.Code, refused.Stdout, refused.Stderr)
	}
	if refused := outpost.Attn("home", "rollback"); refused.Code == 0 || !strings.Contains(refused.Stderr, "attn home move") {
		t.Fatalf("rollback on the new home: exit %d\n%s%s", refused.Code, refused.Stdout, refused.Stderr)
	}
	unit := filepath.Join(outpost.Path("xdg-config"), "systemd", "user", "attn.service")
	if _, err := os.Stat(unit); err != nil {
		t.Fatalf("the new home's unit: %v", err)
	}

	awaitMachineNotebook(t, app, homeMachine, protocol.OutpostNotebookStateInSync)
	app.Send(protocol.HomeMoveMessage{Cmd: protocol.CmdHomeMove, Machine: homeMachine, Via: protocol.Ptr("outpost"), RequestID: protocol.Ptr("cut")})
	checking.Await()
	started := homeMoveJSON(t, outpost, "status")
	if started.Step != "checking" || protocol.Deref(started.Side) != "from" || started.ID == nil {
		t.Fatalf("status while the move back runs its checks: %s", describeMove(started))
	}
	app.Send(protocol.HomeMoveStatusMessage{Cmd: protocol.CmdHomeMoveStatus, Wait: protocol.Ptr(true), RequestID: protocol.Ptr("waited")})
	m.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	home.Stop()
	checking.Release()
	cut := testworld.Await(app, protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == "cut" })
	waited := testworld.Await(app, protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == "waited" })
	if cut.HomeMove == nil || cut.HomeMove.Step != "refused" || waited.HomeMove == nil || waited.HomeMove.Step != "refused" || protocol.Deref(waited.HomeMove.ID) != protocol.Deref(started.ID) {
		t.Fatalf("a move that lost its target during its checks, and the status that waited for it: %+v, %+v", cut, waited)
	}
	connected := func(msg protocol.OutpostsUpdatedMessage) bool {
		return slices.ContainsFunc(msg.Outposts, func(r protocol.OutpostInfo) bool {
			return r.ID == homeMachine && r.State == protocol.OutpostStateConnected
		})
	}
	home.Start()
	redialed := len(app.Log())
	redialOnce(outpost, func() { m.SSH.Restore("oldhome") })
	testworld.AwaitSince(app, redialed, protocol.EventOutpostsUpdated, connected)
	awaitMachineNotebook(t, app, homeMachine, protocol.OutpostNotebookStateInSync)
	result := testworld.Request(app, protocol.HomeMoveMessage{Cmd: protocol.CmdHomeMove, Machine: homeMachine, Via: protocol.Ptr("outpost"), RequestID: protocol.Ptr("back")},
		protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == "back" })
	if !result.Success || result.HomeMove == nil || result.HomeMove.Step != "committed" || result.HomeMove.Error != nil {
		t.Fatalf("move back from the app: %+v %s", result, describeMove(*result.HomeMove))
	}
	requireCopyProgress(t, app, "back", protocol.Deref(result.HomeMove.ID))
	outpost.AwaitStopped()
	home.AwaitStopped()
	finished := outpost.PassesOf(pausepoint.HomeMoveFinished)
	outpost.Start()
	home.Start()
	if !role(t, home).IsHome() || role(t, outpost).IsHome() {
		t.Fatalf("roles after moving back: home %+v, outpost %+v", role(t, home), role(t, outpost))
	}
	app = home.App()
	awaitConnected(t, app, m.Host)
	if a, b := m.echo(app, "back"); a != beforeH || b != beforeO {
		t.Fatalf("pids after moving back: %s->%s, %s->%s", beforeH, a, beforeO, b)
	}
	<-finished
	if _, err := os.Stat(unit); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the unit that started the home is still installed once the home moved back: %v", err)
	}
	if last, calls := lastEnablement(outpost); last != "disable" {
		t.Fatalf("systemctl calls on the machine the home left:\n%s", calls)
	}
}

func TestHomeMoveBackKeepsTheClosedSessionsOfTheMachineItReturnsTo(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	pair.Start()
	homeMachine := role(t, home).MachineID
	id := string(home.Spawn(pair.App, fakeagent.Claude, home.Path("work")))
	run := home.Launched(id)
	pair.App.TypeLine(id, "Remember this conversation")
	run.Prompted()
	run.Reply("done <!-- attn:state=waiting_input -->")
	if closed := home.Attn("agent", "close", id, "-m", "finished", "--source-session", id); closed.Code != 0 {
		t.Fatalf("close: %+v", closed)
	}
	before := closedUsage(t, home, id)
	if before == "" {
		t.Fatal("the closed session has no usage before any move")
	}

	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	home.Start()
	outpost.Start()
	app := outpost.App()
	awaitConnected(t, app, homeMachine)
	awaitMachineNotebook(t, app, homeMachine, protocol.OutpostNotebookStateInSync)
	if back := homeMoveJSON(t, outpost, "move", homeMachine, "--via", "outpost"); back.Step != "committed" {
		t.Fatalf("move back: %s", describeMove(back))
	}
	outpost.AwaitStopped()
	home.AwaitStopped()
	outpost.Start()
	home.Start()
	if after := closedUsage(t, home, id); after != before {
		t.Fatalf("the closed session's usage on the machine the home came back to: %s, was %s", after, before)
	}
}

// closedUsage is the usage the session ledger shows for a closed session, which its runtime row holds.
func closedUsage(t *testing.T, s *testworld.Stack, id string) string {
	t.Helper()
	var ledger struct {
		Entries []struct {
			ID    string          `json:"id"`
			Usage json.RawMessage `json:"usage"`
		} `json:"entries"`
	}
	s.Attn("session", "list", "--closed", "--json").JSON(t, &ledger)
	for _, entry := range ledger.Entries {
		if entry.ID == id {
			return string(entry.Usage)
		}
	}
	t.Fatalf("the session ledger has no closed session %s", id)
	return ""
}

func TestHomeMoveRollbackCannotAbortATargetThatIsCommitting(t *testing.T) {
	var install *testworld.Pause
	m := newMovingPair(t, func(outpost *testworld.Stack) {
		install = outpost.PauseAt(pausepoint.HomeMoveTargetInstallingUnit)
	})
	home, outpost := m.Home, m.Outpost
	awaitMachineNotebook(t, m.App, m.Host, protocol.OutpostNotebookStateInSync)
	moving := home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome", "--json"}})
	releaseInstall := install.Take()
	m.Disconnect()
	var interrupted protocol.HomeMove
	moving.Wait().JSON(t, &interrupted)
	if interrupted.Step != "committing" || !strings.Contains(protocol.Deref(interrupted.Error), "did not confirm the commit") {
		t.Fatalf("move after the bridge dropped: %s", describeMove(interrupted))
	}

	redialOnce(home, m.Reconnect)
	awaitConnected(t, home.App(), m.Host)
	rollback := home.Attn("home", "rollback")
	if rollback.Code == 0 || !strings.Contains(rollback.Stderr, "retry once it finishes") {
		t.Fatalf("rollback during target commit: exit %d\n%s%s", rollback.Code, rollback.Stdout, rollback.Stderr)
	}
	if waiting := homeMoveJSON(t, home, "status"); waiting.Step != "committing" {
		t.Fatalf("move after a refused rollback: %s", describeMove(waiting))
	}
	m.requireRoles(t, true)

	m.SSH.Fail(m.Destination, "ssh: connect to host outpost port 22: No route to host")
	releaseInstall()
	outpost.AwaitStopped()
}

func TestHomeMoveTargetWithoutAStagedDatabaseKeepsItsEnrollment(t *testing.T) {
	m := newMovingPair(t, nil)
	home, outpost := m.Home, m.Outpost
	awaitMachineNotebook(t, m.App, m.Host, protocol.OutpostNotebookStateInSync)
	originalHome := homeID(t, home)
	move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome")
	if move.Step != "committed" || protocol.Deref(move.ID) == "" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	if err := os.Remove(homemove.StagedDatabase(outpost.Dir, *move.ID)); err != nil {
		t.Fatal(err)
	}

	start := outpost.Run(testworld.Invocation{Args: []string{"daemon"}, Env: []string{"ATTN_HOME_UNIT=1"}})
	if start.Code == 0 || !strings.Contains(start.Stderr, "neither a staged database nor a completed database swap") {
		t.Fatalf("start after losing the staged database: exit %d\n%s%s", start.Code, start.Stdout, start.Stderr)
	}
	var status enrollmentJSON
	outpost.Attn("enrollment", "status", "--json").JSON(t, &status)
	if status.Role != string(enrollment.RoleOutpost) || status.HomeID != originalHome {
		t.Fatalf("enrollment after refused startup = %+v, want the original outpost enrollment", status)
	}
}

func TestHomeMoveRollbackKeepsOneHomeAtATime(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash", "ATTN_CLOUD_URL="+cloud.HomeURL)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	pair.Start()
	setPhoneAccess(t, pair.App, true)
	testworld.Await(pair.App, protocol.EventPhonesUpdated, linkConnected)
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	pair.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	pair.SSH.Fail(pair.Destination, "ssh: connect to host outpost port 22: No route to host")
	home.Start()
	outpost.Start()
	awaitLinked(outpost.App())
	if back := homeMoveJSON(t, home, "rollback"); back.Step != "rolling-back" {
		t.Fatalf("rollback: %s", describeMove(back))
	}
	home.AwaitStopped()
	home.Start()
	redialOnce(home, func() { pair.SSH.Restore(pair.Destination) })
	outpost.AwaitStopped()
	outpost.Start()
	defer home.FireTimers(bridge.RetryTimer)()
	awaitLinked(home.App())
	if !role(t, home).IsHome() || role(t, outpost).IsHome() {
		t.Fatalf("roles: old home %+v, target %+v; want the old home home", role(t, home), role(t, outpost))
	}
	if most := cloud.MostOpen(); most != 1 {
		t.Fatalf("the Cloud Relay saw %d home sockets at once while the home rolled back:\n%s", most, cloud.Connections())
	}
}

func TestARolledBackHomeShowsItsWaitAndASecondRollbackEndsIt(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	typesafe := testworld.StartSystemOne(t)
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash", "ATTN_CLOUD_URL="+cloud.HomeURL)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	pair.Start()
	setPhoneAccess(t, pair.App, true)
	testworld.Await(pair.App, protocol.EventPhonesUpdated, linkConnected)
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, "ts-yield-key")))
	awaitBroutServing(t, pair.App)
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	pair.SSH.Fail(pair.Destination, "ssh: connect to host outpost port 22: No route to host")
	home.Start()
	if back := homeMoveJSON(t, home, "rollback"); back.Step != "rolling-back" {
		t.Fatalf("rollback: %s", describeMove(back))
	}
	home.AwaitStopped()
	home.Start()
	app := home.App()
	if waiting := homeMoveJSON(t, home, "status"); waiting.Step != "rolled-back" || !protocol.Deref(waiting.WaitsForTarget) {
		t.Fatalf("a home that rolled back while its target is away: %s", describeMove(waiting))
	}
	requireStdout(t, home.Attn("home", "status"), "run `attn home rollback` again to stop waiting")
	shown := testworld.Request[protocol.PhonesUpdatedMessage](app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil)
	if linkConnected(shown) || !strings.Contains(protocol.Deref(shown.Link.Error), "waits until") {
		t.Fatalf("the phone link of a home waiting for its target: %+v", shown.Link)
	}
	if refused := home.Attn("home", "move", "outpost", "--via", "oldhome"); refused.Code == 0 || !strings.Contains(refused.Stderr, "rolled a move back") {
		t.Fatalf("home move while yielded = %+v, want refusal while waiting for target", refused)
	}
	if state, _ := app.Initial.Settings[setting.BroutState.Key].(string); !strings.HasPrefix(state, "off: ") || !strings.Contains(state, "waits until") {
		t.Fatalf("brout.state of a home waiting for its target is %q, want off naming the wait", state)
	}
	mark := app.EventCount()
	if released := homeMoveJSON(t, home, "rollback"); released.Step != "rolled-back" || released.WaitsForTarget != nil {
		t.Fatalf("a second rollback: %s", describeMove(released))
	}
	awaitLinked(app)
	awaitBroutServed(t, app, mark, false)
}

// awaitLinked waits until the daemon behind app holds the home's Cloud Relay link.
func awaitLinked(app *testworld.Peer) {
	if shown := testworld.Request[protocol.PhonesUpdatedMessage](app, protocol.PhonesGetMessage{Cmd: protocol.CmdPhonesGet}, protocol.EventPhonesUpdated, nil); linkConnected(shown) {
		return
	}
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
}

func describeMove(move protocol.HomeMove) string {
	data, _ := json.Marshal(move)
	return string(data)
}

func notebookDirs(t *testing.T, s *testworld.Stack) []string {
	t.Helper()
	dirs, err := filepath.Glob(filepath.Join(s.Dir, "notebook*"))
	if err != nil {
		t.Fatal(err)
	}
	return dirs
}

func identityFiles(t *testing.T, s *testworld.Stack) map[string]string {
	t.Helper()
	files := map[string]string{}
	for _, name := range []string{"daemon-id", "agent-key", "bridge_host_key"} {
		data, err := os.ReadFile(filepath.Join(s.Dir, name))
		if err != nil {
			t.Fatalf("%s on %s: %v", name, s.Dir, err)
		}
		files[name] = string(data)
	}
	return files
}

func worktreeListed(t *testing.T, app *testworld.Peer, path, id string) bool {
	t.Helper()
	listed := testworld.Request(app, protocol.WorktreeListMessage{Cmd: protocol.CmdWorktreeList, RequestID: protocol.Ptr(id)},
		protocol.EventWorktreeListResult, func(r protocol.WorktreeListResultEvent) bool { return protocol.Deref(r.RequestID) == id })
	for _, wt := range listed.WorktreeListResult.Worktrees {
		if wt.Path == path {
			return true
		}
	}
	return false
}

// manyPluginFiles names more files than fit in one ssh packet of 256 KiB, at about 130 bytes of manifest each.
const manyPluginFiles = 3000

func TestHomeMoveTakesTheWholeHomeAlong(t *testing.T) {
	cloud := testworld.StartCloud(t)
	home, outpost, third := testworld.NewStack(t), testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{home, outpost, third} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash", "ATTN_CLOUD_URL="+cloud.HomeURL)
	}
	typesafe := testworld.StartSystemOne(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	third.Start()
	pair.Start()
	app := pair.App
	thirdID := pair.Enroll("third", "third", third)
	requireStdout(t, home.Attn("settings", "set", "analytics.enabled", "true"), "true")
	homeMachine := role(t, home).MachineID

	repo := outpost.Path("shop")
	gitRepo(t, repo)
	worktree := outpost.Path("shop--feat")
	created := testworld.Request(app, protocol.CreateWorktreeMessage{Cmd: protocol.CmdCreateWorktree, Host: protocol.Ptr(pair.Host), MainRepo: repo, Branch: "feat", Path: protocol.Ptr(worktree), RequestID: protocol.Ptr("create")},
		protocol.EventCreateWorktreeResult, func(r protocol.CreateWorktreeResultMessage) bool { return protocol.Deref(r.RequestID) == "create" })
	if !created.Success {
		t.Fatalf("create worktree on the outpost: %s", protocol.Deref(created.Error))
	}
	requireStdout(t, outpost.Attn("settings", "set", "worktree_sweep_enabled", "false"), "false")
	targetApp := outpost.App()
	for len(analyticsRows(t, targetApp)) == 0 {
		requireStdout(t, outpost.Attn("settings", "get", "theme"))
	}
	analyticsBefore := analyticsRows(t, targetApp)

	setPhoneAccess(t, app, true)
	testworld.Await(app, protocol.EventPhonesUpdated, linkConnected)
	profile := app.SelectedProfile()
	qr := testworld.ParsePhoneQR(t, beginPairing(t, app, profile, "pair").Qr)
	phone := testworld.NewPhone(t, cloud, "Test iPhone")
	socket, err := phone.DialToPair(qr)
	if err != nil {
		t.Fatal(err)
	}
	if err := socket.Pair(qr); err != nil {
		t.Fatal(err)
	}
	socket.Hello()

	awaitMachineNotebook(t, app, pair.Host, protocol.OutpostNotebookStateInSync)
	awaitMachineNotebook(t, app, thirdID, protocol.OutpostNotebookStateInSync)
	notebooks := map[*testworld.Stack][]string{home: notebookDirs(t, home), outpost: notebookDirs(t, outpost), third: notebookDirs(t, third)}
	identities := map[*testworld.Stack]map[string]string{home: identityFiles(t, home), outpost: identityFiles(t, outpost), third: identityFiles(t, third)}

	tool := filepath.Join(home.Dir, "plugins", "tool")
	if err := os.MkdirAll(tool, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(tool, "run"), []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("tool", filepath.Join(home.Dir, "plugins", "linked")); err != nil {
		t.Fatal(err)
	}
	askImage := filepath.Join("asks", "a-moved", "image.png")
	if err := os.MkdirAll(filepath.Join(home.Dir, filepath.Dir(askImage)), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home.Dir, askImage), []byte("png"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(home.Dir, "attention-decisions.jsonl"), []byte("{\"kind\":\"verdict\"}\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	analyticsSecret, err := os.ReadFile(filepath.Join(home.Dir, "analytics-secret"))
	if err != nil {
		t.Fatal(err)
	}
	homeAnalytics := analyticsRows(t, app)
	many := filepath.Join(home.Dir, "plugins", "many")
	if err := os.MkdirAll(many, 0o700); err != nil {
		t.Fatal(err)
	}
	for i := range manyPluginFiles {
		if err := os.WriteFile(filepath.Join(many, fmt.Sprintf("module-%04d.js", i)), []byte("x"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.RemoveAll(filepath.Join(home.Dir, "quick-captures")); err != nil {
		t.Fatal(err)
	}
	stale := filepath.Join(outpost.Dir, "quick-captures", "from-its-own-home.md")
	if err := os.MkdirAll(filepath.Dir(stale), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(stale, []byte("stale"), 0o600); err != nil {
		t.Fatal(err)
	}

	const movedKey = "ts-moved-5c1e9a3b7f"
	requireApplied(t, applyBroutAt(home, typeSafeDocument(typesafe.URL, movedKey)))
	awaitBroutServing(t, app)
	requireStdout(t, home.Attn("settings", "set", "views_enabled", "true"), "true")
	writeView(t, home.Path("made"), needsMe+"\n:::question size\nWhich size?\n- [ ] 48 px\n- [ ] 64 px\n:::\n", map[string]string{"rows.json": `[{"name": "first"}]`})
	requireStdout(t, home.Attn("view", "keep", home.Path("made"), "--name", "needs-me"), "kept needs-me as version 1")
	homeDesktop := profiles.HomeDesktopID(profile)
	app.Send(protocol.DesktopSetCurrentMessage{Cmd: protocol.CmdDesktopSetCurrent, ProfileID: profile, DesktopID: homeDesktop, RequestID: "home"})
	requireStdout(t, home.Attn("view", "show", "needs-me"), "put needs-me on desktop "+homeDesktop)
	testworld.Await(app, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
		return m.TileID == "tile-view-needs-me" && m.View != nil
	})
	answered := testworld.Request(app, protocol.ViewAnswerMessage{Cmd: protocol.CmdViewAnswer, RequestID: "size", DesktopID: homeDesktop, TileID: "tile-view-needs-me", Answer: protocol.ViewAnswer{Part: protocol.Ptr("size"), Picked: []string{"64 px"}}},
		protocol.EventViewAnswerResult, func(r protocol.ViewAnswerResultMessage) bool { return r.RequestID == "size" })
	if !answered.Success {
		t.Fatalf("answering needs-me before the move: %s", protocol.Deref(answered.Error))
	}
	requireStdout(t, home.Attn("view", "export", "needs-me", "--to", home.Path("exported")))
	edited := strings.Replace(fileText(t, home.Path("exported", "view.md")), "# Needs me", "# Moved with the home", 1)
	writeView(t, home.Path("exported"), edited, map[string]string{})
	requireStdout(t, home.Attn("view", "edit", "needs-me", "--from", home.Path("exported")), "as version 2")
	var keptBefore protocol.ViewReadResult
	home.Attn("view", "read", "needs-me", "--json").JSON(t, &keptBefore)
	requireStdout(t, home.Attn("view", "export", "sessions", "--to", home.Path("sessions")))
	writeView(t, home.Path("sessions"), strings.Replace(fileText(t, home.Path("sessions", "view.md")), "## Your turn", "## Yours at the new home", 1), map[string]string{})
	requireStdout(t, home.Attn("view", "edit", "sessions", "--from", home.Path("sessions")), "as version 2")
	writeView(t, home.Path("todo"), "# To do\n\n:::data store=\"items\"\ntext: text\ndone: yes-no\n:::\n\n:::list items\ntitle: {text}\n:::\n", map[string]string{})
	requireStdout(t, home.Attn("view", "keep", home.Path("todo"), "--name", "todo"), "kept todo as version 1")
	requireStdout(t, home.Attn("view", "data", "add", "todo", "items", "--item", `{"text": "moves with the home"}`), "added ", " to todo/items")

	move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome")
	if move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()
	home.Start()
	outpost.Start()

	newHome := outpost.App()
	awaitConnected(t, newHome, homeMachine)
	awaitConnected(t, newHome, thirdID)
	t.Run("the third outpost bridges to the new home without leave", func(t *testing.T) {
		status := role(t, third)
		if !status.IsOutpost() || status.HomeID != role(t, outpost).HomeID || status.HomeDaemonID != strings.TrimSpace(identities[outpost]["daemon-id"]) {
			t.Fatalf("third outpost's enrollment after the move: %+v", status)
		}
	})
	t.Run("a paired phone reads from the new home", func(t *testing.T) {
		socket.AwaitPresence(true)
		if err := socket.Resume(qr); err != nil {
			t.Fatal(err)
		}
		if welcome := socket.Hello(); welcome.Profile.ID != profile {
			t.Fatalf("welcome from the new home: %+v", welcome)
		}
		if most := cloud.MostOpen(); most != 1 {
			t.Fatalf("the Cloud Relay saw %d home sockets at once:\n%s", most, cloud.Connections())
		}
	})
	t.Run("a kept view that runs no command keeps its versions and moves with the home", func(t *testing.T) {
		if listing := viewListing(t, outpost, "needs-me"); len(listing.Versions) != 2 || protocol.Deref(listing.Version) != 2 {
			t.Fatalf("needs-me at the new home: %+v", listing)
		}
		var read protocol.ViewReadResult
		outpost.Attn("view", "read", "needs-me", "--json").JSON(t, &read)
		if !strings.HasPrefix(keptBefore.Path, home.Dir) || !strings.HasPrefix(read.Path, outpost.Dir) || read.Text != keptBefore.Text || !strings.Contains(read.Text, "# Moved with the home") || len(read.Values) != 1 {
			t.Fatalf("needs-me read at the new home: %+v; before the move: %+v", read, keptBefore)
		}
		testworld.Await(newHome, protocol.EventDesktopTileContent, func(m protocol.DesktopTileContentMessage) bool {
			return m.TileID == "tile-view-needs-me" && m.Answers != nil && len(m.Answers.Drafts) == 1 && slices.Equal(m.Answers.Drafts[0].Picked, []string{"64 px"})
		})
	})
	t.Run("an edit of attn's view is read at the new home", func(t *testing.T) {
		var read protocol.ViewReadResult
		outpost.Attn("view", "read", "sessions", "--json").JSON(t, &read)
		if !strings.HasPrefix(read.Path, outpost.Dir) || !strings.Contains(read.Text, "## Yours at the new home") || protocol.Deref(read.Version) != 2 {
			t.Fatalf("sessions read at the new home: %+v", read)
		}
	})
	t.Run("a kept view's store keeps its items", func(t *testing.T) {
		requireStdout(t, outpost.Attn("view", "data", "list", "todo", "items"), `"text":"moves with the home"`, `"done":false`)
	})
	t.Run("a home with more files than one ssh packet can name moves them all", func(t *testing.T) {
		if _, err := os.Stat(filepath.Join(outpost.Dir, "plugins", "many", fmt.Sprintf("module-%04d.js", manyPluginFiles-1))); err != nil {
			t.Fatal(err)
		}
	})
	t.Run("a root the home lacks leaves the target's own copy behind", func(t *testing.T) {
		if _, err := os.Stat(stale); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("the target's own quick capture is in the new home: %v", err)
		}
	})
	t.Run("files keep their mode and links, with the analytics keys and ask images", func(t *testing.T) {
		if info, err := os.Stat(filepath.Join(outpost.Dir, "plugins", "tool", "run")); err != nil || info.Mode().Perm() != 0o755 {
			t.Fatalf("an executable plugin file on the new home: %v %v", info, err)
		}
		if link, err := os.Readlink(filepath.Join(outpost.Dir, "plugins", "linked")); err != nil || link != "tool" {
			t.Fatalf("a linked plugin on the new home: %q %v", link, err)
		}
		if data, err := os.ReadFile(filepath.Join(outpost.Dir, askImage)); err != nil || string(data) != "png" {
			t.Fatalf("an ask's image on the new home: %q %v", data, err)
		}
		if data, err := os.ReadFile(filepath.Join(outpost.Dir, "attention-decisions.jsonl")); err != nil || !strings.HasPrefix(string(data), "{\"kind\":\"verdict\"}\n") {
			t.Fatalf("attention-decisions.jsonl on the new home: %q %v", data, err)
		}
		if moved, err := os.ReadFile(filepath.Join(outpost.Dir, "analytics-secret")); err != nil || string(moved) != string(analyticsSecret) {
			t.Fatalf("the analytics secret on the new home changed: %v", err)
		}
	})
	t.Run("the target keeps its machine's state", func(t *testing.T) {
		if !worktreeListed(t, newHome, worktree, "after") {
			t.Fatal("the target's worktree is gone after the move")
		}
		requireStdout(t, outpost.Attn("settings", "get", "worktree_sweep_enabled"), "false")
		requireStdout(t, home.Attn("settings", "get", "worktree_sweep_enabled"), "true")
		after := analyticsRows(t, newHome)
		for _, row := range analyticsBefore {
			if !slices.ContainsFunc(after, func(r analytics.Record) bool {
				return strings.HasPrefix(string(r.Stream), string(row.Stream)+"_m") && r.Seq == row.Seq
			}) {
				t.Fatalf("the target's analytics record %s/%d is not at the new home under the target's stream", row.Stream, row.Seq)
			}
		}
	})
	t.Run("brout's document and secrets move to the new home, and the old home keeps them only where a rollback restores them", func(t *testing.T) {
		key := setting.BroutSecrets.Key
		requireStdout(t, outpost.Attn("settings", "get", key), "set")
		requireStdout(t, home.Attn("settings", "get", key), "set")
		shown := outpost.Attn("brout", "show")
		if shown.Code != 0 || !strings.Contains(shown.Stdout, "typesafe/jev-latest") || !strings.Contains(shown.Stdout, fmt.Sprintf("base_url = %q", typesafe.URL)) || !strings.Contains(shown.Stdout, "api_key = true") {
			t.Fatalf("attn brout show at the new home: %+v", shown)
		}
		if fromOld := home.Attn("brout", "show"); fromOld.Stdout != shown.Stdout {
			t.Errorf("attn brout show at the old home printed\n%s\nwant the new home's\n%s", fromOld.Stdout, shown.Stdout)
		}
		if stored := storedSecrets(t, outpost); stored[key] != typeSafeSecrets(movedKey) {
			t.Errorf("the new home's database holds the secrets %v", stored)
		}
		if held := filesHolding(t, outpost.Dir, movedKey); len(held) == 0 || !onlyTheDatabase(held) {
			t.Fatalf("the new home holds the key in %v, want only its database", held)
		}
		rollback := filepath.Join("home-move", protocol.Deref(move.ID), "pre-move") + string(filepath.Separator)
		for _, file := range filesHolding(t, home.Dir, movedKey) {
			if !strings.HasPrefix(file, rollback) && !strings.HasPrefix(file, "backups"+string(filepath.Separator)) {
				t.Errorf("the old home holds the key in %s, outside the database a rollback restores and its backups", file)
			}
		}
	})
	t.Run("the new home serves brout's API with the moved key, and the old home forwards to it", func(t *testing.T) {
		if status := askBrout(t, awaitBroutServing(t, newHome)); status != http.StatusOK {
			t.Fatalf("the new home's endpoint answered %d", status)
		}
		if got := lastTypeSafeKey(typesafe); got != "Bearer "+movedKey {
			t.Errorf("TypeSafe got %q from the new home's endpoint, want the moved key", got)
		}
		calls := len(typesafe.Calls())
		forwarding := awaitBroutServed(t, home.App(), 0, true)
		if status := askBrout(t, forwarding.address); status != http.StatusOK || len(typesafe.Calls()) != calls+1 || lastTypeSafeKey(typesafe) != "Bearer "+movedKey {
			t.Errorf("the old home's endpoint, forwarding to %s, answered %d with TypeSafe called through %q, want the new home's answer", forwarding.forwardingTo, status, lastTypeSafeKey(typesafe))
		}
	})
	t.Run("the home's unsent analytics move with its analytics token", func(t *testing.T) {
		if len(homeAnalytics) == 0 {
			t.Fatal("the home recorded no analytics before the move")
		}
		after := analyticsRows(t, outpost.App())
		for _, row := range homeAnalytics {
			if !slices.ContainsFunc(after, func(r analytics.Record) bool { return r.Stream == row.Stream && r.Seq == row.Seq }) {
				t.Fatalf("the home's analytics record %s/%d is gone after the move", row.Stream, row.Seq)
			}
		}
		for _, row := range analyticsRows(t, home.App()) {
			if slices.ContainsFunc(homeAnalytics, func(r analytics.Record) bool { return r.Stream == row.Stream && r.Seq == row.Seq && r.At.Equal(row.At) }) {
				t.Fatalf("the old home keeps analytics record %s/%d, which the new home now ships", row.Stream, row.Seq)
			}
		}
	})
	t.Run("a machine that joins the new home names its Notebook copy as one that joined before the move", func(t *testing.T) {
		fourth := testworld.NewStack(t)
		fourth.Vars = append(fourth.Vars, "SHELL=/bin/bash")
		fourth.Start()
		joining := &testworld.OutpostPair{Home: outpost, Outpost: fourth, SSH: pair.SSH, App: newHome}
		fourthID := joining.Enroll("fourth", "fourth", fourth)
		awaitMachineNotebook(t, newHome, fourthID, protocol.OutpostNotebookStateInSync)
		copyNames := func(s *testworld.Stack) []string {
			var names []string
			for _, dir := range notebookDirs(t, s) {
				names = append(names, filepath.Base(dir))
			}
			return names
		}
		if got, want := copyNames(fourth), copyNames(third); !slices.Equal(got, want) {
			t.Fatalf("Notebook copies of the machine that joined after the move: %v; the one that joined before has %v", got, want)
		}
	})
	t.Run("no machine changes its identity or renames a Notebook copy", func(t *testing.T) {
		for s, want := range identities {
			if got := identityFiles(t, s); !maps.Equal(got, want) {
				t.Errorf("identity files of %s changed", s.Dir)
			}
			if got := notebookDirs(t, s); !slices.Equal(got, notebooks[s]) {
				t.Errorf("Notebook folders of %s: %v, were %v", s.Dir, got, notebooks[s])
			}
		}
	})
}

func automationPath(t *testing.T, s *testworld.Stack, id int) string {
	t.Helper()
	shown := s.Attn("automation", "show", strconv.Itoa(id))
	if shown.Code != 0 {
		t.Fatalf("automation show %d: %s", id, shown.Stderr)
	}
	for _, line := range strings.Split(shown.Stdout, "\n") {
		if path, found := strings.CutPrefix(strings.TrimSpace(line), "path: "); found {
			return path
		}
	}
	t.Fatalf("automation %d shows no path:\n%s", id, shown.Stdout)
	return ""
}

func applyDirectoryAutomation(t *testing.T, s *testworld.Stack, name, dir string, args ...string) int {
	t.Helper()
	spec := s.Path(strings.ToLower(name) + ".yaml")
	raw := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: %s\ntrigger: {type: manual}\nprompt: Check.\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", name, dir)
	if err := os.WriteFile(spec, []byte(raw), 0o600); err != nil {
		t.Fatal(err)
	}
	var applied protocol.AutomationDefinitionSummary
	s.Attn(append([]string{"automation", "apply", "--file", spec}, args...)...).JSON(t, &applied)
	return applied.ID
}

// notebookPathsHome is a home whose Chief is in session with its home and launch folder inside the Notebook, with
// one automation that runs inside the Notebook and one that runs outside it, and a Writer that launches in a clone
// outside it.
type notebookPathsHome struct {
	home, outpost         *testworld.Stack
	pair                  *testworld.OutpostPair
	chief, chiefTerminal  string
	chiefHome, launch     string
	notes, site, outside  string
	blog                  string
	inNotebook, elsewhere int
}

// newNotebookPathsHome builds the home after each of arm has armed pause points on it, before it starts.
func newNotebookPathsHome(t *testing.T, arm ...func(home *testworld.Stack)) *notebookPathsHome {
	cloud := testworld.StartCloud(t)
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash", "ATTN_CLOUD_URL="+cloud.HomeURL)
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	for _, armHome := range arm {
		armHome(home)
	}
	pair.Start()
	setPhoneAccess(t, pair.App, true)
	testworld.Await(pair.App, protocol.EventPhonesUpdated, linkConnected)

	h := &notebookPathsHome{home: home, outpost: outpost, pair: pair}
	h.chief = startMember(t, home, "chief")
	h.chiefTerminal = home.Terminal(h.chief)
	h.chiefHome = crewRoster(t, home)["chief"].HomeDir
	notebook := filepath.Dir(filepath.Dir(h.chiefHome))
	h.launch = filepath.Join(notebook, "projects", "chief-desk")
	h.notes = filepath.Join(notebook, "notes")
	h.site = filepath.Join(notebook, "projects", "site")
	h.outside = home.Path("shop")
	for _, dir := range []string{h.launch, h.notes, h.site, h.outside} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, "README.md"), []byte("here\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	requireStdout(t, home.Attn("crew", "set", "chief", "--cwd", h.launch, "--awareness-dir", h.notes, "--awareness-dir", h.outside))
	requireStdout(t, home.Attn("settings", "set", "projects_directory", filepath.Join(notebook, "projects")))
	h.inNotebook = applyDirectoryAutomation(t, home, "Site", h.site)
	h.elsewhere = applyDirectoryAutomation(t, home, "Shop", h.outside)
	h.blog = home.Path("blog")
	gitRepo(t, h.blog)
	if out, err := exec.Command("git", "-C", h.blog, "remote", "add", "origin", "https://github.com/alice/blog.git").CombinedOutput(); err != nil {
		t.Fatalf("git remote add: %v: %s", err, out)
	}
	requireStdout(t, home.Attn("crew", "create", "writer", "--agent", "claude"))
	requireStdout(t, home.Attn("crew", "set", "writer", "--cwd", h.blog))
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	return h
}

// move moves the home to the outpost, the Chief handing off as the move wraps up, and answers the outpost's copy of
// the old home's Notebook.
// fileChiefLetter files the Chief's letter once the move mover runs asks for it, so the move goes on.
func (h *notebookPathsHome) fileChiefLetter(t *testing.T, mover *testworld.Running) {
	t.Helper()
	mover.AwaitStderr("Chief: writing its letter")
	requireStdout(t, h.home.Run(testworld.Invocation{Args: []string{"handoff", "-m", "-"}, Terminal: h.chiefTerminal, Stdin: "Dear next Chief,\nthe home is moving.\n"}),
		"letter is filed at "+h.chiefHome, "between sessions")
}

func (h *notebookPathsHome) move(t *testing.T) string {
	t.Helper()
	mover := h.home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome", "--json"}})
	h.fileChiefLetter(t, mover)
	moved := mover.Wait()
	var move protocol.HomeMove
	if err := json.Unmarshal([]byte(moved.Stdout), &move); err != nil {
		t.Fatalf("move: exit %d: %v\n%s%s", moved.Code, err, moved.Stderr, moved.Stdout)
	}
	home := slices.IndexFunc(move.Paths, func(p protocol.HomePath) bool {
		return p.Field == "home_dir" && p.Path == h.chiefHome && p.State == "follows"
	})
	if move.Step != "committed" || move.Error != nil || home < 0 {
		t.Fatalf("move: %s", describeMove(move))
	}
	h.home.AwaitStopped()
	h.outpost.AwaitStopped()
	return filepath.Dir(filepath.Dir(protocol.Deref(move.Paths[home].To)))
}

func (h *notebookPathsHome) requirePaths(t *testing.T, s *testworld.Stack, notebook string) {
	t.Helper()
	member := crewRoster(t, s)["chief"]
	if want := filepath.Join(notebook, "crew", filepath.Base(h.chiefHome)); member.HomeDir != want {
		t.Errorf("the Chief's home is %s, want %s", member.HomeDir, want)
	}
	if want := filepath.Join(notebook, "projects", "chief-desk"); protocol.Deref(member.Cwd) != want {
		t.Errorf("the Chief launches in %s, want %s", protocol.Deref(member.Cwd), want)
	}
	if want := []string{filepath.Join(notebook, "notes"), h.outside}; !slices.Equal(member.AwarenessDirs, want) {
		t.Errorf("the Chief's context folders are %v, want %v", member.AwarenessDirs, want)
	}
	if got, want := automationPath(t, s, h.inNotebook), filepath.Join(notebook, "projects", "site"); got != want {
		t.Errorf("the Site automation runs in %s, want %s", got, want)
	}
	if got := automationPath(t, s, h.elsewhere); got != h.outside {
		t.Errorf("the Shop automation runs in %s, want it unchanged at %s", got, h.outside)
	}
}

func TestHomeMoveCarriesPathsInTheNotebookToItsCopy(t *testing.T) {
	h := newNotebookPathsHome(t)
	copied := h.move(t)
	next := h.outpost.NextLaunch()
	h.home.Start()
	h.outpost.Start()
	awaitConnected(t, h.outpost.App(), role(t, h.home).MachineID)

	t.Run("the new home, rebuilt as it commits, names the Notebook copy for each path inside the Notebook and leaves the rest", func(t *testing.T) {
		h.requirePaths(t, h.outpost, copied)
	})
	t.Run("each machine keeps its own projects folder: the new home its own, the old home the one it had", func(t *testing.T) {
		requireStdout(t, h.outpost.Attn("settings", "get", "projects_directory"), "~/projects")
		requireStdout(t, h.home.Attn("settings", "get", "projects_directory"), filepath.Join(filepath.Dir(filepath.Dir(h.chiefHome)), "projects"))
	})
	t.Run("the Chief, started on the new home after its handoff, files its next letter in the Notebook copy", func(t *testing.T) {
		next().Prompted()
		session := string(protocol.Deref(crewRoster(t, h.outpost)["chief"].BindingSession))
		handedOff := h.outpost.Run(testworld.Invocation{Args: []string{"handoff", "-m", "-"}, Session: session, Stdin: "Dear next Chief,\nthe home moved.\n"})
		requireStdout(t, handedOff, "letter is filed at "+filepath.Join(copied, "crew", filepath.Base(h.chiefHome)), "between sessions")
	})
}

func TestARolledBackHomeMoveGivesBackThePathsInTheNotebook(t *testing.T) {
	h := newNotebookPathsHome(t)
	pair := h.pair
	copied := h.move(t)
	pair.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	pair.SSH.Fail(pair.Destination, "ssh: connect to host outpost port 22: No route to host")
	h.home.Start()
	h.outpost.Start()
	awaitLinked(h.outpost.App())
	h.requirePaths(t, h.outpost, copied)

	if back := homeMoveJSON(t, h.home, "rollback"); back.Step != "rolling-back" {
		t.Fatalf("rollback: %s", describeMove(back))
	}
	h.home.AwaitStopped()
	h.home.Start()
	redialOnce(h.home, func() { pair.SSH.Restore(pair.Destination) })
	h.outpost.AwaitStopped()
	h.outpost.Start()
	defer h.home.FireTimers(bridge.RetryTimer)()
	awaitLinked(h.home.App())
	if !role(t, h.home).IsHome() {
		t.Fatalf("the old home after the rollback: %+v", role(t, h.home))
	}
	h.requirePaths(t, h.home, filepath.Dir(filepath.Dir(h.chiefHome)))
}

// homePathRow is the path in paths that field names with the path as stored, or fails.
func homePathRow(t *testing.T, paths []protocol.HomePath, field, path string) protocol.HomePath {
	t.Helper()
	at := slices.IndexFunc(paths, func(p protocol.HomePath) bool { return p.Field == field && p.Path == path })
	if at < 0 {
		t.Fatalf("no %s %s among %+v", field, path, paths)
	}
	return paths[at]
}

func TestAMoveChecksEveryPathAndTheNewHomeListsTheOnesItLacksUntilTheyAreFixed(t *testing.T) {
	var checking *testworld.Pause
	h := newNotebookPathsHome(t, func(home *testworld.Stack) { checking = home.PauseAt(pausepoint.HomeMoveChecking) })
	home, outpost := h.home, h.outpost
	mover := home.Launch(testworld.Invocation{Args: []string{"home", "move", "outpost", "--via", "oldhome", "--json"}})
	checking.Await()
	if err := os.RemoveAll(h.blog); err != nil {
		t.Fatal(err)
	}
	checking.Release()
	h.fileChiefLetter(t, mover)
	moved := mover.Wait()
	var move protocol.HomeMove
	if err := json.Unmarshal([]byte(moved.Stdout), &move); err != nil || move.Step != "committed" || move.Error != nil {
		t.Fatalf("move: %+v (%v)", moved, err)
	}
	notebook := filepath.Dir(filepath.Dir(h.chiefHome))
	chiefHome := homePathRow(t, move.Paths, "home_dir", h.chiefHome)
	copied := filepath.Dir(filepath.Dir(protocol.Deref(chiefHome.To)))
	want := protocol.HomePath{Record: "crew", ID: "writer", Name: "writer", Field: "cwd", Path: h.blog, State: "missing",
		Remote: protocol.Ptr("github.com/alice/blog"), Effect: "writer can't start.", Fix: "attn crew set writer --cwd <folder>"}

	t.Run("the check answers each path: inside the Notebook it follows to the copy, one the target has stays, and the clone only this machine had is missing with its remote", func(t *testing.T) {
		if chiefHome.Record != "crew" || chiefHome.State != "follows" || copied == notebook || protocol.Deref(chiefHome.To) != filepath.Join(copied, "crew", filepath.Base(h.chiefHome)) {
			t.Errorf("the Chief's home in the Notebook: %+v", chiefHome)
		}
		if shop := homePathRow(t, move.Paths, "location.path", h.outside); shop.Record != "automation" || shop.Name != "Shop" || shop.State != "same" || shop.To != nil ||
			shop.Fix != "attn automation set "+strconv.Itoa(h.elsewhere)+" --path location.path=<folder>" || shop.Effect != "Shop's runs fail." {
			t.Errorf("the Shop automation outside the Notebook: %+v", shop)
		}
		if got := homePathRow(t, move.Paths, "cwd", h.blog); !reflect.DeepEqual(got, want) {
			t.Errorf("the Writer's clone:\n got %+v\nwant %+v", got, want)
		}
		for _, path := range move.Paths {
			if path.State == "missing" && path.Path != h.blog {
				t.Errorf("missing on the target, though it is there: %+v", path)
			}
		}
	})

	home.AwaitStopped()
	outpost.AwaitStopped()
	home.Start()
	outpost.Start()
	app := outpost.App()
	awaitConnected(t, app, role(t, home).MachineID)

	t.Run("after the move the new home's app and attn home paths list only the missing path, with the fields the check gave it", func(t *testing.T) {
		var listed protocol.HomePathsResult
		outpost.Attn("home", "paths", "--json").JSON(t, &listed)
		asked := testworld.Request(app, protocol.HomePathsMessage{Cmd: protocol.CmdHomePaths, RequestID: protocol.Ptr("open")},
			protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool { return protocol.Deref(m.RequestID) == "open" })
		for reader, paths := range map[string][]protocol.HomePath{"attn home paths": listed.Paths, "home_paths": asked.Paths} {
			if !reflect.DeepEqual(paths, []protocol.HomePath{want}) {
				t.Errorf("%s:\n got %+v\nwant %+v", reader, paths, []protocol.HomePath{want})
			}
		}
		requireStdout(t, outpost.Attn("home", "paths"), "writer · cwd  "+h.blog+"  (github.com/alice/blog)", "writer can't start.", "fix: attn crew set writer --cwd <folder>")
	})

	t.Run("pointing the member at a folder the new home has clears the row at once", func(t *testing.T) {
		mark := len(app.Log())
		requireStdout(t, outpost.Attn("crew", "set", "writer", "--cwd", h.outside))
		testworld.AwaitSince(app, mark, protocol.EventHomePathsResult, func(m protocol.HomePathsResultMessage) bool { return m.RequestID == nil && len(m.Paths) == 0 })
		requireStdout(t, outpost.Attn("home", "paths"), "every path the home's records name exists on this machine")
	})

	t.Run("attn home paths in another profile leaves out the records that profile can't see", func(t *testing.T) {
		created := testworld.Request(app, protocol.ProfileCreateMessage{Cmd: protocol.CmdProfileCreate, RequestID: "side", Name: "Side"}, protocol.EventProfileActionResult, func(r protocol.ProfileActionResultMessage) bool { return r.RequestID == "side" })
		if !created.Success {
			t.Fatalf("create Side: %+v", created)
		}
		if err := os.RemoveAll(h.outside); err != nil {
			t.Fatal(err)
		}
		var listed protocol.HomePathsResult
		outpost.Attn("home", "paths", "--json", "--profile", "Default").JSON(t, &listed)
		if len(listed.Paths) == 0 {
			t.Error("Default lists no paths, though its members' and its automation's folder is gone")
		}
		outpost.Attn("home", "paths", "--json", "--profile", "Side").JSON(t, &listed)
		if len(listed.Paths) != 0 {
			t.Errorf("Side sees the Default profile's paths: %+v", listed.Paths)
		}
	})
}

func TestEachPathTheHomeListsIsFixedOnItsOwnWhileTheOthersStayMissing(t *testing.T) {
	s := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	s.Start()
	app := s.App()
	clone := func(dir, repo string) string {
		gitRepo(t, dir)
		if out, err := exec.Command("git", "-C", dir, "remote", "add", "origin", "https://github.com/alice/"+repo+".git").CombinedOutput(); err != nil {
			t.Fatalf("git remote add: %v: %s", err, out)
		}
		return dir
	}
	notes, specs := s.Path("notes"), s.Path("specs")
	for _, dir := range []string{notes, specs} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	api, web := clone(s.Path("api"), "api"), clone(s.Path("web"), "web")
	requireStdout(t, s.Attn("crew", "create", "reader", "--agent", "claude"))
	requireStdout(t, s.Attn("crew", "set", "reader", "--awareness-dir", notes, "--awareness-dir", specs))
	spec := s.Path("review.yaml")
	raw := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: Review\ntrigger: {type: manual}\nprompt: Review.\nlaunch: {driver: claude}\nlocation:\n  type: repository_worktree\n  repository_sources:\n    default: {type: managed_cache}\n    overrides:\n      github.com/alice/api: {type: local_clone, path: %q}\n      github.com/alice/web: {type: local_clone, path: %q}\n", api, web)
	if err := os.WriteFile(spec, []byte(raw), 0o600); err != nil {
		t.Fatal(err)
	}
	var applied protocol.AutomationDefinitionSummary
	s.Attn("automation", "apply", "--file", spec).JSON(t, &applied)
	review := strconv.Itoa(applied.ID)
	for _, dir := range []string{notes, specs, api, web} {
		if err := os.RemoveAll(dir); err != nil {
			t.Fatal(err)
		}
	}
	listed := func() map[string]protocol.HomePath {
		var result protocol.HomePathsResult
		s.Attn("home", "paths", "--json").JSON(t, &result)
		rows := map[string]protocol.HomePath{}
		for _, row := range result.Paths {
			rows[row.Record+" "+row.Field] = row
		}
		return rows
	}
	choose := func(record, id, field, path string) protocol.HomePathSetResultMessage {
		return testworld.Request(app, protocol.HomePathSetMessage{Cmd: protocol.CmdHomePathSet, RequestID: field, Record: record, ID: id, Field: field, Path: path},
			protocol.EventHomePathSetResult, func(m protocol.HomePathSetResultMessage) bool { return m.RequestID == field })
	}
	apiField, webField := "repository_sources.overrides.github.com/alice/api.path", "repository_sources.overrides.github.com/alice/web.path"
	if rows := listed(); len(rows) != 4 {
		t.Fatalf("the home lists %+v, want the reader's two context folders and the review's two clones", rows)
	}

	t.Run("a member's context folder is fixed by the command its row prints, while the member's other one is still missing", func(t *testing.T) {
		row := listed()["crew awareness_dirs[0]"]
		moved := s.Path("notes-here")
		if err := os.MkdirAll(moved, 0o755); err != nil {
			t.Fatal(err)
		}
		requireStdout(t, s.Attn(strings.Fields(strings.Replace(strings.TrimPrefix(row.Fix, "attn "), "<folder>", moved, 1))...))
		rows := listed()
		if _, still := rows["crew awareness_dirs[0]"]; still {
			t.Errorf("after %q the home still lists %+v", row.Fix, rows)
		}
		if _, gone := rows["crew awareness_dirs[1]"]; !gone {
			t.Errorf("the reader's other context folder left the list though it is still missing: %+v", rows)
		}
	})

	t.Run("Choose folder… fixes the member's other context folder", func(t *testing.T) {
		moved := s.Path("specs-here")
		if err := os.MkdirAll(moved, 0o755); err != nil {
			t.Fatal(err)
		}
		if result := choose("crew", "reader", "awareness_dirs[1]", moved); !result.Success {
			t.Fatalf("home_path_set: %+v", result)
		}
		if result := choose("crew", "reader", "awareness_dirs[5]", moved); result.Success || !strings.Contains(protocol.Deref(result.Error), "no context folder awareness_dirs[5]") {
			t.Errorf("a context folder the member doesn't have: %+v", result)
		}
		for key := range listed() {
			if strings.HasPrefix(key, "crew ") {
				t.Errorf("the reader's folders are fixed, yet the home lists %s", key)
			}
		}
	})

	t.Run("an automation's clone is fixed with automation set --path, and Choose folder… fixes its other one", func(t *testing.T) {
		requireStdout(t, s.Attn("automation", "set", review, "--path", apiField+"="+clone(s.Path("api-here"), "api")))
		rows := listed()
		if _, still := rows["automation "+apiField]; still {
			t.Errorf("after automation set --path the home still lists %+v", rows)
		}
		if _, gone := rows["automation "+webField]; !gone {
			t.Errorf("the review's other clone left the list though it is still missing: %+v", rows)
		}
		if result := choose("automation", review, webField, clone(s.Path("web-here"), "web")); !result.Success {
			t.Fatalf("home_path_set: %+v", result)
		}
		if rows := listed(); len(rows) != 0 {
			t.Errorf("every path is fixed, yet the home lists %+v", rows)
		}
		refused := s.Attn("automation", "set", review, "--path", "location.folder="+s.Path("api-here"))
		if refused.Code == 0 || !strings.Contains(refused.Stderr, "location.path") {
			t.Errorf("a field the automation has no path at: %+v", refused)
		}
	})
}

func refusedChecks(move protocol.HomeMove) map[string]string {
	refused := map[string]string{}
	for _, check := range move.Checks {
		if !check.Ok {
			refused[check.Name] = protocol.Deref(check.Detail)
		}
	}
	return refused
}

func requireRefusedBy(t *testing.T, move protocol.HomeMove, name, cause string) {
	t.Helper()
	refused := refusedChecks(move)
	if move.Step != "refused" || len(refused) != 1 || !strings.Contains(refused[name], cause) {
		t.Fatalf("want the move refused by %s naming %q: %s", name, cause, describeMove(move))
	}
}

func TestHomeMovePreflightRefusesNamingTheCause(t *testing.T) {
	home, outpost, third := testworld.NewStack(t), testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	streamOpen := home.PauseAt(pausepoint.NotebookStreamOpen)
	third.Start()
	pair.Start()
	thirdID := pair.Enroll("third", "third", third)
	check := func() protocol.HomeMove {
		return homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome", "--check")
	}

	t.Run("the Notebook is not in sync", func(t *testing.T) {
		streamOpen.Await()
		requireRefusedBy(t, check(), "notebook", "wait until it is in sync")
		streamOpen.Release()
		awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
		awaitMachineNotebook(t, pair.App, thirdID, protocol.OutpostNotebookStateInSync)
		if move := check(); move.Step != "checked" {
			t.Fatalf("with everything healthy: %s", describeMove(move))
		}
	})
	tools := filepath.Join(outpost.Dir, "machine-bin")
	swapTool := func(t *testing.T, name, body string) {
		t.Helper()
		path := filepath.Join(tools, name)
		healthy, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		if err := fakeagent.WriteExecutable(path, []byte("#!/bin/sh\n"+body+"\n"), 0o700); err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = fakeagent.WriteExecutable(path, healthy, 0o700) })
	}
	t.Run("gh is not logged in on the target", func(t *testing.T) {
		swapTool(t, "gh", "echo 'You are not logged into any GitHub hosts. To log in, run: gh auth login' >&2; exit 1")
		requireRefusedBy(t, check(), "gh", "not logged into any GitHub hosts")
	})
	t.Run("linger is off on the target", func(t *testing.T) {
		swapTool(t, "loginctl", "echo no")
		requireRefusedBy(t, check(), "linger", "loginctl enable-linger")
	})
	t.Run("the target cannot reach the third outpost", func(t *testing.T) {
		pair.SSH.Fail("third", "ssh: connect to host third port 22: No route to host")
		defer pair.SSH.Restore("third")
		requireRefusedBy(t, check(), "ssh third", "No route to host")
	})
}

func moveCheckHolds(bindings []protocol.TerminalBinding, check string, session string) (protocol.TerminalBinding, bool) {
	at := slices.IndexFunc(bindings, func(b protocol.TerminalBinding) bool {
		return string(b.SessionID) == session && protocol.Deref(b.MoveCheck) == check && b.AskID == nil
	})
	if at < 0 {
		return protocol.TerminalBinding{}, false
	}
	return bindings[at], true
}

func TestAFailedChecksFixIsTypedInAShellOnTheTargetThatTheCheckHoldsUntilItPasses(t *testing.T) {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	outpost.Vars = append(outpost.Vars, "SHELL=/bin/bash")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	pair.Start()
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	loginctl := filepath.Join(outpost.Dir, "machine-bin", "loginctl")
	setLinger := func(answer string) {
		t.Helper()
		if err := fakeagent.WriteExecutable(loginctl, []byte("#!/bin/sh\necho "+answer+"\n"), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	check := func() protocol.HomeMove {
		return homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome", "--check")
	}
	account, err := user.Current()
	if err != nil {
		t.Fatal(err)
	}

	setLinger("no")
	refused := check()
	linger := refused.Checks[slices.IndexFunc(refused.Checks, func(c protocol.HomeMoveCheck) bool { return c.Name == "linger" })]
	fix := "loginctl enable-linger " + account.Username
	if linger.Ok || protocol.Deref(linger.Fix) != fix {
		t.Fatalf("want the linger check failed with the fix %q: %s", fix, describeMove(refused))
	}
	for _, c := range refused.Checks {
		if c.Ok && c.Fix != nil {
			t.Fatalf("the passing %s check names a fix %q", c.Name, *c.Fix)
		}
	}

	openFix := func(name string) (string, protocol.TerminalBinding) {
		t.Helper()
		shell := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), outpost.Path(name), func(m *protocol.SpawnSessionMessage) {
			m.Host = protocol.Ptr(pair.Host)
			m.Cwd = "~"
			m.Typed = linger.Fix
			m.Placement = &protocol.SessionPlacement{MoveCheck: protocol.Ptr("linger")}
		})
		held := testworld.Await(pair.App, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
			_, ok := moveCheckHolds(m.TerminalBindings, "linger", shell)
			return ok
		})
		binding, _ := moveCheckHolds(held.TerminalBindings, "linger", shell)
		return shell, binding
	}
	shell, binding := openFix("fix")
	if pair.App.Placed(shell) {
		t.Fatalf("the shell the linger check holds has a tile")
	}
	pair.App.AwaitTerminalScreen(string(binding.TerminalID), fix)
	userHome, err := os.UserHomeDir()
	if err != nil {
		t.Fatal(err)
	}
	if sessions, err := home.Client().Query(""); err != nil || !slices.ContainsFunc(sessions, func(s protocol.Session) bool { return string(s.ID) == shell && s.Directory == userHome }) {
		t.Fatalf("the fix shell did not open in the target's home %s (%v)", userHome, err)
	}

	check()
	if sessions, err := home.Client().Query(""); err != nil || !slices.ContainsFunc(sessions, func(s protocol.Session) bool { return string(s.ID) == shell }) {
		t.Fatalf("a check run that still finds linger off ended the shell the linger check holds (%v)", err)
	}
	closed := func(app *testworld.Peer, session string) {
		t.Helper()
		testworld.Await(app, protocol.EventSessionClosed, func(e protocol.WebSocketEvent) bool {
			return e.SessionLedgerEntry != nil && string(e.SessionLedgerEntry.ID) == session
		})
	}
	spare := testworld.NewStack(t)
	spare.Vars = append(spare.Vars, "SHELL=/bin/bash")
	pair.SSH.Use(spare.World)
	spare.Start()
	mark := pair.App.EventCount()
	requireStdout(t, spare.Attn("enrollment", "join", "--name", "spare", "oldhome"), "dial:       oldhome (bridged)")
	spareHost := outpostStateSince(pair.App, "spare", protocol.OutpostStateConnected, mark).ID
	onSpare := home.Spawn(pair.App, fakeagent.Harness(protocol.SessionAgentShell), spare.Path("fix"), func(m *protocol.SpawnSessionMessage) {
		m.Host = protocol.Ptr(spareHost)
		m.Cwd = "~"
		m.Typed = linger.Fix
		m.Placement = &protocol.SessionPlacement{MoveCheck: protocol.Ptr("linger")}
	})
	testworld.Await(pair.App, protocol.EventTerminalBindingsUpdated, func(m protocol.TerminalBindingsUpdatedMessage) bool {
		_, ok := moveCheckHolds(m.TerminalBindings, "linger", onSpare)
		return ok
	})
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	setLinger("yes")
	if move := check(); move.Step != "checked" {
		t.Fatalf("with linger on: %s", describeMove(move))
	}
	closed(pair.App, shell)
	if sessions, err := home.Client().Query(""); err != nil || !slices.ContainsFunc(sessions, func(s protocol.Session) bool { return string(s.ID) == onSpare }) {
		t.Fatalf("a check run of outpost ended the shell a check holds on spare (%v)", err)
	}

	setLinger("no")
	check()
	fixed, _ := openFix("fixed-elsewhere")
	mark = pair.App.EventCount()
	spare.Stop()
	outpostReachSince(pair.App, mark, "spare", protocol.OutpostReachUnreachable)
	setLinger("yes")
	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("the move once linger is on: %s", describeMove(move))
	}
	closed(pair.App, fixed)
	closed(pair.App, onSpare)
	home.AwaitStopped()
	outpost.AwaitStopped()
	home.Start()
	outpost.Start()
	moved := outpost.App()
	if slices.ContainsFunc(moved.Initial.Sessions, func(s protocol.Session) bool { return string(s.ID) == fixed }) {
		t.Fatalf("the new home has the shell whose check passed on the move's own check run")
	}
	if slices.ContainsFunc(moved.Initial.Sessions, func(s protocol.Session) bool { return string(s.ID) == onSpare }) {
		t.Fatalf("the new home has the fix shell on spare, which was unreachable when the move started")
	}
	if slices.ContainsFunc(moved.Initial.TerminalBindings, func(b protocol.TerminalBinding) bool { return b.MoveCheck != nil }) {
		t.Fatalf("the new home holds a move check's binding: %+v", moved.Initial.TerminalBindings)
	}
}

func newCrashingPair(t *testing.T, homeCrash, targetCrash string) *movingPair {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	for _, s := range []*testworld.Stack{home, outpost} {
		s.Vars = append(s.Vars, "SHELL=/bin/bash")
	}
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	startWith := func(s *testworld.Stack, point string) {
		if point == "" {
			s.Start()
		} else {
			s.StartCrashingAt(point)
		}
	}
	startWith(outpost, targetCrash)
	startWith(home, homeCrash)
	pair.Connect()
	m := &movingPair{OutpostPair: pair, t: t, shellH: fakeagent.Harness(protocol.SessionAgentShell)}
	m.onHome = home.Spawn(pair.App, m.shellH, home.Path("shell"))
	m.onOut = home.Spawn(pair.App, m.shellH, outpost.Path("shell"), func(msg *protocol.SpawnSessionMessage) { msg.Host = &pair.Host })
	m.pidHome, m.pidOut = home.Path("h.pid"), outpost.Path("o.pid")
	m.echo(pair.App, "before")
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)
	return m
}

// restartAfterRollback starts both machines after the old home rolled back a move whose target crashed while it
// applied, and lets the target learn of the rollback from its own dial to the old home. An ssh dial starts the
// dialed machine's daemon, so both routes stay failed while the test starts each daemon itself.
func (m *movingPair) restartAfterRollback() {
	m.t.Helper()
	m.Home.AwaitStopped()
	m.SSH.Fail(m.Destination, "ssh: connect to host outpost port 22: No route to host")
	m.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	m.Outpost.Start()
	m.Home.Start()
	redialOnce(m.Outpost, func() { m.SSH.Restore("oldhome") })
	m.Outpost.AwaitStopped()
	m.Outpost.Start()
	m.SSH.Restore(m.Destination)
}

func homeUnit(s *testworld.Stack) string {
	return filepath.Join(s.Path("xdg-config"), "systemd", "user", "attn.service")
}

// redial fires the retry of the dial that s's daemon made while the other machine refused it, holding the home itself.
func redial(s *testworld.Stack) {
	s.T.Helper()
	redialOnce(s, func() {})
}

// redialOnce restores a route with restore once s's daemon has armed its retry over the failed one, then fires the retry,
// so the route is up for that dial alone.
func redialOnce(s *testworld.Stack, restore func()) {
	s.T.Helper()
	s.AwaitTimer(bridge.RetryTimer)
	restore()
	s.FirePending(bridge.RetryTimer)
}

func (m *movingPair) requireRoles(t *testing.T, homeIsHome bool) {
	t.Helper()
	if role(t, m.Home).IsHome() != homeIsHome || role(t, m.Outpost).IsHome() == homeIsHome {
		t.Fatalf("roles: home %+v, target %+v; want the first machine home: %v", role(t, m.Home), role(t, m.Outpost), homeIsHome)
	}
}

func (m *movingPair) requireShellsKept(t *testing.T, app *testworld.Peer, tag, pidHome, pidOut string) {
	t.Helper()
	if a, b := m.echo(app, tag); a != pidHome || b != pidOut {
		t.Fatalf("pids: %s->%s, %s->%s", pidHome, a, pidOut, b)
	}
}

func (m *movingPair) requireMoved(t *testing.T, homeMachine, pidHome, pidOut string) {
	t.Helper()
	m.requireRoles(t, false)
	requireUnitEnabled(t, m.Outpost)
	app := m.Outpost.App()
	awaitConnected(t, app, homeMachine)
	m.requireShellsKept(t, app, "moved", pidHome, pidOut)
}

func TestHomeMoveSurvivesAKillAtEachStep(t *testing.T) {
	before := []struct{ name, home, target string }{
		{"the home after it fenced", "home-move-fenced", ""},
		{"the home after the target staged", "home-move-staged", ""},
	}
	for _, kill := range before {
		t.Run("before commit: "+kill.name, func(t *testing.T) {
			m := newCrashingPair(t, kill.home, kill.target)
			homeMachine := role(t, m.Home).MachineID
			pidHome, pidOut := m.echo(m.App, "start")
			_ = m.Home.Attn("home", "move", "outpost", "--via", "oldhome")
			m.Home.AwaitCrash()
			m.Home.Start()
			m.requireRoles(t, true)
			app := m.Home.App()
			awaitConnected(t, app, m.Host)
			m.requireShellsKept(t, app, "after", pidHome, pidOut)
			awaitMachineNotebook(t, app, m.Host, protocol.OutpostNotebookStateInSync)
			if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
				t.Fatalf("a new move after the kill: %s", describeMove(move))
			}
			m.Home.AwaitStopped()
			m.Outpost.AwaitStopped()
			m.Home.Start()
			m.Outpost.Start()
			m.requireMoved(t, homeMachine, pidHome, pidOut)
		})
	}
	during := []struct{ name, home, target string }{
		{"the home as it commits", "home-move-committing", ""},
		{"the target as it commits", "", "home-move-target-committing"},
		{"the home after the target committed", "home-move-target-confirmed", ""},
	}
	for _, kill := range during {
		t.Run("during commit: "+kill.name, func(t *testing.T) {
			m := newCrashingPair(t, kill.home, kill.target)
			homeMachine := role(t, m.Home).MachineID
			pidHome, pidOut := m.echo(m.App, "start")
			_ = m.Home.Attn("home", "move", "outpost", "--via", "oldhome")
			killed, other := m.Home, m.Outpost
			if kill.target != "" {
				killed, other = m.Outpost, m.Home
			}
			killed.AwaitCrash()
			if kill.name == "the home after the target committed" {
				other.AwaitStopped()
				m.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
				other.Start()
				killed.Start()
				redialOnce(m.Outpost, func() { m.SSH.Restore("oldhome") })
				m.Home.AwaitStopped()
				m.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
				m.Home.Start()
				redialOnce(m.Outpost, func() { m.SSH.Restore("oldhome") })
				m.requireMoved(t, homeMachine, pidHome, pidOut)
				return
			}
			killed.Start()
			awaitOutpost(t, m.Home.App(), m.Host, func(row protocol.OutpostInfo) bool {
				return row.State == protocol.OutpostStateConnected || strings.Contains(protocol.Deref(row.LastError), "since move")
			})
			if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
				t.Fatalf("running the move again: %s", describeMove(move))
			}
			m.Home.AwaitStopped()
			m.Outpost.AwaitStopped()
			m.Home.Start()
			m.Outpost.Start()
			m.requireMoved(t, homeMachine, pidHome, pidOut)
		})
	}
	applying := []string{"home-move-apply-database", "home-move-apply-enrollment", "home-move-apply-files", "home-move-apply-roots"}
	for _, point := range applying {
		t.Run("while each machine applies: "+point, func(t *testing.T) {
			m := newCrashingPair(t, "", "")
			homeMachine := role(t, m.Home).MachineID
			pidHome, pidOut := m.echo(m.App, "start")
			attachment := filepath.Join("attachments", "only-on-the-home.txt")
			if err := os.MkdirAll(filepath.Join(m.Home.Dir, "attachments"), 0o700); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(m.Home.Dir, attachment), []byte("kept"), 0o600); err != nil {
				t.Fatal(err)
			}
			if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
				t.Fatalf("move: %s", describeMove(move))
			}
			m.Home.AwaitStopped()
			m.Outpost.AwaitStopped()
			for _, s := range []*testworld.Stack{m.Home, m.Outpost} {
				s.CrashWhileStartingAt(point)
				s.Start()
			}
			m.requireMoved(t, homeMachine, pidHome, pidOut)
			if data, err := os.ReadFile(filepath.Join(m.Outpost.Dir, attachment)); string(data) != "kept" {
				t.Fatalf("an attachment the target lacked, on the new home after a retried apply: %q, %v", data, err)
			}
		})
	}
	t.Run("rollback after the new home failed to start", func(t *testing.T) {
		m := newCrashingPair(t, "", "")
		pidHome, pidOut := m.echo(m.App, "start")
		unit := homeUnit(m.Home)
		if err := os.MkdirAll(filepath.Dir(unit), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(unit, []byte("[Service]\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		m.Home.AwaitStopped()
		m.Outpost.AwaitStopped()
		m.Outpost.CrashWhileStartingAt("home-move-apply-files")
		m.Home.Start()
		if back := homeMoveJSON(t, m.Home, "rollback"); back.Step != "rolling-back" {
			t.Fatalf("rollback: %s", describeMove(back))
		}
		m.restartAfterRollback()
		defer m.Home.FireTimers(bridge.RetryTimer)()
		m.requireRoles(t, true)
		app := m.Home.App()
		awaitConnected(t, app, m.Host)
		m.requireShellsKept(t, app, "rolled-back", pidHome, pidOut)
		if _, err := os.Stat(unit); err != nil {
			t.Fatalf("the unit that starts the home is gone after the rollback: %v", err)
		}
	})
	t.Run("a machine setting the target took after it staged survives the move", func(t *testing.T) {
		m := newCrashingPair(t, "home-move-committing", "")
		homeMachine := role(t, m.Home).MachineID
		pidHome, pidOut := m.echo(m.App, "start")
		_ = m.Home.Attn("home", "move", "outpost", "--via", "oldhome")
		m.Home.AwaitCrash()
		requireStdout(t, m.Outpost.Attn("settings", "set", "worktree_sweep_enabled", "false"), "false")
		m.Home.Start()
		awaitOutpost(t, m.Home.App(), m.Host, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
		if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
			t.Fatalf("finishing the move: %s", describeMove(move))
		}
		m.Home.AwaitStopped()
		m.Outpost.AwaitStopped()
		m.Home.Start()
		m.Outpost.Start()
		m.requireMoved(t, homeMachine, pidHome, pidOut)
		requireStdout(t, m.Outpost.Attn("settings", "get", "worktree_sweep_enabled"), "false")
	})
	t.Run("a check while the move commits changes nothing", func(t *testing.T) {
		m := newCrashingPair(t, "home-move-committing", "")
		_ = m.Home.Attn("home", "move", "outpost", "--via", "oldhome")
		m.Home.AwaitCrash()
		m.Home.Start()
		awaitOutpost(t, m.Home.App(), m.Host, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
		if check := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome", "--check"); check.Step != "committing" {
			t.Fatalf("a check of the committing move: %s", describeMove(check))
		}
		if status := homeMoveJSON(t, m.Home, "status"); status.Step != "committing" {
			t.Fatalf("the move after its check: %s", describeMove(status))
		}
		m.requireRoles(t, true)
	})
	t.Run("rollback after the target died as it committed leaves it no unit", func(t *testing.T) {
		m := newCrashingPair(t, "", "home-move-target-committing")
		_ = m.Home.Attn("home", "move", "outpost", "--via", "oldhome")
		m.Outpost.AwaitCrash()
		m.Outpost.Start()
		awaitOutpost(t, m.Home.App(), m.Host, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
		if back := homeMoveJSON(t, m.Home, "rollback"); back.Step != "aborted" {
			t.Fatalf("rollback: %s", describeMove(back))
		}
		if _, err := os.Stat(homeUnit(m.Outpost)); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("the target that never committed has a unit that starts it as the home: %v", err)
		}
		m.requireRoles(t, true)
	})
	t.Run("rollback from the app after the new home failed to start", func(t *testing.T) {
		m := newCrashingPair(t, "", "")
		pidHome, pidOut := m.echo(m.App, "start")
		if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		m.Home.AwaitStopped()
		m.Outpost.AwaitStopped()
		m.Outpost.CrashWhileStartingAt("home-move-apply-files")
		m.Home.Start()
		app := m.Home.App()
		ask := func(id string, message any) protocol.HomeMove {
			result := testworld.Request(app, message, protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == id })
			if !result.Success || result.HomeMove == nil {
				t.Fatalf("%s: %+v", id, result)
			}
			return *result.HomeMove
		}
		latest := ask("status", protocol.HomeMoveStatusMessage{Cmd: protocol.CmdHomeMoveStatus, RequestID: protocol.Ptr("status")})
		if protocol.Deref(latest.Side) != "from" || latest.Step != "applied" || protocol.Deref(latest.To) != "outpost" {
			t.Fatalf("the app reads the old home's move as %s, want side from, step applied, to outpost", describeMove(latest))
		}
		if back := ask("rollback", protocol.HomeMoveRollbackMessage{Cmd: protocol.CmdHomeMoveRollback, RequestID: protocol.Ptr("rollback")}); back.Step != "rolling-back" {
			t.Fatalf("rollback from the app: %s", describeMove(back))
		}
		m.restartAfterRollback()
		defer m.Home.FireTimers(bridge.RetryTimer)()
		m.requireRoles(t, true)
		app = m.Home.App()
		awaitConnected(t, app, m.Host)
		m.requireShellsKept(t, app, "rolled-back", pidHome, pidOut)
	})
}

func TestHomeMoveToAMachineThatDialsTheHome(t *testing.T) {
	healthy := func(w *reverseWorld) {
		healthyMachine(t, w.home)
		healthyMachine(t, w.laptop)
	}
	joined := func(t *testing.T) (*reverseWorld, string, string) {
		w := newReverseWorldWith(t, healthy)
		laptop := w.join().ID
		awaitMachineNotebook(t, w.app, laptop, protocol.OutpostNotebookStateInSync)
		return w, role(t, w.home).MachineID, laptop
	}
	t.Run("a home killed after the target committed finishes the move when the target dials it", func(t *testing.T) {
		w, homeMachine, laptop := joined(t)
		w.home.Stop()
		w.home.StartCrashingAt("home-move-target-confirmed")
		redial(w.laptop)
		app := w.home.App()
		awaitConnected(t, app, laptop)
		awaitMachineNotebook(t, app, laptop, protocol.OutpostNotebookStateInSync)
		_ = w.home.Attn("home", "move", w.name, "--via", "home")
		w.home.AwaitCrash()
		w.laptop.AwaitStopped()
		w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")
		w.laptop.Start()
		w.home.Start()
		redialOnce(w.laptop, func() { w.ssh.Restore("home") })
		w.home.AwaitStopped()
		w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")
		finished := w.home.PassesOf(pausepoint.HomeMoveFinished)
		w.home.Start()
		redialOnce(w.laptop, func() { w.ssh.Restore("home") })
		if !role(t, w.laptop).IsHome() || role(t, w.home).IsHome() {
			t.Fatalf("roles: old home %+v, target %+v; want the target home", role(t, w.home), role(t, w.laptop))
		}
		awaitConnected(t, w.laptop.App(), homeMachine)
		<-finished
		if done := homeMoveJSON(t, w.home, "status"); done.Step != "done" {
			t.Fatalf("the old home's move once the new home bridged: %s", describeMove(done))
		}
	})
	t.Run("a machine that dials the old home is told to join the new one, and joins it", func(t *testing.T) {
		w := newReverseWorldWith(t, healthy)
		third := testworld.NewStack(t)
		w.ssh.Use(third.World)
		third.Start()
		requireStdout(t, third.Attn("enrollment", "join", "--name", "third", "home"), "dial:       home (bridged)")
		thirdMachine := role(t, third).MachineID
		awaitMachineNotebook(t, w.app, thirdMachine, protocol.OutpostNotebookStateInSync)
		laptop := w.join().ID
		awaitMachineNotebook(t, w.app, laptop, protocol.OutpostNotebookStateInSync)
		if move := homeMoveJSON(t, w.home, "move", laptop, "--via", "home"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		w.home.AwaitStopped()
		w.laptop.AwaitStopped()
		w.home.Start()
		w.laptop.Start()
		redial(third)
		third.AwaitTimer(bridge.RetryTimer)
		if status := third.Attn("enrollment", "status").Stdout; !strings.Contains(status, "attn enrollment join") || !strings.Contains(status, "is an outpost of "+w.homeName) {
			t.Fatalf("a machine dialing the old home after the move is not told where the home went:\n%s", status)
		}
		w.ssh.Route("laptop", w.laptop)
		requireStdout(t, third.Attn("enrollment", "join", "laptop"), "dial:       laptop (bridged)")
		awaitConnected(t, w.laptop.App(), thirdMachine)
	})
	t.Run("a rollback on the old home reaches a target that took the home", func(t *testing.T) {
		w, _, laptop := joined(t)
		if move := homeMoveJSON(t, w.home, "move", w.name, "--via", "home"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		w.home.AwaitStopped()
		w.laptop.AwaitStopped()
		w.laptop.CrashWhileStartingAt("home-move-apply-files")
		w.home.Start()
		if back := homeMoveJSON(t, w.home, "rollback"); back.Step != "rolling-back" {
			t.Fatalf("rollback: %s", describeMove(back))
		}
		w.home.AwaitStopped()
		w.ssh.Fail("home", "ssh: connect to host home port 22: No route to host")
		w.home.Start()
		w.laptop.Start()
		redialOnce(w.laptop, func() { w.ssh.Restore("home") })
		w.laptop.AwaitStopped()
		w.laptop.Start()
		if !role(t, w.home).IsHome() || role(t, w.laptop).IsHome() {
			t.Fatalf("roles: old home %+v, target %+v; want the old home home", role(t, w.home), role(t, w.laptop))
		}
		awaitConnected(t, w.home.App(), laptop)
	})
}

func unitEnvironment(t *testing.T, unit string) []string {
	t.Helper()
	var env []string
	for _, line := range strings.Split(unit, "\n") {
		value, ok := strings.CutPrefix(line, "Environment=")
		if !ok {
			continue
		}
		unquoted, err := strconv.Unquote(value)
		if err != nil {
			t.Fatalf("unit line %q: %v", line, err)
		}
		env = append(env, unquoted)
	}
	return env
}

func TestTheNewHomesUnitStartsItAloneAndItsAutomationsRun(t *testing.T) {
	home, outpost := testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude)), testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude))
	config := outpost.Path("xdg-config")
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	pair.SSH.Use(outpost.World)
	pair.SSH.Route("oldhome", home)
	healthyMachine(t, home)
	healthyMachine(t, outpost)
	outpost.Vars = append(outpost.Vars, "DISPLAY=:42", "XAUTHORITY="+outpost.Path("login.Xauthority"))
	pair.Start()
	spec := outpost.Path("check.yaml")
	work := outpost.Path("work")
	if err := os.MkdirAll(work, 0o755); err != nil {
		t.Fatal(err)
	}
	raw := fmt.Sprintf("api_version: attn.dev/automations/v1alpha1\nname: Check\ntrigger: {type: manual}\nprompt: Check.\nlaunch: {driver: claude}\nlocation: {type: directory, path: %q}\n", work)
	if err := os.WriteFile(spec, []byte(raw), 0o600); err != nil {
		t.Fatal(err)
	}
	var check protocol.AutomationDefinitionSummary
	home.Attn("automation", "apply", "--file", spec).JSON(t, &check)
	awaitMachineNotebook(t, pair.App, pair.Host, protocol.OutpostNotebookStateInSync)

	if move := homeMoveJSON(t, home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
		t.Fatalf("move: %s", describeMove(move))
	}
	home.AwaitStopped()
	outpost.AwaitStopped()

	units, err := filepath.Glob(filepath.Join(config, "systemd", "user", "attn*.service"))
	if err != nil || len(units) != 1 {
		t.Fatalf("units under %s: %v %v", config, units, err)
	}
	data, err := os.ReadFile(units[0])
	if err != nil {
		t.Fatal(err)
	}
	unit := string(data)
	for _, want := range []string{" daemon\n", "Restart=always\n", "KillMode=process\n", "WantedBy=default.target\n"} {
		if !strings.Contains(unit, want) {
			t.Fatalf("unit lacks %q:\n%s", want, unit)
		}
	}
	env := unitEnvironment(t, unit)
	if !slices.Contains(env, "ATTN_DATA_DIR="+outpost.Dir) {
		t.Fatalf("unit environment %v does not name the data folder %s", env, outpost.Dir)
	}
	for _, entry := range env {
		if name, _, _ := strings.Cut(entry, "="); name == "DISPLAY" || name == "XAUTHORITY" {
			t.Errorf("the unit fixes %s, so a later login's display never reaches the home", entry)
		}
	}
	name := filepath.Base(units[0])
	calls, err := os.ReadFile(filepath.Join(outpost.Dir, "systemctl.log"))
	if err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"--user enable " + name, "--user start --no-block " + name} {
		if !strings.Contains(string(calls), want) {
			t.Fatalf("systemctl was not asked %q:\n%s", want, calls)
		}
	}

	pair.SSH.Fail("oldhome", "ssh: connect to host oldhome port 22: No route to host")
	outpost.Vars = append(outpost.Vars, env...)
	outpost.Start()
	if !role(t, outpost).IsHome() {
		t.Fatalf("the unit started an outpost: %+v", role(t, outpost))
	}
	requireStdout(t, outpost.Attn("automation", "run", strconv.Itoa(check.ID)))
	outpost.AwaitJobsSettled()
	var runs []protocol.AutomationRunSummary
	outpost.Attn("automation", "runs", strconv.Itoa(check.ID), "--json").JSON(t, &runs)
	if len(runs) != 1 || runs[0].State != "delivered" {
		t.Fatalf("the new home did not deliver a run of the moved automation: %+v", runs)
	}
}

func TestTheNewHomeRunsUnderItsUnitWhateverStartsFirst(t *testing.T) {
	moved := func(t *testing.T) (*movingPair, string, string, string) {
		m := newMovingPair(t, nil)
		pidHome, pidOut := m.echo(m.App, "start")
		awaitMachineNotebook(t, m.App, m.Host, protocol.OutpostNotebookStateInSync)
		if move := homeMoveJSON(t, m.Home, "move", "outpost", "--via", "oldhome"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		m.Home.AwaitStopped()
		m.Outpost.AwaitStopped()
		unit, err := os.ReadFile(homeUnit(m.Outpost))
		if err != nil {
			t.Fatal(err)
		}
		m.Outpost.Vars = append(m.Outpost.Vars, unitEnvironment(t, string(unit))...)
		return m, pidHome, pidOut, role(t, m.Home).MachineID
	}
	t.Run("a reverse dial that arrives before the unit starts the home through the unit", func(t *testing.T) {
		w := newReverseWorldWith(t, func(w *reverseWorld) {
			healthyMachine(t, w.home)
			healthyMachine(t, w.laptop)
		})
		third := testworld.NewStack(t)
		w.ssh.Use(third.World)
		third.Start()
		requireStdout(t, third.Attn("enrollment", "join", "--name", "third", "home"), "dial:       home (bridged)")
		thirdMachine := role(t, third).MachineID
		laptop := w.join().ID
		awaitMachineNotebook(t, w.app, laptop, protocol.OutpostNotebookStateInSync)
		if move := homeMoveJSON(t, w.home, "move", laptop, "--via", "home"); move.Step != "committed" {
			t.Fatalf("move: %s", describeMove(move))
		}
		w.home.AwaitStopped()
		w.laptop.AwaitStopped()
		unit, err := os.ReadFile(homeUnit(w.laptop))
		if err != nil {
			t.Fatal(err)
		}
		w.laptop.Vars = append(w.laptop.Vars, unitEnvironment(t, string(unit))...)
		asked := unitStarts(t, w.laptop)
		outside := w.laptop.PassesOf(pausepoint.DaemonEnrollmentLoaded)
		w.ssh.Route("laptop", w.laptop)
		joined := make(chan testworld.Result, 1)
		go func() { joined <- third.Attn("enrollment", "join", "laptop") }()
		select {
		case unit := <-asked:
			if unit != "attn.service" {
				t.Fatalf("the dial asked systemd to start %q, want attn.service", unit)
			}
		case <-outside:
			_, calls := lastEnablement(w.laptop)
			t.Fatalf("a reverse dial started the new home's daemon outside its unit; systemctl calls:\n%s", calls)
		case <-time.After(fakeagent.HangGuard):
			t.Fatalf("a reverse dial started no daemon on the new home within %s", fakeagent.HangGuard)
		}
		w.laptop.Start()
		requireStdout(t, <-joined, "dial:       laptop (bridged)")
		awaitConnected(t, w.laptop.App(), thirdMachine)
	})
	t.Run("a daemon running when the unit starts hands the home to the unit's daemon", func(t *testing.T) {
		m, pidHome, pidOut, homeMachine := moved(t)
		m.Home.Start()
		m.Outpost.Start()
		unit := m.Outpost.Launch(testworld.Invocation{Args: []string{"daemon"}})
		t.Cleanup(unit.Kill)
		unit.AwaitStderr("(pid ")
		m.Outpost.Stop()
		ensured := m.Outpost.Attn("daemon", "ensure")
		pid, err := os.ReadFile(filepath.Join(m.Outpost.Dir, "attn.pid"))
		if err != nil {
			t.Fatal(err)
		}
		if ensured.Code != 0 || strings.TrimSpace(string(pid)) != strconv.Itoa(unit.PID()) {
			stdout, stderr := unit.Output()
			t.Fatalf("ensure once the other daemon stopped: %+v, daemon pid %s; want the unit's daemon %d running the home\n%s%s", ensured, pid, unit.PID(), stdout, stderr)
		}
		app := m.Outpost.App()
		awaitConnected(t, app, homeMachine)
		if a, b := m.echo(app, "adopted"); a != pidHome || b != pidOut {
			t.Fatalf("pids once the unit's daemon runs the home: %s->%s, %s->%s", pidHome, a, pidOut, b)
		}
	})
}

func TestAnAppAwayFromItsHomeReadsAndRollsBackThisMachinesMove(t *testing.T) {
	w := newReverseWorld(t)
	w.join()
	w.laptop.App()
	w.home.Stop()
	w.laptop.AwaitTimer(bridge.RetryTimer)
	away := awaitHomeDial(t, w.laptop, "dialing")
	answer := func(id string, message any) protocol.HomeMoveResultMessage {
		return testworld.Request(away, message, protocol.EventHomeMoveResult, func(r protocol.HomeMoveResultMessage) bool { return r.RequestID == id })
	}
	status := answer("status", protocol.HomeMoveStatusMessage{Cmd: protocol.CmdHomeMoveStatus, RequestID: protocol.Ptr("status")})
	if !status.Success || status.HomeMove == nil || status.HomeMove.Step != "none" {
		t.Fatalf("home_move_status away from the home: %+v", status)
	}
	rollback := answer("rollback", protocol.HomeMoveRollbackMessage{Cmd: protocol.CmdHomeMoveRollback, RequestID: protocol.Ptr("rollback")})
	if rollback.Success || !strings.Contains(protocol.Deref(rollback.Error), "no move to roll back") {
		t.Fatalf("home_move_rollback with no move, away from the home: %+v", rollback)
	}
}
