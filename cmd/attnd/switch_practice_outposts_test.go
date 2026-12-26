package main_test

import (
	"context"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/victorarias/attn/internal/bridge"
	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/setting"
	"github.com/victorarias/attn/internal/stepclock"
	"github.com/victorarias/attn/internal/switchpractice"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	practiceBed = "Practice"
	// notebookSyncRestart is the Rust daemon's timer that starts its sync program again.
	notebookSyncRestart = stepclock.Name("notebook-sync-restart")
)

// practiceOutpost is a machine of the practice home, with a shell and an agent that run through every change.
type practiceOutpost struct {
	*testworld.Stack
	name string
	// away is true for the machine that no change reaches. It comes back on the build before and is updated then.
	away      bool
	gone      bool
	host      string
	shell     string
	agentID   string
	agent     *fakeagent.Run
	asks      int
	seed      string
	worktrees *practiceWorktrees
}

func (h *practiceHome) prepareOutposts(t *testing.T, first string) {
	t.Helper()
	h.ssh = testworld.NewSSH(t)
	h.ssh.Use(h.World)
	h.InstallsOnOutposts(filepath.Join(h.Dir, "sends", "attn"), "")
	h.sendsToOutposts(t, first)
	for _, o := range []*practiceOutpost{{name: "near"}, {name: "far", away: true}} {
		o.Stack = testworld.NewStack(t, testworld.WithAgents(fakeagent.Claude, practiceShell))
		o.Vars = append(o.Vars, "SHELL=/bin/bash")
		o.RunFrom(first)
		h.ssh.Route(o.name, o.Stack)
		o.RunFrom(h.ssh.InstallPath(o.Stack))
		h.outposts = append(h.outposts, o)
	}
}

// sendsToOutposts sets the build that the home installs on its outposts, which is the home's own outside a test.
func (h *practiceHome) sendsToOutposts(t *testing.T, attn string) {
	t.Helper()
	copyPair(t, attn, filepath.Join(h.Dir, "sends"))
}

func (h *practiceHome) addOutposts(t *testing.T) {
	t.Helper()
	t.Cleanup(func() {
		if !t.Failed() {
			return
		}
		for _, row := range outpostsShownAt(h.app, h.app.EventCount()) {
			t.Logf("%s ends %s, %s, on %s: %s; update %+v", row.Name, row.State, row.Reach, protocol.Deref(row.Build), protocol.Deref(row.LastError), row.Update)
		}
		h.LogDaemonTail()
		for _, o := range h.outposts {
			t.Logf("%s has agent %s and shell %s", o.name, o.agentID, o.shell)
			o.LogDaemonTail()
		}
	})
	for _, o := range h.outposts {
		h.app.Send(protocol.AddOutpostMessage{Cmd: protocol.CmdAddOutpost, Name: o.name, Destination: o.name})
		o.host = o.row(h, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected }).ID
	}
}

func (o *practiceOutpost) fill(t *testing.T, h *practiceHome) {
	t.Helper()
	o.row(h, func(row protocol.OutpostInfo) bool {
		return row.Notebook != nil && row.Notebook.State == protocol.OutpostNotebookStateInSync
	})
	there := func(m *protocol.SpawnSessionMessage) { m.Host = protocol.Ptr(o.host) }
	o.agentID = h.Spawn(h.app, fakeagent.Claude, o.Path("shop"), there)
	o.agent = o.LaunchedCarrying(h.app.Terminal(o.agentID))
	o.shell = h.Spawn(h.app, practiceShell, o.Path("shell"), there)
	h.app.TypeLine(o.shell, "kept="+o.name+"; echo ready-$kept")
	h.app.AwaitScreen(o.shell, "ready-"+o.name)
	o.requireCopied(t, h)
	o.plant(t, h)
	o.worktrees = newPracticeWorktrees(t, h, o.Stack, o.host, func(args ...string) testworld.Result {
		return o.Run(testworld.Invocation{Args: args, Terminal: h.app.Terminal(o.agentID), Dir: o.Path("shop")})
	})
}

// requireConversationKnown waits until the home holds the transcript path of the agent on the outpost.
func (o *practiceOutpost) requireConversationKnown(t *testing.T, h *practiceHome) {
	t.Helper()
	app := h.App()
	defer app.Close()
	testworld.AwaitSessionFromConnect(app, o.agentID, func(s protocol.Session) bool { return protocol.Deref(s.ConversationStarted) })
}

// requireCopied waits until the outpost has every row that the home sent it until now.
func (o *practiceOutpost) requireCopied(t *testing.T, h *practiceHome) {
	t.Helper()
	there := o.App()
	defer there.Close()
	// An outpost does not announce a copied session. It announces a copied setting, and copies arrive in order.
	h.copied++
	key, value := setting.AutoSettleArmSeconds.Key, strconv.Itoa(60+h.copied)
	requireStdout(t, h.Attn("settings", "set", key, value), value)
	testworld.Await(there, protocol.EventSettingsUpdated, func(m protocol.SettingsUpdatedMessage) bool { return m.Settings[key] == value })
}

const practiceResult = "Found on the outpost.\n"

// plant has the agent of the outpost plant a seed in the home's bed and attach a file to it.
func (o *practiceOutpost) plant(t *testing.T, h *practiceHome) {
	t.Helper()
	writeFileAt(t, o.Path("shop", "result.md"), practiceResult)
	run := func(args ...string) testworld.Result {
		t.Helper()
		ran := o.Run(testworld.Invocation{Args: args, Terminal: h.app.Terminal(o.agentID), Dir: o.Path("shop")})
		if ran.Code != 0 {
			t.Fatalf("attn %q on %s exited %d: %s", args, o.name, ran.Code, ran.Stderr)
		}
		return ran
	}
	var seed protocol.Seed
	run("seed", "plant", "Work on "+o.name, "-m", "Body of the work.", "--bed", practiceBed, "--json").JSON(t, &seed)
	o.seed = seed.ID
	run("seed", "attach", o.seed, "--path", "result.md", "--copy")
}

// requireNotebook writes a note on both machines and waits until each holds every note and the seed's file.
func (o *practiceOutpost) requireNotebook(t *testing.T, h *practiceHome, app *testworld.Peer) {
	t.Helper()
	atHome, there := notebookPath(h.Stack), outpostCopyPlacement(o.Stack, "notebook", notebookPath(h.Stack))
	want := map[string]string{filepath.Join("seeds", o.seed, "result.md"): practiceResult}
	for n := range o.asks {
		for _, side := range []string{"home", "outpost"} {
			want[fmt.Sprintf("practice/%s-%d-by-%s.md", o.name, n+1, side)] = fmt.Sprintf("note %d by the %s", n+1, side)
		}
	}
	for side, folder := range map[string]string{"home": atHome, "outpost": there} {
		name := fmt.Sprintf("practice/%s-%d-by-%s.md", o.name, o.asks, side)
		writeFileAt(t, filepath.Join(folder, name), want[name])
	}
	missing := func() []string {
		var missing []string
		for name, text := range want {
			for _, folder := range []string{atHome, there} {
				if path := filepath.Join(folder, name); !fileHolds(path, text, false) {
					missing = append(missing, path)
				}
			}
		}
		return missing
	}
	ctx, stopRetries := context.WithCancel(t.Context())
	defer stopRetries()
	for _, s := range []*testworld.Stack{h.Stack, o.Stack} {
		defer s.CloseWatchWindows()()
		go s.Clock().FireEach(ctx, daemon.NotebookStreamRetryTimer)
		go s.Clock().FireEach(ctx, notebookSyncRestart)
	}
	if len(missing()) == 0 {
		return
	}
	arrived := false
	defer func() {
		if !arrived {
			t.Logf("%s and the home lack %q", o.name, missing())
		}
	}()
	testworld.Await(app, protocol.EventOutpostsUpdated, func(protocol.OutpostsUpdatedMessage) bool { return len(missing()) == 0 })
	arrived = true
}

// row is the outpost as the home shows it, once it is as asked.
func (o *practiceOutpost) row(h *practiceHome, asked func(protocol.OutpostInfo) bool) protocol.OutpostInfo {
	var found protocol.OutpostInfo
	match := func(rows []protocol.OutpostInfo) bool {
		for _, row := range rows {
			if row.Name == o.name && asked(row) {
				found = row
				return true
			}
		}
		return false
	}
	mark := h.app.EventCount()
	if match(outpostsShownAt(h.app, mark)) {
		return found
	}
	testworld.AwaitSince(h.app, mark, protocol.EventOutpostsUpdated, func(m protocol.OutpostsUpdatedMessage) bool { return match(m.Outposts) })
	return found
}

// reached waits until the home and the outpost work together, and updates an outpost that the home refuses.
func (o *practiceOutpost) reached(t *testing.T, h *practiceHome) {
	t.Helper()
	defer h.FireTimers(bridge.RetryTimer)()
	works := func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected }
	row := o.row(h, func(row protocol.OutpostInfo) bool { return works(row) || row.State == protocol.OutpostStateRefused })
	if works(row) {
		return
	}
	t.Logf("%s is refused and gets the update now: %s", o.name, protocol.Deref(row.LastError))
	h.app.Send(protocol.UpdateOutpostMessage{Cmd: protocol.CmdUpdateOutpost, ID: o.host})
	o.row(h, works)
}

func (o *practiceOutpost) drop(h *practiceHome) {
	o.gone = true
	h.ssh.Fail(o.name, "ssh: connect to host machine port 22: No route to host")
	h.ssh.ExitMaster(h.Stack, o.host)
	o.row(h, func(row protocol.OutpostInfo) bool { return row.State != protocol.OutpostStateConnected })
}

// reconnectedWithoutRepair cuts the link and gives it back. It fails when the link or the Notebook then needs a second try,
// which the timers that requireAsItWas fires would hide.
func (o *practiceOutpost) reconnectedWithoutRepair(t *testing.T, h *practiceHome) {
	t.Helper()
	logged := func(s *testworld.Stack) string {
		log, err := os.ReadFile(filepath.Join(s.Dir, "daemon.log"))
		if err != nil {
			t.Fatal(err)
		}
		return string(log)
	}
	retries := "outpost " + o.host + " retrying in "
	uncut := len(logged(h.Stack))
	o.drop(h)
	h.AwaitArmed(bridge.RetryTimer)
	cut := len(logged(o.Stack))
	o.back(h)
	h.FirePending(bridge.RetryTimer)
	o.row(h, func(row protocol.OutpostInfo) bool { return row.State == protocol.OutpostStateConnected })
	o.requireAsItWas(t, h)
	// A second try heals, so only the logs show it. The Rust daemon writes its log from a thread of its own, so only the
	// order of the lines tells what followed the cut.
	_, atHome, found := strings.Cut(logged(h.Stack)[uncut:], retries)
	if !found {
		t.Fatalf("the home logged no retry for the cut link of %s", o.name)
	}
	for line := range strings.Lines(atHome + logged(o.Stack)[cut:]) {
		if strings.Contains(line, "Notebook stream: ") || strings.Contains(line, retries) {
			t.Errorf("%s needed a second try after its link came back: %s", o.name, strings.TrimSpace(line))
		}
	}
}

// killed kills the outpost's daemon and waits until the home reaches the one that takes its place.
func (o *practiceOutpost) killed(t *testing.T, h *practiceHome) {
	t.Helper()
	defer h.FireTimers(bridge.RetryTimer)()
	mark := h.app.EventCount()
	h.kill(t, o.running(t))
	outpostStateSince(h.app, o.name, protocol.OutpostStateConnected, mark)
}

func (o *practiceOutpost) back(h *practiceHome) {
	h.ssh.Restore(o.name)
	o.gone = false
}

func (o *practiceOutpost) running(t *testing.T) int { return runningIn(t, o.Dir) }

func (o *practiceOutpost) requireProgram(t *testing.T, attn string) {
	t.Helper()
	requireRuns(t, o.running(t), filepath.Join(o.Dir, "install", ".local", "bin", "attnd"), attn)
}

func (o *practiceOutpost) requireAsItWas(t *testing.T, h *practiceHome) {
	t.Helper()
	o.reached(t, h)
	o.asks++
	app := h.App()
	defer app.Close()
	idle := func(s protocol.Session) bool { return s.State == protocol.SessionStateIdle }
	before := testworld.AwaitSessionFromConnect(app, o.agentID, idle)
	app.TypeLine(o.shell, fmt.Sprintf("head -n 1; echo still-$kept-%d", o.asks))
	testworld.AwaitSession(app, o.shell, func(s protocol.Session) bool { return s.State == protocol.SessionStateWorking })
	app.TypeLine(o.shell, "go on")
	testworld.AwaitSession(app, o.shell, idle)
	app.AwaitScreen(o.shell, fmt.Sprintf("still-%s-%d", o.name, o.asks))
	o.agent.Input("And here?")
	o.agent.Prompted()
	o.agent.Reply("All is well.")
	o.worktrees.requireAsItWas(t)
	testworld.AwaitStateAfter(app, before, idle)
	o.requireCopied(t, h)
	o.requireNotebook(t, h, app)
	shown := showSeed(t, h.Stack, h.agentID, o.seed)
	if protocol.Deref(shown.Seed.Bed) != practiceBed || !slices.ContainsFunc(shown.Files, func(f protocol.SeedFile) bool { return f.Filename == "result.md" }) {
		t.Errorf("the seed of %s is %+v with files %+v, want it in bed %s with result.md", o.name, shown.Seed, shown.Files, practiceBed)
	}
}

func (o *practiceOutpost) databases(t *testing.T) switchpractice.Tables[string] {
	t.Helper()
	read, err := switchpractice.Read(o.Dir, switchpractice.Printed)
	if err != nil {
		t.Fatal(err)
	}
	return read
}

// changeWithOutposts changes the home and then finds every outpost on the same build, the one that was away too.
func (h *practiceHome) changeWithOutposts(t *testing.T, next build, kill string) []map[string][]string {
	t.Helper()
	stored := map[*practiceOutpost]switchpractice.Tables[string]{}
	for _, o := range h.outposts {
		stored[o] = o.databases(t)
		if o.away {
			o.drop(h)
		}
	}
	h.sendsToOutposts(t, next.attn)
	steps := h.change(t, next.attn, next.version, kill)
	h.build = next.attn
	there := map[string][]string{}
	for _, o := range h.outposts {
		if o.away {
			o.back(h)
		}
		o.reached(t, h)
		o.requireProgram(t, next.attn)
		for what, changed := range stored[o].Changes(o.databases(t)) {
			there["outpost's "+what] = append(there["outpost's "+what], strings.Join(changed, "\n"))
		}
	}
	maps.Copy(steps[len(steps)-1], there)
	return steps
}
