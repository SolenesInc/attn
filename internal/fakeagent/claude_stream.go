package fakeagent

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strconv"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/victorarias/attn/internal/sdkparity"
)

// ClaudeExitObserverName is the name a stand-in claude runs itself under to record its own death: the observer
// holds the read end of a pipe only the stand-in writes, and appends death to the stand-in's wire.jsonl when the
// pipe closes without the stand-in saying it exited.
const ClaudeExitObserverName = "claude-exit-observer"

const exitedNote = "exited"

// ClaudeCLI is a stand-in for claude in process: every Start plays the next process of a recording (PlayClaude) or
// runs a CLI script (ScriptClaude) behind pipes made in the caller's synctest bubble. Start it only inside a bubble:
// the player sleeps settleStep on the bubble's clock before each run of output lines.
type ClaudeCLI struct {
	program func(proc int) cliProgram
	mu      sync.Mutex
	procs   []*claudeProcess
}

func (c *ClaudeCLI) Start(argv, env []string, dir string) (sdkparity.Process, error) {
	if len(argv) == 0 {
		return nil, errors.New("fake claude: Start needs argv[0]")
	}
	c.mu.Lock()
	n := len(c.procs)
	proc := newClaudeProcess(sdkparity.ProcessSpawn{Argv: argv, Env: env, Cwd: dir})
	c.procs = append(c.procs, proc)
	c.mu.Unlock()
	go proc.run(c.program(n))
	return proc, nil
}

// Recording is what every process started so far saw and did, with each env as its delta against base.
func (c *ClaudeCLI) Recording(base []string) sdkparity.Recording {
	c.mu.Lock()
	procs := append([]*claudeProcess(nil), c.procs...)
	c.mu.Unlock()
	var rec sdkparity.Recording
	var spawns []sdkparity.ProcessSpawn
	var wires [][]sdkparity.WireEvent
	for _, proc := range procs {
		proc.mu.Lock()
		spawns = append(spawns, proc.spawn)
		wires = append(wires, append([]sdkparity.WireEvent(nil), proc.events...))
		proc.mu.Unlock()
		rec.Spawns = append(rec.Spawns, sdkparity.Spawn{Argv: proc.spawn.Argv[1:], Env: sdkparity.EnvDelta(base, proc.spawn.Env), Cwd: proc.spawn.Cwd})
	}
	rec.Wire = sdkparity.MergeWire(spawns, wires)
	return rec
}

// cliProgram is what a stand-in does with its process until it ends.
type cliProgram func(p *cliProcess) cliEnd

// cliEnd is how a stand-in's program ended: a code, a signal it died of, or killed with nothing more to record.
type cliEnd struct {
	code   int
	signal syscall.Signal
	killed bool
}

// cliEvent is what reaches a stand-in: a stdin line, the end of stdin, or a signal. Each is recorded when it reaches
// the process, not when the program takes it: in process at the caller's write, close or signal, as the executable
// when its reader or signal handler gets it, and a signal after the stdin end the caller sent before it.
type cliEvent struct {
	line   []byte
	eof    bool
	signal syscall.Signal
}

// cliProcess is a stand-in's side of its process, the same in process and as the executable.
type cliProcess struct {
	start   time.Time
	record  func(sdkparity.WireEvent)
	stdout  io.Writer
	stderr  io.Writer
	lines   chan cliEvent
	signals chan syscall.Signal
	killed  chan struct{}
	queue   []cliEvent
	eof     bool
	bubble  bool
	gate    io.Reader
	// exiting stops the record of the stdin end and signals that reach the process from then on.
	exiting func()
	last    bool
}

// lastWrite marks the next write as the program's last before it exits: a stdin end or signal the caller sends in
// answer to that write reaches a CLI that has already exited, so it is not recorded, however soon it comes. A stdin
// line still is, since the reference wrote none there.
func (p *cliProcess) lastWrite() { p.last = true }

func (p *cliProcess) beforeWrite() {
	if p.last {
		p.last = false
		p.exiting()
	}
}

// next is the next stdin line, stdin end or signal; after stdin ends only signals come. It returns false once the
// process is killed.
func (p *cliProcess) next() (cliEvent, bool) {
	if len(p.queue) > 0 {
		ev := p.queue[0]
		p.queue = p.queue[1:]
		return ev, true
	}
	lines := p.lines
	if p.eof {
		lines = nil
	}
	select {
	case ev := <-lines:
		p.eof = p.eof || ev.eof
		return ev, true
	case sig := <-p.signals:
		return cliEvent{signal: sig}, true
	case <-p.killed:
		return cliEvent{}, false
	}
}

// sleepUntil waits until offset milliseconds after the process started, keeping what arrives meanwhile for next.
func (p *cliProcess) sleepUntil(offset float64) bool {
	return p.sleep(time.Until(p.start.Add(time.Duration(offset * float64(time.Millisecond)))))
}

// sleep waits for wait, keeping what arrives meanwhile for next. It returns false once the process is killed.
func (p *cliProcess) sleep(wait time.Duration) bool {
	if wait <= 0 {
		return true
	}
	timer := time.NewTimer(wait)
	defer timer.Stop()
	for {
		lines := p.lines
		if p.eof {
			lines = nil
		}
		select {
		case <-timer.C:
			return true
		case ev := <-lines:
			p.eof = p.eof || ev.eof
			p.queue = append(p.queue, ev)
		case sig := <-p.signals:
			p.queue = append(p.queue, cliEvent{signal: sig})
		case <-p.killed:
			return false
		}
	}
}

// settleStep is the least the bubble's clock can move. The clock moves only once every goroutine in the bubble is
// durably blocked, so after sleeping settleStep the player sees every line the caller wrote without waiting on its
// output. The player cannot call synctest.Wait for this, as Go refuses a second Wait beside the caller's with "wait
// already in progress". So the player answers settleStep of bubble time late: a caller's synctest.Wait returns while
// it sleeps, and the caller sees a run's first line once it reads stdout or sleeps past settleStep before waiting.
const settleStep = time.Nanosecond

// early reports, in process, whether a stdin line or stdin's end is already waiting once everything else in the
// bubble has settled: the caller wrote it before reading the output the reference read first.
func (p *cliProcess) early() bool {
	if !p.bubble {
		return false
	}
	time.Sleep(settleStep)
	for _, ev := range p.queue {
		if ev.signal == 0 {
			return true
		}
	}
	if p.eof {
		return false
	}
	select {
	case ev := <-p.lines:
		p.eof = p.eof || ev.eof
		p.queue = append(p.queue, ev)
		return true
	default:
		return false
	}
}

func (p *cliProcess) write(e sdkparity.WireEvent) error {
	if p.gate != nil {
		if _, err := io.ReadFull(p.gate, make([]byte, 1)); err != nil {
			return err
		}
	}
	text := []byte(nil)
	switch {
	case e.Line != nil:
		text = e.Line
	case e.Raw != nil:
		text = []byte(*e.Raw)
	}
	p.record(sdkparity.WireEvent{Dir: sdkparity.DirOut, Line: e.Line, Raw: e.Raw, Unterminated: e.Unterminated})
	p.beforeWrite()
	if !e.Unterminated {
		text = append(append([]byte(nil), text...), '\n')
	}
	_, err := p.stdout.Write(text)
	return err
}

func (p *cliProcess) writeStderr(text string) error {
	p.record(sdkparity.StderrEvent([]byte(text)))
	_, err := io.WriteString(p.stderr, text+"\n")
	return err
}

// PlayerVoice starts each line a stand-in writes to stderr about itself, apart from the CLI's stderr it plays.
const PlayerVoice = "fake claude: "

func (p *cliProcess) say(format string, args ...any) {
	fmt.Fprintf(p.stderr, PlayerVoice+format+"\n", args...)
}

func readStdin(stdin io.Reader, record func(sdkparity.WireEvent), lines chan<- cliEvent, done <-chan struct{}) {
	send := func(ev cliEvent) bool {
		select {
		case lines <- ev:
			return true
		case <-done:
			return false
		}
	}
	reader := bufio.NewReaderSize(stdin, 1<<20)
	for {
		line, err := reader.ReadBytes('\n')
		if len(line) > 0 {
			if line[len(line)-1] == '\n' {
				line = line[:len(line)-1]
			}
			record(sdkparity.LineEvent(sdkparity.DirIn, line))
			if !send(cliEvent{line: line}) {
				return
			}
		}
		if err != nil {
			select {
			case <-done:
				return
			default:
			}
			record(sdkparity.WireEvent{Dir: sdkparity.DirStdinEnd})
			send(cliEvent{eof: true})
			return
		}
	}
}

// claudeProcess is one in-process stand-in: its pipes, its record and its end.
type claudeProcess struct {
	spawn                 sdkparity.ProcessSpawn
	start                 time.Time
	stdin, stdout, stderr *pipe
	signals               chan syscall.Signal
	killed                chan struct{}
	done                  chan struct{}
	mu                    sync.Mutex
	events                []sdkparity.WireEvent
	partial               []byte
	stdinClosed           bool
	exiting               bool
	dying                 bool
	ended                 bool
	exit                  sdkparity.ProcessExit
}

// pendingSignals is a tripwire: the SDK sends a process at most two signals before SIGKILL (abort's double
// SIGTERM, F8), so a full queue means a caller that signals in a loop.
const pendingSignals = 16

func newClaudeProcess(spawn sdkparity.ProcessSpawn) *claudeProcess {
	start := time.Now()
	spawn.StartUS = start.UnixMicro()
	return &claudeProcess{
		spawn: spawn, start: start,
		stdin: newPipe(), stdout: newPipe(), stderr: newPipe(),
		signals: make(chan syscall.Signal, pendingSignals),
		killed:  make(chan struct{}), done: make(chan struct{}),
	}
}

func (c *claudeProcess) record(e sdkparity.WireEvent) {
	c.mu.Lock()
	defer c.mu.Unlock()
	e.T = sdkparity.SinceStart(c.start, time.Now())
	c.events = append(c.events, e)
}

func (c *claudeProcess) run(program cliProgram) {
	p := &cliProcess{
		start: c.start, record: c.record, stdout: pipeWriter{c.stdout}, stderr: pipeWriter{c.stderr},
		lines: make(chan cliEvent), signals: c.signals, killed: c.killed, bubble: true,
		exiting: func() {
			c.mu.Lock()
			c.exiting = true
			c.mu.Unlock()
		},
	}
	stopReading := make(chan struct{})
	reading := make(chan struct{})
	go func() {
		defer close(reading)
		readStdin(pipeReader{c.stdin}, func(sdkparity.WireEvent) {}, p.lines, stopReading)
	}()
	end := program(p)
	c.mu.Lock()
	switch {
	case end.killed:
		c.exit = sdkparity.ProcessExit{Signal: sdkparity.SignalName(syscall.SIGKILL)}
	case end.signal != 0:
		c.exit = sdkparity.ProcessExit{Signal: sdkparity.SignalName(end.signal)}
	default:
		code := end.code
		c.exit = sdkparity.ProcessExit{Code: &code}
	}
	c.ended = true
	c.mu.Unlock()
	close(stopReading)
	c.stdin.closeRead()
	<-reading
	if !end.killed {
		c.record(sdkparity.WireEvent{Dir: sdkparity.DirExit, Code: c.exit.Code, Signal: c.exit.Signal})
	}
	c.stdout.closeWrite()
	c.stderr.closeWrite()
	close(c.done)
}

func (c *claudeProcess) Stdin() io.WriteCloser { return stdinWriter{c} }
func (c *claudeProcess) Stdout() io.ReadCloser { return pipeReader{c.stdout} }
func (c *claudeProcess) Stderr() io.ReadCloser { return pipeReader{c.stderr} }
func (c *claudeProcess) Wait() sdkparity.ProcessExit {
	<-c.done
	return c.exit
}

// Signal records the signal as the process receiving it; SIGKILL ends the process at once and records its death.
func (c *claudeProcess) Signal(sig syscall.Signal) error {
	c.mu.Lock()
	gone, exiting := c.ended || c.dying, c.exiting
	c.dying = c.dying || sig == syscall.SIGKILL
	c.mu.Unlock()
	if gone {
		return os.ErrProcessDone
	}
	if exiting && sig != syscall.SIGKILL {
		return nil
	}
	if sig == syscall.SIGKILL {
		c.record(sdkparity.WireEvent{Dir: sdkparity.DirDeath})
		close(c.killed)
		return nil
	}
	c.record(sdkparity.WireEvent{Dir: sdkparity.DirSignal, Signal: sdkparity.SignalName(sig)})
	select {
	case c.signals <- sig:
		return nil
	default:
		return fmt.Errorf("fake claude: %d signals wait unhandled", pendingSignals)
	}
}

// stdinWriter records each stdin line and the end of stdin as the caller writes them, as the tap records what passes
// through it, so a caller's close comes before a signal it sends next.
type stdinWriter struct{ c *claudeProcess }

func (w stdinWriter) Write(b []byte) (int, error) {
	w.c.mu.Lock()
	if w.c.ended || w.c.dying {
		w.c.mu.Unlock()
		return 0, syscall.EPIPE
	}
	w.c.partial = append(w.c.partial, b...)
	var lines [][]byte
	for {
		i := bytes.IndexByte(w.c.partial, '\n')
		if i < 0 {
			break
		}
		lines = append(lines, append([]byte(nil), w.c.partial[:i]...))
		w.c.partial = w.c.partial[i+1:]
	}
	w.c.mu.Unlock()
	for _, line := range lines {
		w.c.record(sdkparity.LineEvent(sdkparity.DirIn, line))
	}
	return w.c.stdin.write(b)
}

func (w stdinWriter) Close() error {
	w.c.mu.Lock()
	closed, exiting, partial := w.c.stdinClosed || w.c.ended || w.c.dying, w.c.exiting, w.c.partial
	w.c.stdinClosed, w.c.partial = true, nil
	w.c.mu.Unlock()
	if closed {
		w.c.stdin.closeWrite()
		return nil
	}
	if len(partial) > 0 {
		w.c.record(sdkparity.LineEvent(sdkparity.DirIn, partial))
	}
	if !exiting {
		w.c.record(sdkparity.WireEvent{Dir: sdkparity.DirStdinEnd})
	}
	w.c.stdin.closeWrite()
	return nil
}

// pipeCapacity is a Linux pipe's: 16 pages, 65,536 bytes (pipe(7)), so a writer blocks where the real CLI's would.
const pipeCapacity = 64 << 10

type pipe struct {
	mu                   sync.Mutex
	cond                 *sync.Cond
	buf                  []byte
	readClosed, wrClosed bool
}

func newPipe() *pipe {
	p := &pipe{}
	p.cond = sync.NewCond(&p.mu)
	return p
}

func (p *pipe) write(b []byte) (int, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	n := 0
	for n < len(b) {
		switch {
		case p.readClosed:
			return n, syscall.EPIPE
		case p.wrClosed:
			return n, io.ErrClosedPipe
		case len(p.buf) == pipeCapacity:
			p.cond.Wait()
			continue
		}
		k := min(len(b)-n, pipeCapacity-len(p.buf))
		p.buf = append(p.buf, b[n:n+k]...)
		n += k
		p.cond.Broadcast()
	}
	return n, nil
}

func (p *pipe) read(b []byte) (int, error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	for len(p.buf) == 0 && !p.wrClosed && !p.readClosed {
		p.cond.Wait()
	}
	if p.readClosed {
		return 0, io.ErrClosedPipe
	}
	if len(p.buf) == 0 {
		return 0, io.EOF
	}
	n := copy(b, p.buf)
	p.buf = p.buf[n:]
	p.cond.Broadcast()
	return n, nil
}

func (p *pipe) closeWrite() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.wrClosed = true
	p.cond.Broadcast()
}

func (p *pipe) closeRead() {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.readClosed = true
	p.buf = nil
	p.cond.Broadcast()
}

type pipeWriter struct{ p *pipe }

func (w pipeWriter) Write(b []byte) (int, error) { return w.p.write(b) }
func (w pipeWriter) Close() error                { w.p.closeWrite(); return nil }

type pipeReader struct{ p *pipe }

func (r pipeReader) Read(b []byte) (int, error) { return r.p.read(b) }
func (r pipeReader) Close() error               { r.p.closeRead(); return nil }

// ClaudeStream is fakeagent.json's claude_stream: the scenario file a stream-json claude runs, the recording folder
// it plays when one is named, and the folder its process logs go to. Gate, when set, names a FIFO the stand-in reads
// one byte from before each stdout line, so a test lets the CLI's output out one line at a time.
type ClaudeStream struct {
	Scenario  string `json:"scenario"`
	Recording string `json:"recording,omitempty"`
	Out       string `json:"out"`
	Gate      string `json:"gate,omitempty"`
}

// WriteClaudeStream writes fakeagent.json into bin for a claude linked there that runs only as a stand-in.
func WriteClaudeStream(bin string, s ClaudeStream) error {
	data, err := json.MarshalIndent(config{Harnesses: []Harness{Claude}, ClaudeStream: &s}, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(bin, configName), append(data, '\n'), 0o644)
}

// runClaudeStream is claude started with stream-json input and no --print, as the SDK starts it: the player when the
// config names a recording, the scripted CLI when the scenario has a cli script.
func runClaudeStream(cfg config) int {
	start := time.Now()
	stream := *cfg.ClaudeStream
	log, err := sdkparity.ClaimProcessLog(stream.Out, start)
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 2
	}
	cwd, _ := os.Getwd()
	if err := log.Spawned(sdkparity.ProcessSpawn{Argv: os.Args, Env: os.Environ(), Cwd: cwd}); err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 2
	}
	program, err := streamProgram(stream, log.Index)
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 2
	}
	observer, err := startExitObserver(log)
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 2
	}
	stderrLog, err := os.Create(filepath.Join(log.Dir, "stderr.log"))
	if err != nil {
		fmt.Fprintln(os.Stderr, "fake claude:", err)
		return 2
	}
	signal.Ignore(syscall.SIGPIPE)
	var exiting atomic.Bool
	p := &cliProcess{
		start: start, record: log.Record, stdout: os.Stdout, stderr: io.MultiWriter(os.Stderr, stderrLog),
		lines: make(chan cliEvent), signals: make(chan syscall.Signal, pendingSignals), killed: make(chan struct{}),
		exiting: func() { exiting.Store(true) },
	}
	if stream.Gate != "" {
		gate, err := os.Open(stream.Gate)
		if err != nil {
			fmt.Fprintln(os.Stderr, "fake claude:", err)
			return 2
		}
		defer gate.Close()
		p.gate = gate
	}
	go readStdin(os.Stdin, func(e sdkparity.WireEvent) {
		if e.Dir != sdkparity.DirStdinEnd || !exiting.Load() {
			log.Record(e)
		}
	}, p.lines, nil)
	received := make(chan os.Signal, pendingSignals)
	signal.Notify(received, syscall.SIGTERM, syscall.SIGINT, syscall.SIGHUP)
	go func() {
		for sig := range received {
			if !exiting.Load() {
				log.RecordSignal(os.Stdin, sig.(syscall.Signal))
			}
			p.signals <- sig.(syscall.Signal)
		}
	}()
	end := program(p)
	exit := sdkparity.WireEvent{Dir: sdkparity.DirExit}
	if end.signal != 0 {
		exit.Signal = sdkparity.SignalName(end.signal)
	} else {
		exit.Code = &end.code
	}
	log.Record(exit)
	_, _ = observer.WriteString(exitedNote)
	observer.Close()
	if end.signal != 0 {
		signal.Reset(end.signal)
		_ = syscall.Kill(os.Getpid(), end.signal)
	}
	return end.code
}

func streamProgram(stream ClaudeStream, proc int) (cliProgram, error) {
	data, err := os.ReadFile(stream.Scenario)
	if err != nil {
		return nil, err
	}
	sc, err := sdkparity.ParseScenario(stream.Scenario, data, sdkparity.Manifest{})
	if err != nil {
		return nil, err
	}
	if stream.Recording != "" {
		rec, err := sdkparity.ReadRecording(os.DirFS(stream.Recording), ".")
		if err != nil {
			return nil, err
		}
		return PlayClaude(sc, rec).program(proc), nil
	}
	if sc.CLI == nil {
		return nil, fmt.Errorf("%s has no cli script and fakeagent.json names no recording to play", stream.Scenario)
	}
	return ScriptClaude(sc).program(proc), nil
}

// startExitObserver starts this executable again as the exit observer, holding the process log's lock so the
// orchestrator waits for the death it records. The returned pipe is the observer's stdin.
func startExitObserver(log *sdkparity.ProcessLog) (*os.File, error) {
	self, err := os.Executable()
	if err != nil {
		return nil, err
	}
	r, w, err := os.Pipe()
	if err != nil {
		return nil, err
	}
	defer r.Close()
	cmd := &exec.Cmd{
		Path:        self,
		Args:        []string{ClaudeExitObserverName, filepath.Join(log.Dir, "wire.jsonl"), strconv.FormatInt(log.StartUS(), 10)},
		Stdin:       r,
		Stderr:      os.Stderr,
		ExtraFiles:  []*os.File{log.Lock},
		SysProcAttr: &syscall.SysProcAttr{Setpgid: true},
	}
	if err := cmd.Start(); err != nil {
		w.Close()
		return nil, err
	}
	go cmd.Wait()
	return w, nil
}

func runExitObserver(args []string) int {
	if len(args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: "+ClaudeExitObserverName+" <wire.jsonl> <start-unix-micro>")
		return 2
	}
	startUS, err := strconv.ParseInt(args[1], 10, 64)
	if err != nil {
		fmt.Fprintln(os.Stderr, ClaudeExitObserverName+":", err)
		return 2
	}
	note, _ := io.ReadAll(os.Stdin)
	if string(note) == exitedNote {
		return 0
	}
	wire, err := os.OpenFile(args[0], os.O_APPEND|os.O_WRONLY, 0)
	if err != nil {
		fmt.Fprintln(os.Stderr, ClaudeExitObserverName+":", err)
		return 1
	}
	defer wire.Close()
	death := sdkparity.WireEvent{Dir: sdkparity.DirDeath, T: sdkparity.SinceStart(time.UnixMicro(startUS), time.Now())}
	encoded, _ := json.Marshal(death)
	if _, err := wire.Write(append(encoded, '\n')); err != nil {
		fmt.Fprintln(os.Stderr, ClaudeExitObserverName+":", err)
		return 1
	}
	return 0
}
