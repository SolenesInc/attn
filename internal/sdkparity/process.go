package sdkparity

import (
	"cmp"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"golang.org/x/sys/unix"
)

// Starter starts a CLI process the way the SDK's spawnClaudeCodeProcess does: argv[0] is the executable.
type Starter interface {
	Start(argv, env []string, dir string) (Process, error)
}

// Process is a started CLI: its pipes, a way to signal it and its end.
type Process interface {
	Stdin() io.WriteCloser
	Stdout() io.ReadCloser
	Stderr() io.ReadCloser
	Signal(sig syscall.Signal) error
	Wait() ProcessExit
}

// ProcessExit is how a process ended: a code, or the signal that ended it.
type ProcessExit struct {
	Code   *int
	Signal string
}

func SignalName(sig syscall.Signal) string {
	switch sig {
	case syscall.SIGTERM:
		return "SIGTERM"
	case syscall.SIGINT:
		return "SIGINT"
	case syscall.SIGHUP:
		return "SIGHUP"
	case syscall.SIGKILL:
		return "SIGKILL"
	}
	return sig.String()
}

// FrameKind is a stream-json line's type, with the subtype of a control request or response, or of any other frame
// that has one: control_request/initialize, control_response/success, system/init, result/success, user.
func FrameKind(line json.RawMessage) string {
	var frame struct {
		Type     string                   `json:"type"`
		Subtype  string                   `json:"subtype"`
		Request  struct{ Subtype string } `json:"request"`
		Response struct{ Subtype string } `json:"response"`
	}
	if json.Unmarshal(line, &frame) != nil {
		return "<not a frame>"
	}
	subtype := frame.Subtype
	switch frame.Type {
	case "control_request":
		subtype = frame.Request.Subtype
	case "control_response":
		subtype = frame.Response.Subtype
	}
	if subtype == "" {
		return frame.Type
	}
	return frame.Type + "/" + subtype
}

// EnvDelta is env against base: +K=V for a new variable, ~K=V for a changed one, -K for one env leaves out.
func EnvDelta(base, env []string) []string {
	baseVars := envMap(base)
	vars := envMap(env)
	var delta []string
	for k, v := range vars {
		old, ok := baseVars[k]
		switch {
		case !ok:
			delta = append(delta, "+"+k+"="+v)
		case old != v:
			delta = append(delta, "~"+k+"="+v)
		}
	}
	for k := range baseVars {
		if _, ok := vars[k]; !ok {
			delta = append(delta, "-"+k)
		}
	}
	slices.Sort(delta)
	return delta
}

func envMap(env []string) map[string]string {
	vars := map[string]string{}
	for _, e := range env {
		k, v, _ := strings.Cut(e, "=")
		vars[k] = v
	}
	return vars
}

// ProcessSpawn is how one CLI process was started, as its process log keeps it.
type ProcessSpawn struct {
	Argv    []string `json:"argv"`
	Env     []string `json:"env"`
	Cwd     string   `json:"cwd"`
	StartUS int64    `json:"start_unix_micro"`
	PGID    int      `json:"pgid,omitempty"`
}

// ProcessLog is one CLI process's record in a run's process folder: <out>/<n>/spawn.json and wire.jsonl, with
// <out>/<n>.lock held until every writer is gone, so the orchestrator reads the folder only once the process and
// its exit observer have ended. The tap writes one for the real CLI; the stand-ins write their own.
type ProcessLog struct {
	Index         int
	Dir           string
	Lock          *os.File
	start         time.Time
	mu            sync.Mutex
	wire          *os.File
	stdinRecorded chan struct{}
}

func ClaimProcessLog(out string, start time.Time) (*ProcessLog, error) {
	for n := 0; ; n++ {
		dir := filepath.Join(out, strconv.Itoa(n))
		lock, err := os.OpenFile(dir+".lock", os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0o644)
		if errors.Is(err, os.ErrExist) {
			continue
		}
		if err != nil {
			return nil, err
		}
		if err := syscall.Flock(int(lock.Fd()), syscall.LOCK_EX); err != nil {
			lock.Close()
			return nil, err
		}
		if err := os.Mkdir(dir, 0o755); err != nil {
			lock.Close()
			return nil, err
		}
		wire, err := os.Create(filepath.Join(dir, "wire.jsonl"))
		if err != nil {
			lock.Close()
			return nil, err
		}
		return &ProcessLog{Index: n, Dir: dir, Lock: lock, start: start, wire: wire, stdinRecorded: make(chan struct{})}, nil
	}
}

func (l *ProcessLog) Spawned(s ProcessSpawn) error {
	s.StartUS = l.start.UnixMicro()
	encoded, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(l.Dir, "spawn.json"), append(encoded, '\n'), 0o644)
}

// Record appends e to wire.jsonl with its time since the process started.
func (l *ProcessLog) Record(e WireEvent) {
	l.mu.Lock()
	defer l.mu.Unlock()
	e.T = SinceStart(l.start, time.Now())
	encoded, _ := json.Marshal(e)
	_, _ = l.wire.Write(append(encoded, '\n'))
	if e.Dir == DirStdinEnd {
		select {
		case <-l.stdinRecorded:
		default:
			close(l.stdinRecorded)
		}
	}
}

// RecordSignal records a signal the process received, after stdin's end when its writer had ended stdin first. The
// stdin reader and the signal handler run apart, and the SDK signals as little as 0.32 ms after it ends stdin
// (docs/internal/sdk-contract/lifecycle.md), so on a loaded machine the handler can get there first.
func (l *ProcessLog) RecordSignal(stdin *os.File, sig syscall.Signal) {
	if writerEnded(stdin) {
		<-l.stdinRecorded
	}
	l.Record(WireEvent{Dir: DirSignal, Signal: SignalName(sig)})
}

func writerEnded(f *os.File) bool {
	conn, err := f.SyscallConn()
	if err != nil {
		return false
	}
	var ended bool
	_ = conn.Control(func(fd uintptr) {
		fds := []unix.PollFd{{Fd: int32(fd), Events: unix.POLLIN | peerShutdown}}
		n, err := unix.Poll(fds, 0)
		ended = err == nil && n > 0 && fds[0].Revents&(unix.POLLHUP|peerShutdown) != 0
	})
	return ended
}

func (l *ProcessLog) StartUS() int64 {
	return l.start.UnixMicro()
}

func (l *ProcessLog) Close() error {
	return errors.Join(l.wire.Close(), l.Lock.Close())
}

// SinceStart is a wire event's time: milliseconds since its process started, to the microsecond.
func SinceStart(start, now time.Time) float64 {
	return float64(now.Sub(start).Microseconds()) / 1000
}

// LineEvent is a stdin or stdout line as a wire event: the JSON line, or the raw text of a line that is not JSON.
func LineEvent(dir string, text []byte) WireEvent {
	e := WireEvent{Dir: dir}
	if json.Valid(text) {
		e.Line = append(json.RawMessage(nil), text...)
	} else {
		raw := string(text)
		e.Raw = &raw
	}
	return e
}

// StderrEvent is a line the CLI wrote to stderr, kept as raw text.
func StderrEvent(text []byte) WireEvent {
	raw := string(text)
	return WireEvent{Dir: DirStderr, Raw: &raw}
}

// MergeWire orders every process's events by when they happened, keeping each process's own order.
func MergeWire(spawns []ProcessSpawn, wires [][]WireEvent) []WireEvent {
	type timed struct {
		at    int64
		event WireEvent
	}
	var events []timed
	for proc, wire := range wires {
		for _, e := range wire {
			e.Proc = proc
			events = append(events, timed{at: spawns[proc].StartUS + int64(e.T*1000), event: e})
		}
	}
	slices.SortStableFunc(events, func(a, b timed) int { return cmp.Compare(a.at, b.at) })
	var out []WireEvent
	for _, e := range events {
		out = append(out, e.event)
	}
	return out
}

// AwaitProcessLogs waits until every process that claimed a log under out, and its exit observer, is gone, so the
// logs hold each process's end however soon the caller stopped waiting for the process itself.
func AwaitProcessLogs(out string) error {
	locks, err := filepath.Glob(filepath.Join(out, "*.lock"))
	if err != nil {
		return err
	}
	for _, path := range locks {
		lock, err := os.Open(path)
		if err != nil {
			return err
		}
		err = syscall.Flock(int(lock.Fd()), syscall.LOCK_EX)
		lock.Close()
		if err != nil {
			return err
		}
	}
	return nil
}

// ReadProcessLogs reads every process log under out, in the order the processes claimed them.
func ReadProcessLogs(out string) ([]ProcessSpawn, [][]WireEvent, error) {
	entries, err := os.ReadDir(out)
	if err != nil {
		return nil, nil, err
	}
	var indexes []int
	for _, e := range entries {
		if n, err := strconv.Atoi(e.Name()); err == nil && e.IsDir() {
			indexes = append(indexes, n)
		}
	}
	slices.Sort(indexes)
	var spawns []ProcessSpawn
	var wires [][]WireEvent
	for _, n := range indexes {
		dir := filepath.Join(out, strconv.Itoa(n))
		var s ProcessSpawn
		if err := readJSONFile(os.DirFS(dir), "spawn.json", &s); err != nil {
			return nil, nil, err
		}
		lines, err := readJSONL(os.DirFS(dir), "wire.jsonl")
		if err != nil {
			return nil, nil, err
		}
		var events []WireEvent
		for _, line := range lines {
			var e WireEvent
			if err := json.Unmarshal(line, &e); err != nil {
				return nil, nil, err
			}
			events = append(events, e)
		}
		spawns = append(spawns, s)
		wires = append(wires, events)
	}
	return spawns, wires, nil
}
