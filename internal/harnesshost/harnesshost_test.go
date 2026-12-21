package harnesshost_test

import (
	"bufio"
	"context"
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harnesshost"
	"github.com/victorarias/attn/internal/procreap"
	"github.com/victorarias/attn/internal/ptyhost"
)

type world struct {
	t     *testing.T
	cfg   harnesshost.Config
	hosts *harnesshost.Hosts
	bin   string
}

func newWorld(t *testing.T) *world {
	t.Helper()
	host := os.Getenv("ATTN_TEST_PTY_HOST")
	fake := os.Getenv("ATTN_FAKEAGENT_BIN")
	if host == "" || fake == "" {
		t.Fatal("ATTN_TEST_PTY_HOST or ATTN_FAKEAGENT_BIN is unset: run this test through scripts/test-go.sh")
	}
	root, err := os.MkdirTemp("", "hh")
	if err != nil {
		t.Fatal(err)
	}
	bin := filepath.Join(root, "bin")
	if err := os.MkdirAll(bin, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(fake, filepath.Join(bin, "fake-acp-agent")); err != nil {
		t.Fatal(err)
	}
	w := &world{t: t, bin: bin, cfg: harnesshost.Config{
		DataRoot:         filepath.Join(root, "data"),
		DaemonInstanceID: "test",
		Artifact:         ptyhost.Artifact{ID: "test", Path: host},
	}}
	w.hosts = harnesshost.New(w.cfg)
	t.Cleanup(func() {
		w.hosts.Close()
		for _, r := range harnesshost.ReapDataDir(w.cfg.DataRoot) {
			if r.Outcome != procreap.ReapTerminated && r.Outcome != procreap.ReapAlreadyGone {
				t.Errorf("harness host %s (pid %d) %s: %v", r.ID, r.PID, r.Outcome, r.Err)
			}
		}
		_ = os.RemoveAll(root)
	})
	return w
}

func (w *world) start(id string, argv ...string) *harnesshost.Host {
	w.t.Helper()
	host, _, err := w.hosts.Start(context.Background(), harnesshost.Agent{
		ID:   id,
		Argv: argv,
		Env:  []string{"PATH=" + w.bin + ":" + os.Getenv("PATH")},
		Cwd:  w.cfg.DataRoot,
	})
	if err != nil {
		w.t.Fatalf("start %s: %v", id, err)
	}
	return host
}

func (w *world) fifo(name string) string {
	w.t.Helper()
	path := filepath.Join(w.cfg.DataRoot, name)
	if err := os.MkdirAll(w.cfg.DataRoot, 0o700); err != nil {
		w.t.Fatal(err)
	}
	if err := syscall.Mkfifo(path, 0o600); err != nil {
		w.t.Fatal(err)
	}
	return path
}

type held struct {
	pid  int
	rest *bufio.Reader
	file *os.File
}

func openHeld(t *testing.T, fifo string) held {
	t.Helper()
	f, err := os.Open(fifo)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { f.Close() })
	r := bufio.NewReader(f)
	line, err := r.ReadString('\n')
	if err != nil {
		t.Fatalf("read the pid of the command holding %s: %v", fifo, err)
	}
	pid, err := strconv.Atoi(strings.TrimSpace(line))
	if err != nil {
		t.Fatal(err)
	}
	return held{pid: pid, rest: r, file: f}
}

func (h held) awaitGone(t *testing.T) {
	t.Helper()
	if _, err := io.ReadAll(h.rest); err != nil {
		t.Fatal(err)
	}
}

type journalLine struct {
	kind, seq, text string
	at              int64
}

func readJournal(t *testing.T, host *harnesshost.Host, agent string) []journalLine {
	t.Helper()
	data, err := os.ReadFile(harnesshost.JournalPath(host.AgentDir(agent)))
	if err != nil {
		t.Fatal(err)
	}
	var lines []journalLine
	for _, raw := range strings.Split(strings.TrimSuffix(string(data), "\n"), "\n") {
		kind, rest, _ := strings.Cut(raw, " ")
		at, rest, _ := strings.Cut(rest, " ")
		l := journalLine{kind: kind, text: rest}
		l.at, _ = strconv.ParseInt(at, 10, 64)
		if kind == ">" {
			l.seq, l.text, _ = strings.Cut(rest, " ")
		}
		lines = append(lines, l)
	}
	return lines
}

func awaitJournal(t *testing.T, host *harnesshost.Host, agent string, done func([]journalLine) bool) []journalLine {
	t.Helper()
	watch, err := host.Watch(context.Background(), agent)
	if err != nil {
		t.Fatal(err)
	}
	defer watch.Close()
	for {
		if lines := readJournal(t, host, agent); done(lines) {
			return lines
		}
		select {
		case <-watch.Wake:
		case <-watch.Lost:
			t.Fatal("the watch on the harness host was lost")
		}
	}
}

func has(kind, text string) func([]journalLine) bool {
	return func(lines []journalLine) bool {
		for _, l := range lines {
			if l.kind == kind && strings.HasPrefix(l.text, text) {
				return true
			}
		}
		return false
	}
}

func only(lines []journalLine, kind string) []string {
	var out []string
	for _, l := range lines {
		if l.kind == kind {
			out = append(out, strings.TrimSpace(l.seq+" "+l.text))
		}
	}
	return out
}

func write(t *testing.T, host *harnesshost.Host, agent string, seq int64, line string) bool {
	t.Helper()
	passed, err := host.Write(context.Background(), agent, seq, line)
	if err != nil {
		t.Fatalf("write %d: %v", seq, err)
	}
	return passed
}

func TestTheHostPassesEachNumberedLineOnceAndJournalsBothWays(t *testing.T) {
	w := newWorld(t)
	host := w.start("echo", "cat")

	if !write(t, host, "echo", 1, "first") {
		t.Fatal("line 1 was not passed")
	}
	if write(t, host, "echo", 1, "first") {
		t.Fatal("line 1 was passed twice")
	}
	if !write(t, host, "echo", 2, "second") {
		t.Fatal("line 2 was not passed")
	}
	lines := awaitJournal(t, host, "echo", has("<", "second"))

	if lines[0].kind != "s" {
		t.Fatalf("journal starts with %q, want the start line", lines[0].kind)
	}
	if got, want := only(lines, ">"), []string{"1 first", "2 second"}; !slices.Equal(got, want) {
		t.Fatalf("lines to the agent %q, want %q", got, want)
	}
	if got, want := only(lines, "<"), []string{"first", "second"}; !slices.Equal(got, want) {
		t.Fatalf("lines from the agent %q, want %q", got, want)
	}
	again, _, err := w.hosts.Start(context.Background(), harnesshost.Agent{ID: "echo", Argv: []string{"cat"}, Cwd: w.cfg.DataRoot})
	if err != nil || again != host {
		t.Fatalf("starting a running agent again: host %v, err %v; want the same host", again, err)
	}
}

func TestAnAgentThatFailedToStartCanStartAgain(t *testing.T) {
	w := newWorld(t)
	agent := harnesshost.Agent{ID: "retry", Argv: []string{filepath.Join(w.bin, "missing")}, Cwd: w.cfg.DataRoot}
	if _, _, err := w.hosts.Start(context.Background(), agent); err == nil {
		t.Fatal("a command that does not exist started")
	}
	host := w.start("retry", "cat")
	write(t, host, "retry", 1, "again")
	awaitJournal(t, host, "retry", has("<", "again"))
}

func TestAnAgentOutlivesTheDaemonThatStartedIt(t *testing.T) {
	w := newWorld(t)
	host := w.start("echo", "cat")
	write(t, host, "echo", 1, "before")
	awaitJournal(t, host, "echo", has("<", "before"))
	w.hosts.Close()

	restarted := harnesshost.New(w.cfg)
	defer restarted.Close()
	found, err := restarted.Find(host.Incarnation())
	if err != nil {
		t.Fatal(err)
	}
	if write(t, found, "echo", 1, "before") {
		t.Fatal("the restarted daemon's resend of line 1 reached the agent")
	}
	write(t, found, "echo", 2, "after")
	lines := awaitJournal(t, found, "echo", has("<", "after"))
	if got, want := only(lines, "<"), []string{"before", "after"}; !slices.Equal(got, want) {
		t.Fatalf("lines from the agent %q, want %q", got, want)
	}
}

func TestStopEndsTheAgentAndEveryCommandItStarted(t *testing.T) {
	w := newWorld(t)
	inSession, detached := w.fifo("in-session"), w.fifo("detached")
	host := w.start("busy", "fake-acp-agent", "--session-child", inSession, "--detached-child", detached)
	children := []held{openHeld(t, inSession), openHeld(t, detached)}

	if err := host.Stop(context.Background(), "busy"); err != nil {
		t.Fatal(err)
	}
	for _, child := range children {
		child.awaitGone(t)
	}
	awaitJournal(t, host, "busy", has("x", ""))
	if _, err := harnesshost.ReadExit(host.AgentDir("busy")); err != nil {
		t.Fatalf("exit file: %v", err)
	}
	if _, err := host.Write(context.Background(), "busy", 1, "late"); !errors.Is(err, harnesshost.ErrAgentNotFound) {
		t.Fatalf("write to an ended agent: %v, want ErrAgentNotFound", err)
	}
}

func TestStopEndsAnAgentThatStopsReadingWhileALineIsBeingWritten(t *testing.T) {
	w := newWorld(t)
	host := w.start("deaf", "sh", "-c", "dd bs=1 count=1 >/dev/null 2>&1 && echo stuck && exec sleep 3600")
	pipeBuffer := 1 << 20 // past Linux's 64 KiB and macOS's 16-64 KiB pipe buffers
	written := make(chan error, 1)
	go func() {
		_, err := host.Write(context.Background(), "deaf", 1, strings.Repeat("x", pipeBuffer))
		written <- err
	}()
	awaitJournal(t, host, "deaf", has("<", "stuck"))

	if err := host.Stop(context.Background(), "deaf"); err != nil {
		t.Fatalf("stop while a write blocks: %v", err)
	}
	lines := awaitJournal(t, host, "deaf", has("x", ""))
	if err := <-written; !errors.Is(err, harnesshost.ErrAgentStopping) {
		t.Fatalf("write to a stopped deaf agent: %v, want ErrAgentStopping", err)
	}
	if got := only(lines, ">"); len(got) != 0 {
		t.Fatalf("journal recorded an unfinished write: %q", got)
	}
}

func TestAnAgentThatExitsLeavesNoCommandInItsSessionAndRecordsWhy(t *testing.T) {
	w := newWorld(t)
	inSession := w.fifo("in-session")
	host := w.start("quits", "fake-acp-agent", "--session-child", inSession, "--exit", "3")
	child := openHeld(t, inSession)

	child.awaitGone(t)
	lines := awaitJournal(t, host, "quits", has("x", ""))
	if last := lines[len(lines)-1]; last.kind != "x" || last.text != "3" {
		t.Fatalf("last journal line %+v, want the exit with code 3", last)
	}
	exit, err := harnesshost.ReadExit(host.AgentDir("quits"))
	if err != nil || exit.Code != 3 {
		t.Fatalf("exit file %+v, %v; want code 3", exit, err)
	}
}

func TestReapEndsEveryHostAndItsAgents(t *testing.T) {
	w := newWorld(t)
	inSession := w.fifo("in-session")
	host := w.start("busy", "fake-acp-agent", "--session-child", inSession)
	child := openHeld(t, inSession)

	results := harnesshost.ReapDataDir(w.cfg.DataRoot)
	if len(results) != 1 || results[0].Outcome != procreap.ReapTerminated || results[0].PID != host.PID() {
		t.Fatalf("reap %+v, want the host terminated", results)
	}
	child.awaitGone(t)
	if pids, err := harnesshost.RunningHostPIDs(w.cfg.DataRoot); err != nil || len(pids) != 0 {
		t.Fatalf("hosts still running after reap: %v, %v", pids, err)
	}
	if _, err := host.Write(context.Background(), "busy", 1, "late"); !errors.Is(err, harnesshost.ErrGone) {
		t.Fatalf("write to a reaped host: %v, want ErrGone", err)
	}
	found, err := harnesshost.New(w.cfg).Find(host.Incarnation())
	if err != nil {
		t.Fatalf("find a reaped host: %v, want it found gone", err)
	}
	if _, err := found.Watch(context.Background(), "busy"); !errors.Is(err, harnesshost.ErrGone) {
		t.Fatalf("watch on a reaped host found again: %v, want ErrGone", err)
	}
	if _, err := os.Stat(harnesshost.JournalPath(found.AgentDir("busy"))); err != nil {
		t.Fatalf("the journal a reaped host left: %v", err)
	}
}

const stubbornCommand = `trap 'echo term; printf unfinished' TERM
sh -c 'trap "echo term" TERM; echo $$; while :; do sleep 1 & wait $!; done' >"$1" &
echo ready
cat >/dev/null
echo stdin-end
while :; do sleep 1 & wait $!; done`

func TestFinishEndsStdinThenTermsThenKillsTheAgentAndOnlyThenItsSession(t *testing.T) {
	w := newWorld(t)
	session := w.fifo("session")
	host := w.start("stubborn", "sh", "-c", stubbornCommand, "stubborn", session)
	child := openHeld(t, session)
	awaitJournal(t, host, "stubborn", has("<", "ready"))

	f := harnesshost.Finish{Grace: 300 * time.Millisecond, Kill: 300 * time.Millisecond}
	asked := time.Now().UnixMilli()
	if err := host.Finish(context.Background(), "stubborn", f); err != nil {
		t.Fatal(err)
	}
	if _, err := host.Write(context.Background(), "stubborn", 1, "late"); !errors.Is(err, harnesshost.ErrAgentStopping) && !errors.Is(err, harnesshost.ErrAgentNotFound) {
		t.Fatalf("write after finish: %v, want the agent stopping or gone", err)
	}
	lines := awaitJournal(t, host, "stubborn", has("x", ""))
	heard, err := io.ReadAll(child.rest)
	if err != nil {
		t.Fatal(err)
	}
	if len(heard) != 0 {
		t.Fatalf("the agent's session child heard %q, want no signal before the agent exited", heard)
	}

	if !has("<", "stdin-end")(lines) {
		t.Fatal("the agent never saw its stdin end")
	}
	var said []string
	at := map[string]int64{}
	for _, l := range lines[1:] {
		if l.text != "stdin-end" {
			said = append(said, l.kind+" "+l.text)
			at[l.kind+" "+l.text] = l.at
		}
	}
	if want := []string{"< ready", "< term", "u unfinished", "x 137"}; !slices.Equal(said, want) {
		t.Fatalf("journal %q, want %q", said, want)
	}
	if term := at["< term"] - asked; term < f.Grace.Milliseconds() {
		t.Fatalf("SIGTERM came %d ms after stdin end, before the %s grace", term, f.Grace)
	}
	if kill := at["x 137"] - asked; kill < (f.Grace + f.Kill).Milliseconds() {
		t.Fatalf("SIGKILL came %d ms after stdin end, before the grace and kill delay (%s)", kill, f.Grace+f.Kill)
	}
	if exit, err := harnesshost.ReadExit(host.AgentDir("stubborn")); err != nil || exit.Code != 137 {
		t.Fatalf("exit file %+v, %v; want code 137 from SIGKILL", exit, err)
	}
}
