package main_test

import (
	"crypto/rand"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/daemon"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/protocol"
	"github.com/victorarias/attn/internal/testworld"
)

const (
	// heldAfter is how much of a sync goes over the bridge before the test holds the rest, and heldFile a file too large to
	// arrive in that.
	heldAfter = 2 << 20
	heldFile  = 4 * heldAfter
)

// syncedNotebook is a folder of the user in a home's Notebook and in an outpost's copy of it, with what the user wrote on
// either side.
type syncedNotebook struct {
	t       *testing.T
	pair    *testworld.OutpostPair
	home    string
	outpost string
	// texts is what each file holds, on both sides, once they are in sync.
	texts     map[string]string
	conflicts []string
}

func newSyncedNotebook(t *testing.T) *syncedNotebook {
	home, outpost := testworld.NewStack(t), testworld.NewStack(t)
	pair := testworld.PrepareOutpostPair(t, home, outpost)
	n := &syncedNotebook{t: t, pair: pair, home: notebookPath(home, "work"), texts: map[string]string{}}
	n.outpost = filepath.Join(outpostCopyPlacement(outpost, "notebook", notebookPath(home)), "work")
	names := []string{"both.md", "nested/note.md"}
	for round := range 2 {
		names = append(names, fmt.Sprintf("gone-at-home-%d.md", round), fmt.Sprintf("gone-at-outpost-%d.md", round))
	}
	for _, name := range names {
		n.write(n.home, name, "first text of "+name)
	}
	pair.Start()
	awaitNotebookState(t, pair, protocol.OutpostNotebookStateInSync)
	n.requireTexts()
	return n
}

func (n *syncedNotebook) write(side, name, text string) {
	n.t.Helper()
	writeFileAt(n.t, filepath.Join(side, name), text)
	n.texts[name] = text
}

func (n *syncedNotebook) remove(side, name string) {
	n.t.Helper()
	if err := os.Remove(filepath.Join(side, name)); err != nil {
		n.t.Fatal(err)
	}
	delete(n.texts, name)
}

// startSending has the home send a file, and returns once the outpost has a part of it and gets no more.
func (n *syncedNotebook) startSending(name string) (resume func()) {
	n.t.Helper()
	content := make([]byte, heldFile)
	_, _ = rand.Read(content)
	held, resume := n.pair.SSH.HoldInputAfter(n.pair.Destination, heldAfter)
	n.write(n.home, name, string(content))
	stop := n.pair.Home.CloseWatchWindows()
	defer stop()
	select {
	case <-held:
	case <-time.After(fakeagent.HangGuard):
		n.t.Fatalf("the home sent less than %d bytes of the file within %s", heldAfter, fakeagent.HangGuard)
	}
	if fileHolds(filepath.Join(n.outpost, name), n.texts[name], false) {
		n.t.Fatalf("%s arrived whole through a bridge that held it after %d of %d bytes", name, heldAfter, heldFile)
	}
	return resume
}

// editApart is a round of the user's edits on two machines that do not hear each other: files of each side, deletions
// on each side, and one file that both change.
func (n *syncedNotebook) editApart(round int) {
	n.t.Helper()
	n.write(n.home, fmt.Sprintf("home-%d.md", round), fmt.Sprintf("the home's text of round %d", round))
	n.write(n.outpost, fmt.Sprintf("nested/outpost-%d.md", round), fmt.Sprintf("the outpost's text of round %d", round))
	n.write(n.outpost, "nested/note.md", fmt.Sprintf("the outpost's note of round %d", round))
	n.remove(n.home, fmt.Sprintf("gone-at-home-%d.md", round))
	n.remove(n.outpost, fmt.Sprintf("gone-at-outpost-%d.md", round))
	atHome, atOutpost := fmt.Sprintf("the home's side of round %d", round), fmt.Sprintf("the outpost's side of round %d", round)
	n.write(n.home, "both.md", atHome)
	n.write(n.outpost, "both.md", atOutpost)
	n.conflicts = append(n.conflicts, atHome, atOutpost)
}

// notes is each file of the user on a side.
func notes(t *testing.T, side string) map[string]string {
	t.Helper()
	held := map[string]string{}
	err := filepath.WalkDir(side, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name, _ := filepath.Rel(side, path)
		if entry.IsDir() {
			return nil
		}
		if strings.HasSuffix(name, ".md") {
			data, err := os.ReadFile(path)
			if errors.Is(err, fs.ErrNotExist) {
				return nil
			}
			held[name] = string(data)
			return err
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	return held
}

// missing says what a side has not yet, or has too much.
func (n *syncedNotebook) missing(side string) []string {
	held := notes(n.t, side)
	var missing []string
	for name, text := range n.texts {
		if name != "both.md" && held[name] != text {
			missing = append(missing, name)
		}
	}
	var texts []string
	copies := 0
	for name, text := range held {
		conflict := strings.HasPrefix(name, "both.sync-conflict-")
		if conflict {
			copies++
		}
		if conflict || name == "both.md" {
			texts = append(texts, text)
			continue
		}
		if _, expected := n.texts[name]; !expected {
			missing = append(missing, "an extra "+name)
		}
	}
	if want := len(n.conflicts) / 2; copies != want {
		missing = append(missing, fmt.Sprintf("%d conflict copies, not %d", want, copies))
	}
	for i := range len(n.conflicts) / 2 {
		// The winner of a round is the text that the next round replaces on both machines.
		last := i == len(n.conflicts)/2-1
		kept := 0
		for _, text := range n.conflicts[2*i : 2*i+2] {
			if slices.Contains(texts, text) {
				kept++
			}
		}
		if last && kept != 2 || kept == 0 {
			missing = append(missing, fmt.Sprintf("a text of both.md of round %d", i))
		}
	}
	return missing
}

func (n *syncedNotebook) requireTexts() {
	n.t.Helper()
	defer n.pair.Home.CloseWatchWindows()()
	defer n.pair.Outpost.CloseWatchWindows()()
	for _, side := range []string{n.home, n.outpost} {
		missing := n.missing(side)
		if len(missing) == 0 {
			continue
		}
		arrived := false
		n.t.Cleanup(func() {
			if !arrived {
				n.t.Logf("%s lacks %q", side, n.missing(side))
			}
		})
		testworld.Await(n.pair.App, protocol.EventOutpostsUpdated, func(protocol.OutpostsUpdatedMessage) bool { return len(n.missing(side)) == 0 })
		arrived = true
	}
}

func (n *syncedNotebook) start() {
	n.t.Helper()
	n.pair.Outpost.Start()
	n.pair.Home.Start()
	n.pair.App = n.pair.Home.App()
	state := awaitNotebookState(n.t, n.pair, protocol.OutpostNotebookStateInSync)
	if got, want := protocol.Deref(state.Conflicts), len(n.conflicts)/2; got != want {
		n.t.Fatalf("the first in_sync after a start counts %d conflict copies, not %d", got, want)
	}
}

func (n *syncedNotebook) requireSynced(round int) {
	n.t.Helper()
	n.requireTexts()
	state := awaitNotebookState(n.t, n.pair, protocol.OutpostNotebookStateInSync)
	if state.PreviousRoot != nil {
		n.t.Fatalf("round %d started a new first sync: it moved the outpost's copy to %s", round, *state.PreviousRoot)
	}
	n.requireTexts()
}

// TestANotebookSyncGoesOnAcrossRestartsWithEditsOnBothMachines also takes the folder from one daemon to another and back
// where ATTN_E2E_DAEMON_BIN names a second one.
func TestANotebookSyncGoesOnAcrossRestartsWithEditsOnBothMachines(t *testing.T) {
	t.Parallel()
	n := newSyncedNotebook(t)
	for round := range 2 {
		n.pair.Home.Stop()
		n.pair.Outpost.Stop()
		n.editApart(round)
		n.pair.Home.SwitchDaemon()
		n.pair.Outpost.SwitchDaemon()
		n.start()
		n.requireSynced(round)
	}
	t.Logf("two restarts kept %d files and %d conflict copies, one for each file that both machines changed", len(n.texts), len(n.conflicts)/2)
}

// TestDaemonsKilledInTheMiddleOfANotebookSyncStartAgainAndLoseNoText also has the daemon that ATTN_E2E_DAEMON_BIN names
// take the lock and the index of the killed one, and the other way round.
func TestDaemonsKilledInTheMiddleOfANotebookSyncStartAgainAndLoseNoText(t *testing.T) {
	t.Parallel()
	n := newSyncedNotebook(t)
	for round := range 2 {
		resume := n.startSending(fmt.Sprintf("large-%d.md", round))
		n.pair.Home.Kill()
		n.pair.Outpost.Kill()
		resume()
		if round == 0 {
			n.editApart(round)
		}
		n.pair.Home.SwitchDaemon()
		n.pair.Outpost.SwitchDaemon()
		n.start()
		n.requireSynced(round)
	}
	t.Logf("two kills in the middle of a sync kept %d files; conflict copies=%d", len(n.texts), len(n.conflicts)/2)
}

// notebookSyncProgram is the process id of the program in which a daemon runs its sync, or 0 for a daemon that runs it
// itself.
func notebookSyncProgram(t *testing.T, daemon int) int {
	t.Helper()
	for pid, name := range childrenOf(t, daemon) {
		if strings.HasPrefix(filepath.Base(name), "attn-notebook-s") {
			return pid
		}
	}
	return 0
}

func childrenOf(t *testing.T, parent int) map[int]string {
	t.Helper()
	listed, err := exec.Command("ps", "-axo", "pid=,ppid=,comm=").Output()
	if err != nil {
		t.Fatal(err)
	}
	children := map[int]string{}
	for line := range strings.Lines(string(listed)) {
		fields := strings.Fields(line)
		if len(fields) < 3 || fields[1] != strconv.Itoa(parent) {
			continue
		}
		if pid, err := strconv.Atoi(fields[0]); err == nil {
			children[pid] = strings.Join(fields[2:], " ")
		}
	}
	return children
}

func TestANotebookSyncProgramKilledInTheMiddleOfASyncStartsAgainAndLosesNoText(t *testing.T) {
	t.Parallel()
	n := newSyncedNotebook(t)
	stacks := slices.DeleteFunc([]*testworld.Stack{n.pair.Outpost, n.pair.Home}, func(stack *testworld.Stack) bool {
		return notebookSyncProgram(t, stack.DaemonPID()) == 0
	})
	if len(stacks) == 0 {
		t.Skip("these daemons run the sync themselves, so nothing can end it alone")
	}
	for _, stack := range []*testworld.Stack{n.pair.Outpost, n.pair.Home} {
		go stack.Clock().FireEach(t.Context(), "notebook-sync-restart")
		go stack.Clock().FireEach(t.Context(), daemon.NotebookStreamRetryTimer)
	}
	for round, stack := range stacks {
		resume := n.startSending(fmt.Sprintf("large-%d.md", round))
		killed := notebookSyncProgram(t, stack.DaemonPID())
		if killed == 0 {
			t.Fatal("the sync program ended before the test killed it")
		}
		if err := syscall.Kill(killed, syscall.SIGKILL); err != nil {
			t.Fatal(err)
		}
		n.write(n.home, fmt.Sprintf("home-%d.md", round), "written while the program was gone")
		n.write(n.outpost, fmt.Sprintf("outpost-%d.md", round), "written while the program was gone")
		resume()
		n.requireSynced(round)
		if again := notebookSyncProgram(t, stack.DaemonPID()); again == 0 || again == killed {
			t.Fatalf("the sync program is process %d after process %d was killed", again, killed)
		}
	}
	t.Logf("the program of %d machines was killed in the middle of a sync, and %d files are on both", len(stacks), len(n.texts))
}

// heldOpen is what a process has open, as Linux names it.
func heldOpen(t *testing.T, pid int) map[string]bool {
	t.Helper()
	held := map[string]bool{}
	entries, err := os.ReadDir(fmt.Sprintf("/proc/%d/fd", pid))
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if open, err := os.Readlink(fmt.Sprintf("/proc/%d/fd/%s", pid, entry.Name())); err == nil {
			held[open] = true
		}
	}
	return held
}

func TestNoProgramOfADaemonHoldsItsLockOrTheConnectionsOfItsNotebookSync(t *testing.T) {
	t.Parallel()
	if runtime.GOOS != "linux" {
		t.Skip("only Linux names what a process has open in /proc")
	}
	n := newSyncedNotebook(t)
	home := n.pair.Home
	shell := home.Spawn(n.pair.App, fakeagent.Harness(protocol.SessionAgentShell), home.Path("shell"))
	n.pair.App.TypeLine(shell, "echo started")
	n.pair.App.AwaitScreen(shell, "started")

	attnd, syncs := home.DaemonPID(), notebookSyncProgram(t, home.DaemonPID())
	lock := filepath.Join(home.Dir, "attn.pid")
	private := map[string]bool{lock: true}
	for _, pid := range []int{attnd, syncs} {
		if pid == 0 {
			continue
		}
		open := heldOpen(t, pid)
		if !open[lock] {
			t.Fatalf("process %d does not hold %s", pid, lock)
		}
		for name := range open {
			if strings.HasPrefix(name, "socket:") {
				private[name] = true
			}
		}
	}
	others := 0
	for pid, name := range childrenOf(t, attnd) {
		if pid == syncs {
			continue
		}
		others++
		for open := range heldOpen(t, pid) {
			if private[open] {
				t.Errorf("%s (process %d) holds %s of the daemon", name, pid, open)
			}
		}
	}
	if others == 0 {
		t.Fatal("the daemon has no other program, so the test shows nothing")
	}
	t.Logf("%d other programs of the daemon hold neither its lock nor its sockets", others)
}
