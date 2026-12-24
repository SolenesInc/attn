package ptybackend

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"runtime"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/buildinfo"
	"github.com/victorarias/attn/internal/fakeagent"
	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptyhost"
	"github.com/victorarias/attn/internal/ptyworker"
)

// rustDriverEnv names a build of rust/attn-terminals' backend_driver example. With it, the tests that ask newTestBackend run
// on the Rust backend.
const rustDriverEnv = "ATTN_TERMINALS_DRIVER"

type testBackend interface {
	RecoverableRuntime
	RuntimeLifecycleProvider
	LifecycleHooks
	TitleHooks
	WorkerProcessProvider
	ShellProcessProvider
	ScreenSnapshotProvider
	KittyImageProvider
	TerminalBuildProvider
	WorkerUpgrader
	TerminalTextProvider
	Probe(context.Context) error
	ValidateSharedCandidate(ctx context.Context, explicit bool) error
	SharedArtifactReady() bool
	LaunchArtifact(context.Context) (ptyhost.Artifact, error)
}

func newTestBackend(t *testing.T, cfg WorkerBackendConfig) (testBackend, error) {
	t.Helper()
	if driver := os.Getenv(rustDriverEnv); driver != "" {
		return newRustBackend(t, driver, cfg)
	}
	return NewSharedHost(cfg)
}

type rustBackend struct {
	t        *testing.T
	cfg      WorkerBackendConfig
	mu       sync.Mutex
	to       io.WriteCloser
	last     uint64
	waiting  map[uint64]chan rustAnswer
	streams  map[uint64]*rustStream
	onExit   func(ExitInfo)
	onState  func(harness.TerminalID, pty.Observation)
	onTitle  func(harness.TerminalID, string)
	closed   chan struct{}
	stopOnce sync.Once
}

type rustAnswer struct {
	Value json.RawMessage
	Error string
	Kinds []string
}

type rustLine struct {
	Call   *uint64
	Value  json.RawMessage
	Error  string
	Kinds  []string
	Stream uint64
	Event  *OutputEvent
	Ended  bool
	Hook   string
	Ask    uint64
	With   json.RawMessage
	Log    string
}

type rustStream struct {
	backend *rustBackend
	number  uint64
	events  chan OutputEvent
	closed  chan struct{}
	once    sync.Once
}

func (s *rustStream) Events() <-chan OutputEvent { return s.events }

func (s *rustStream) Close() error {
	s.once.Do(func() { close(s.closed) })
	return s.backend.do(context.Background(), "close_stream", "", map[string]any{"stream": s.number}, nil)
}

func newRustBackend(t *testing.T, driver string, cfg WorkerBackendConfig) (testBackend, error) {
	t.Helper()
	if cfg.sharedHostIdleTimeout != 0 {
		t.Skip("only the Go backend takes an idle time for its host")
	}
	cmd := exec.Command(rustDriverOfThisBuild(t, driver))
	to, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	from, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	b := &rustBackend{t: t, cfg: cfg, to: to, closed: make(chan struct{}), waiting: map[uint64]chan rustAnswer{}, streams: map[uint64]*rustStream{}}
	started := b.expect(0)
	read := make(chan struct{})
	go func() {
		defer close(read)
		b.read(from)
	}()
	t.Cleanup(func() {
		b.stop()
		<-read
		if err := cmd.Wait(); err != nil {
			t.Errorf("the Rust backend's driver: %v", err)
		}
	})
	b.write(map[string]any{"data_root": cfg.DataRoot, "daemon": cfg.DaemonInstanceID, "binary": cfg.BinaryPath})
	if answer := <-started; answer.Error != "" {
		return nil, errors.New(answer.Error)
	}
	return b, nil
}

// rustDriverOfThisBuild is the driver as the program of attn's build that buildinfo names, which the tests change.
func rustDriverOfThisBuild(t *testing.T, driver string) string {
	t.Helper()
	raw, err := os.ReadFile(driver)
	if err != nil {
		t.Fatal(err)
	}
	patched, err := buildinfo.Patch(raw, buildinfo.Override{SnapshotFormat: buildinfo.SnapshotFormat})
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(t.TempDir(), "attnd")
	if err := fakeagent.WriteExecutable(path, patched, 0o755); err != nil {
		t.Fatal(err)
	}
	if runtime.GOOS == "darwin" {
		if output, err := exec.Command("/usr/bin/codesign", "--force", "--sign", "-", path).CombinedOutput(); err != nil {
			t.Fatalf("sign the Rust backend's driver: %v\n%s", err, output)
		}
	}
	return path
}

func (b *rustBackend) stop() {
	b.stopOnce.Do(func() {
		b.mu.Lock()
		defer b.mu.Unlock()
		_ = b.to.Close()
	})
}

func (b *rustBackend) expect(call uint64) chan rustAnswer {
	answer := make(chan rustAnswer, 1)
	b.mu.Lock()
	defer b.mu.Unlock()
	b.waiting[call] = answer
	return answer
}

func (b *rustBackend) write(line any) {
	data, err := json.Marshal(line)
	if err != nil {
		panic(err)
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	_, _ = b.to.Write(append(data, '\n'))
}

func (b *rustBackend) read(from io.Reader) {
	lines := bufio.NewReader(from)
	for {
		data, err := lines.ReadBytes('\n')
		if err != nil {
			break
		}
		var line rustLine
		if err := json.Unmarshal(data, &line); err != nil {
			b.t.Errorf("the Rust backend's driver wrote %q: %v", data, err)
			break
		}
		b.take(line)
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	close(b.closed)
	for call, answer := range b.waiting {
		answer <- rustAnswer{Error: "the Rust backend's driver has stopped"}
		delete(b.waiting, call)
	}
	for _, stream := range b.streams {
		stream.once.Do(func() { close(stream.closed) })
	}
}

func (b *rustBackend) take(line rustLine) {
	switch {
	case line.Log != "":
		if b.cfg.Logf != nil {
			b.cfg.Logf("%s", line.Log)
		}
	case line.Hook != "":
		go b.answerHook(line)
	case line.Stream != 0:
		b.stream(line.Stream).take(line)
	case line.Call != nil:
		b.mu.Lock()
		answer := b.waiting[*line.Call]
		delete(b.waiting, *line.Call)
		b.mu.Unlock()
		if answer != nil {
			answer <- rustAnswer{Value: line.Value, Error: line.Error, Kinds: line.Kinds}
		}
	}
}

// stream is there before the answer to its attach, whose events can come first.
func (b *rustBackend) stream(number uint64) *rustStream {
	b.mu.Lock()
	defer b.mu.Unlock()
	stream := b.streams[number]
	if stream == nil {
		stream = &rustStream{backend: b, number: number, events: make(chan OutputEvent, 1<<16), closed: make(chan struct{})}
		b.streams[number] = stream
	}
	return stream
}

func (s *rustStream) take(line rustLine) {
	if line.Ended {
		close(s.events)
		return
	}
	select {
	case s.events <- *line.Event:
	case <-s.closed:
	}
}

func (b *rustBackend) answerHook(line rustLine) {
	refused := ""
	b.mu.Lock()
	onExit, onState, onTitle := b.onExit, b.onState, b.onTitle
	b.mu.Unlock()
	var told struct {
		ID          harness.TerminalID
		Observation pty.Observation
		Title       string
	}
	switch line.Hook {
	case "exit":
		var info ExitInfo
		b.decode(line.With, &info)
		if onExit != nil {
			onExit(info)
		}
	case "state":
		b.decode(line.With, &told)
		if onState != nil {
			onState(told.ID, told.Observation)
		}
	case "title":
		b.decode(line.With, &told)
		if onTitle != nil {
			onTitle(told.ID, told.Title)
		}
	case "rejected":
		var rejection SharedArtifactRejection
		b.decode(line.With, &rejection)
		if b.cfg.OnSharedArtifactRejected != nil {
			if err := b.cfg.OnSharedArtifactRejected(rejection); err != nil {
				refused = err.Error()
			}
		}
	}
	b.write(map[string]any{"answer": line.Ask, "error": refused})
}

func (b *rustBackend) decode(data json.RawMessage, into any) {
	if err := json.Unmarshal(data, into); err != nil {
		panic(fmt.Sprintf("the Rust backend's driver answered %s: %v", data, err))
	}
}

func (b *rustBackend) do(ctx context.Context, what string, id harness.TerminalID, with, into any) error {
	_, err := b.numbered(ctx, what, id, with, into)
	return err
}

func (b *rustBackend) numbered(ctx context.Context, what string, id harness.TerminalID, with, into any) (uint64, error) {
	b.mu.Lock()
	b.last++
	number := b.last
	b.mu.Unlock()
	answered := b.expect(number)
	if with == nil {
		with = struct{}{}
	}
	call := map[string]any{"call": number, "do": what, "id": id, "with": with}
	if deadline, limited := ctx.Deadline(); limited {
		call["limit_ms"] = max(0, time.Until(deadline).Milliseconds())
	}
	select {
	case <-b.closed:
		return number, errors.New("the Rust backend's driver has stopped")
	default:
	}
	b.write(call)
	defer context.AfterFunc(ctx, func() {
		if errors.Is(ctx.Err(), context.Canceled) {
			b.write(map[string]any{"cancel": number})
		}
	})()
	answer := <-answered
	if answer.Error != "" {
		return number, rustError(answer)
	}
	if into != nil {
		b.decode(answer.Value, into)
	}
	return number, nil
}

func rustError(answer rustAnswer) error {
	is := map[string][]error{
		"session_not_found": {pty.ErrSessionNotFound},
		"image_not_found":   {pty.ErrKittyImageNotFound},
		"input_queue_full":  {pty.ErrInputQueueFull},
		"canceled":          {context.Canceled},
		"timed_out":         {context.DeadlineExceeded, os.ErrDeadlineExceeded},
	}
	err := &rustBackendError{text: answer.Error}
	for _, kind := range answer.Kinds {
		err.is = append(err.is, is[kind]...)
	}
	return err
}

type rustBackendError struct {
	text string
	is   []error
}

func (e *rustBackendError) Error() string   { return e.text }
func (e *rustBackendError) Unwrap() []error { return e.is }

func (b *rustBackend) Spawn(ctx context.Context, opts SpawnOptions) error {
	type carried struct {
		LifecycleID  string            `json:"lifecycle_id"`
		CWD          string            `json:"cwd"`
		Agent        string            `json:"agent"`
		AgentArgv    []string          `json:"agent_argv"`
		AgentEnv     []string          `json:"agent_env"`
		TitleSignals harness.TitleKind `json:"title_signals"`
		Cols         uint16            `json:"cols"`
		Rows         uint16            `json:"rows"`
	}
	with := carried{opts.LifecycleID, opts.CWD, opts.Agent, opts.AgentArgv, opts.AgentEnv, opts.TitleSignals, opts.Cols, opts.Rows}
	left := opts
	left.ID, left.LifecycleID, left.CWD, left.Agent, left.AgentArgv, left.AgentEnv, left.TitleSignals, left.Cols, left.Rows = "", "", "", "", nil, nil, "", 0, 0
	if !reflect.DeepEqual(left, SpawnOptions{}) {
		b.t.Errorf("the Rust backend's driver does not carry these spawn options: %+v", left)
	}
	return b.do(ctx, "spawn", opts.ID, with, nil)
}

func (b *rustBackend) Attach(ctx context.Context, id harness.TerminalID, subscriberID string, opts ...AttachOptions) (AttachInfo, Stream, error) {
	omit := len(opts) > 0 && opts[0].OmitReplay
	var info AttachInfo
	number, err := b.numbered(ctx, "attach", id, map[string]any{"subscriber": subscriberID, "omit_replay": omit}, &info)
	if err != nil {
		return AttachInfo{}, nil, err
	}
	return info, b.stream(number), nil
}

func (b *rustBackend) Input(ctx context.Context, id harness.TerminalID, data []byte) error {
	return b.do(ctx, "input", id, map[string]any{"data": data}, nil)
}

func (b *rustBackend) PlaceInput(ctx context.Context, id harness.TerminalID, data []byte, _ time.Duration) error {
	return errors.New("the Rust backend's driver does not carry PlaceInput")
}

func (b *rustBackend) Resize(ctx context.Context, id harness.TerminalID, cols, rows, xpixel, ypixel uint16) (result ResizeResult, err error) {
	err = b.do(ctx, "resize", id, ptyworker.ResizeParams{Cols: cols, Rows: rows, XPixel: xpixel, YPixel: ypixel}, &result)
	return result, err
}

func (b *rustBackend) SetTheme(ctx context.Context, id harness.TerminalID, theme pty.TerminalTheme) error {
	return errors.New("the Rust backend's driver does not carry SetTheme")
}

func (b *rustBackend) Kill(ctx context.Context, id harness.TerminalID, sig syscall.Signal) error {
	return b.do(ctx, "kill", id, map[string]any{"signal": int(sig)}, nil)
}

func (b *rustBackend) Remove(ctx context.Context, id harness.TerminalID) error {
	return b.do(ctx, "remove", id, nil, nil)
}

func (b *rustBackend) RemoveRuntime(ctx context.Context, id harness.TerminalID, lifecycleID string) error {
	return b.do(ctx, "remove_runtime", id, map[string]any{"lifecycle": lifecycleID}, nil)
}

func (b *rustBackend) TerminalIDs(ctx context.Context) (ids []harness.TerminalID) {
	b.must(b.do(ctx, "terminal_ids", "", nil, &ids))
	return ids
}

func (b *rustBackend) must(err error) {
	if err != nil {
		b.t.Errorf("the Rust backend: %v", err)
	}
}

func (b *rustBackend) Recover(ctx context.Context) (RecoveryReport, error) {
	var answer struct {
		RecoveryReport
		Error string
	}
	if err := b.do(ctx, "recover", "", nil, &answer); err != nil {
		return RecoveryReport{}, err
	}
	if answer.Error != "" {
		return answer.RecoveryReport, errors.New(answer.Error)
	}
	return answer.RecoveryReport, nil
}

func (b *rustBackend) Shutdown(ctx context.Context) error {
	select {
	case <-b.closed:
		return nil
	default:
		return b.do(ctx, "shutdown", "", nil, nil)
	}
}

func (b *rustBackend) RuntimeLifecycle(id harness.TerminalID) (string, bool) {
	var run *string
	b.must(b.do(context.Background(), "runtime_lifecycle", id, nil, &run))
	if run == nil {
		return "", false
	}
	return *run, true
}

func (b *rustBackend) SetExitHandler(handler func(ExitInfo)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onExit = handler
}

func (b *rustBackend) SetStateHandler(handler func(harness.TerminalID, pty.Observation)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onState = handler
}

func (b *rustBackend) SetTitleHandler(handler func(harness.TerminalID, string)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onTitle = handler
}

func (b *rustBackend) SessionInfo(ctx context.Context, id harness.TerminalID) (info SessionInfo, err error) {
	err = b.do(ctx, "session_info", id, nil, &info)
	return info, err
}

func (b *rustBackend) SessionLikelyAlive(ctx context.Context, id harness.TerminalID) (alive bool, err error) {
	err = b.do(ctx, "session_likely_alive", id, nil, &alive)
	return alive, err
}

func (b *rustBackend) SessionTerminalBuild(id harness.TerminalID) (string, bool) {
	var format *string
	b.must(b.do(context.Background(), "session_terminal_build", id, nil, &format))
	if format == nil {
		return "", false
	}
	return *format, true
}

func (b *rustBackend) WorkerPIDs(ctx context.Context) (pids map[string]int) {
	b.must(b.do(ctx, "worker_pids", "", nil, &pids))
	return pids
}

func (b *rustBackend) ShellPIDs(ctx context.Context) (pids map[string]int) {
	b.must(b.do(ctx, "shell_pids", "", nil, &pids))
	return pids
}

func (b *rustBackend) ScreenSnapshot(ctx context.Context, id harness.TerminalID) (info pty.ScreenSnapshotInfo, err error) {
	err = b.do(ctx, "screen_snapshot", id, nil, &info)
	return info, err
}

func (b *rustBackend) KittyImage(ctx context.Context, id harness.TerminalID, imageID uint32) (image pty.KittyImage, err error) {
	err = b.do(ctx, "kitty_image", id, map[string]any{"image": imageID}, &image)
	return image, err
}

func (b *rustBackend) UpgradeWorker(ctx context.Context, id harness.TerminalID) error {
	return b.do(ctx, "upgrade_worker", id, nil, nil)
}

func (b *rustBackend) ReadText(ctx context.Context, id harness.TerminalID, mode string, lines int) (text pty.ReadTextInfo, err error) {
	err = b.do(ctx, "read_text", id, map[string]any{"mode": mode, "lines": lines}, &text)
	return text, err
}

func (b *rustBackend) WaitBlock(ctx context.Context, id harness.TerminalID, params pty.WaitBlockParams) (result pty.WaitBlockResult, err error) {
	err = b.do(ctx, "wait_block", id, params, &result)
	return result, err
}

func (b *rustBackend) Probe(ctx context.Context) error { return b.do(ctx, "probe", "", nil, nil) }

func (b *rustBackend) ValidateSharedCandidate(ctx context.Context, explicit bool) error {
	return b.do(ctx, "validate", "", map[string]any{"explicit": explicit}, nil)
}

func (b *rustBackend) LaunchArtifact(ctx context.Context) (artifact ptyhost.Artifact, err error) {
	err = b.do(ctx, "launch_artifact", "", nil, &artifact)
	return artifact, err
}

func (b *rustBackend) SharedArtifactReady() (ready bool) {
	b.must(b.do(context.Background(), "artifact_ready", "", nil, &ready))
	return ready
}
