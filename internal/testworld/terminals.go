package testworld

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/victorarias/attn/internal/harness"
	"github.com/victorarias/attn/internal/pty"
	"github.com/victorarias/attn/internal/ptybackend"
	"github.com/victorarias/attn/internal/ptyworker"
)

const (
	terminalPasteStart = "\x1b[200~"
	terminalPasteEnd   = "\x1b[201~"
	terminalComposer   = "❯ "
)

type Terminals struct {
	holds          *outsideHolds
	mu             sync.Mutex
	clock          HostClock
	now            func() time.Time
	terminals      map[harness.TerminalID]*Terminal
	onExit         func(ptybackend.ExitInfo)
	onState        func(harness.TerminalID, pty.Observation)
	onNextSpawn    func(*Terminal)
	refuseNext     error
	modSocket      terminalModSocket
	nextClaudeLate bool
	served         bool
	namesNoRuns    bool
	daemonPID      int
}

type TerminalInput struct {
	Data string
	At   time.Time
}

type Terminal struct {
	owner     *Terminals
	Options   ptybackend.SpawnOptions
	running   bool
	line      []rune
	pasting   bool
	pasteAt   int
	pasted    []string
	submitted []string
	inputs    []TerminalInput
	screen    []string
	streams   []chan ptybackend.OutputEvent
	onSubmit  func(string)
	onKill    func(syscall.Signal)
	exitHold  string
	stall     *terminalStall
	removal   string
	gone      bool
	mod       *terminalMod

	lastSignal *pty.Observation
}

type terminalStall struct {
	alive bool
	err   error
	hold  string
}

func NewTerminals(t testing.TB) *Terminals {
	b := &Terminals{holds: newOutsideHolds(t), now: time.Now, terminals: map[harness.TerminalID]*Terminal{}, modSocket: terminalModSocket{reopened: make(chan struct{})}}
	t.Cleanup(func() {
		b.mu.Lock()
		defer b.mu.Unlock()
		for _, term := range b.terminals {
			term.unloadModLocked()
		}
	})
	return b
}

// StampWith has the terminals date what they report by now. They date it by real time otherwise, as a PTY host does.
func (b *Terminals) StampWith(now func() time.Time) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.now = now
}

// NameNoRuns has the PTY host these terminals serve leave the run out of every event, as attn-pty-host did through
// v0.18.0.
func (b *Terminals) NameNoRuns() {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.namesNoRuns = true
}

func (b *Terminals) nameRun(evt *ptyworker.EventEnvelope, lifecycleID string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if !b.namesNoRuns {
		evt.LifecycleID = lifecycleID
	}
}

func (b *Terminals) stamp() time.Time {
	b.mu.Lock()
	now := b.now
	b.mu.Unlock()
	return now()
}

// HostClock is the stepped clock of a daemon these terminals serve as its PTY host. The terminals hold it while the
// daemon has yet to apply what they sent it, so a test that awaits the daemon idle waits for that too.
type HostClock interface {
	Hold(name string) (release func())
	HoldUntilReceipt(name string, pid int, tag string) (release func())
	HoldBetweenReceipts(name string, pid int, from, until string) (stop func())
}

func holdOn(clock HostClock, name string) (release func()) {
	if clock == nil {
		return func() {}
	}
	return clock.Hold(name)
}

func (b *Terminals) Terminal(id string) *Terminal {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.terminals[harness.TerminalID(id)]
}

func (b *Terminals) OnNextSpawn(fn func(*Terminal)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onNextSpawn = fn
}

func (b *Terminals) RefuseNextSpawn(err error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.refuseNext = err
}

func (b *Terminals) Spawn(_ context.Context, opts ptybackend.SpawnOptions) error {
	if strings.HasPrefix(string(opts.ID), "codex-server-") {
		return errors.New("fake terminals cannot run Codex's app server, which every Codex session runs on: test Codex in newWorld")
	}
	b.mu.Lock()
	if refused := b.refuseNext; refused != nil {
		b.refuseNext = nil
		b.mu.Unlock()
		return refused
	}
	if existing := b.terminals[opts.ID]; existing != nil && existing.running {
		b.mu.Unlock()
		return fmt.Errorf("session %s already running", opts.ID)
	}
	term := &Terminal{owner: b, Options: opts, running: true, screen: []string{terminalComposer}}
	b.terminals[opts.ID] = term
	if b.nextClaudeLate && launchedWithClaudeMod(opts) {
		b.nextClaudeLate = false
	} else {
		b.loadModLocked(term)
	}
	notify := b.onNextSpawn
	b.onNextSpawn = nil
	b.mu.Unlock()
	if notify != nil {
		notify(term)
	}
	return nil
}

// lose ends the terminal id as the death of its PTY host does: nobody reports its exit.
func (b *Terminals) lose(id harness.TerminalID) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if term := b.terminals[id]; term != nil && term.running {
		term.running = false
		term.unloadModLocked()
	}
}

func (b *Terminals) lookup(id harness.TerminalID) (*Terminal, error) {
	term := b.terminals[id]
	if term == nil {
		return nil, fmt.Errorf("%w: %s", pty.ErrSessionNotFound, id)
	}
	if term.gone {
		return nil, fmt.Errorf("the worker of %s no longer answers", id)
	}
	return term, nil
}

func (b *Terminals) Attach(_ context.Context, id harness.TerminalID, _ string, _ ...ptybackend.AttachOptions) (ptybackend.AttachInfo, ptybackend.Stream, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term, err := b.lookup(id)
	if err != nil {
		return ptybackend.AttachInfo{}, nil, err
	}
	events := make(chan ptybackend.OutputEvent, 256)
	term.streams = append(term.streams, events)
	return ptybackend.AttachInfo{Cols: term.Options.Cols, Rows: term.Options.Rows, Running: term.running},
		&terminalStream{owner: b, term: term, events: events}, nil
}

func (b *Terminals) PlaceInput(ctx context.Context, id harness.TerminalID, data []byte, _ time.Duration) error {
	return b.Input(ctx, id, data)
}

func (b *Terminals) Input(_ context.Context, id harness.TerminalID, data []byte) error {
	b.mu.Lock()
	term, err := b.lookup(id)
	if err != nil || !term.running {
		b.mu.Unlock()
		if err == nil {
			err = fmt.Errorf("session %s has exited", id)
		}
		return err
	}
	term.inputs = append(term.inputs, TerminalInput{Data: string(data), At: time.Now()})
	submitted := term.consume(string(data))
	notify, clock := term.onSubmit, b.clock
	b.mu.Unlock()
	if notify != nil {
		for _, prompt := range submitted {
			taken := holdOn(clock, "terminal "+string(id)+" taking the prompt "+strconv.Quote(prompt))
			go func() {
				defer taken()
				notify(prompt)
			}()
		}
	}
	return nil
}

func (t *Terminal) consume(input string) []string {
	var submitted []string
	for len(input) > 0 {
		switch {
		case strings.HasPrefix(input, terminalPasteStart):
			t.pasting = true
			t.pasteAt = len(t.line)
			input = input[len(terminalPasteStart):]
		case strings.HasPrefix(input, terminalPasteEnd):
			t.pasting = false
			t.pasted = append(t.pasted, string(t.line[t.pasteAt:]))
			input = input[len(terminalPasteEnd):]
		case input[0] == '\r' || input[0] == '\n':
			if t.pasting {
				t.line = append(t.line, '\n')
			} else if prompt := string(t.line); strings.TrimSpace(prompt) != "" {
				t.line = nil
				t.submitted = append(t.submitted, prompt)
				submitted = append(submitted, prompt)
				t.paintLocked(terminalComposer + prompt)
			}
			input = input[1:]
		default:
			r := []rune(input)[0]
			t.line = append(t.line, r)
			t.emitLocked(string(r))
			input = input[len(string(r)):]
		}
	}
	return submitted
}

func (b *Terminals) Resize(_ context.Context, id harness.TerminalID, cols, rows, _, _ uint16) (ptybackend.ResizeResult, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term, err := b.lookup(id)
	if err != nil {
		return ptybackend.ResizeResult{}, err
	}
	changed := term.Options.Cols != cols || term.Options.Rows != rows
	term.Options.Cols, term.Options.Rows = cols, rows
	return ptybackend.ResizeResult{Changed: changed}, nil
}

func (b *Terminals) SetTheme(context.Context, harness.TerminalID, pty.TerminalTheme) error {
	return nil
}

func (b *Terminals) Kill(_ context.Context, id harness.TerminalID, sig syscall.Signal) error {
	b.mu.Lock()
	term, err := b.lookup(id)
	var notify func(syscall.Signal)
	if term != nil {
		notify = term.onKill
	}
	b.mu.Unlock()
	if err != nil {
		return err
	}
	if notify != nil {
		notify(sig)
	} else {
		term.Exit(128 + int(sig))
	}
	return nil
}

func (b *Terminals) Remove(_ context.Context, id harness.TerminalID) error {
	b.mu.Lock()
	return b.removeLocked(id, b.terminals[id])
}

func (b *Terminals) RemoveRuntime(_ context.Context, id harness.TerminalID, lifecycleID string) error {
	b.mu.Lock()
	term := b.terminals[id]
	if term != nil && term.Options.LifecycleID != lifecycleID {
		term = nil
	}
	return b.removeLocked(id, term)
}

func (b *Terminals) removeLocked(id harness.TerminalID, term *Terminal) error {
	if term == nil {
		b.mu.Unlock()
		return nil
	}
	for _, events := range term.streams {
		close(events)
	}
	term.streams = nil
	term.running = false
	term.unloadModLocked()
	hold := term.removal
	if hold == "" {
		delete(b.terminals, id)
		b.mu.Unlock()
		return nil
	}
	term.removal, term.gone = "", true
	b.mu.Unlock()
	b.holds.hold(hold)
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.terminals[id] == term {
		delete(b.terminals, id)
	}
	return nil
}

func (b *Terminals) RuntimeLifecycle(id harness.TerminalID) (string, bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term := b.terminals[id]
	if term == nil {
		return "", false
	}
	return term.Options.LifecycleID, true
}

func (b *Terminals) TerminalIDs(context.Context) []harness.TerminalID {
	b.mu.Lock()
	defer b.mu.Unlock()
	ids := make([]harness.TerminalID, 0, len(b.terminals))
	for id, term := range b.terminals {
		if term.running && term.stall == nil {
			ids = append(ids, id)
		}
	}
	return ids
}

func (b *Terminals) Recover(ctx context.Context) (ptybackend.RecoveryReport, error) {
	b.mu.Lock()
	var report ptybackend.RecoveryReport
	replay := make(map[harness.TerminalID]pty.Observation)
	for _, term := range b.terminals {
		if term.stall != nil {
			report.Missing++
		} else if term.running && term.lastSignal != nil {
			replay[term.Options.ID] = *term.lastSignal
		}
	}
	notify := b.onState
	b.mu.Unlock()
	if notify != nil {
		for id, signal := range replay {
			notify(id, pty.Observation{Source: pty.SourceWorkerInfo, Claim: "working", Detail: "watch subscribe replay", At: b.stamp()})
			notify(id, signal)
		}
	}
	if report.Missing > 0 {
		<-ctx.Done()
	}
	return report, nil
}

func (b *Terminals) stalled(id harness.TerminalID) bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	term := b.terminals[id]
	return term != nil && term.stall != nil
}

func (b *Terminals) SessionLikelyAlive(_ context.Context, id harness.TerminalID) (bool, error) {
	b.mu.Lock()
	term := b.terminals[id]
	if term == nil || term.stall == nil {
		b.mu.Unlock()
		return false, nil
	}
	stall := term.stall
	hold := stall.hold
	stall.hold = ""
	b.mu.Unlock()
	if hold != "" {
		b.holds.arrive(hold, func() {
			b.mu.Lock()
			defer b.mu.Unlock()
			if term.stall == stall {
				term.stall = nil
			}
		})
	}
	return stall.alive, stall.err
}

func (b *Terminals) Shutdown(context.Context) error { return nil }

func (b *Terminals) SetExitHandler(fn func(ptybackend.ExitInfo)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onExit = fn
}

func (b *Terminals) SetStateHandler(fn func(harness.TerminalID, pty.Observation)) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.onState = fn
}

func (b *Terminals) SessionInfo(_ context.Context, id harness.TerminalID) (ptybackend.SessionInfo, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term, err := b.lookup(id)
	if err != nil {
		return ptybackend.SessionInfo{}, err
	}
	info := ptybackend.SessionInfo{
		SessionID: string(id), Agent: term.Options.Agent, CWD: term.Options.CWD,
		Running: term.running, Cols: term.Options.Cols, Rows: term.Options.Rows,
	}
	if term.lastSignal != nil {
		info.LastSignal, info.HasLastSignal = *term.lastSignal, true
	}
	return info, nil
}

func (b *Terminals) ScreenSnapshot(_ context.Context, id harness.TerminalID) (pty.ScreenSnapshotInfo, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term, err := b.lookup(id)
	if err != nil {
		return pty.ScreenSnapshotInfo{}, err
	}
	text := strings.Join(term.screen, "\n") + string(term.line)
	return pty.ScreenSnapshotInfo{
		Cols: term.Options.Cols, Rows: term.Options.Rows, Running: term.running,
		Screen: &pty.ViewportSnapshot{Text: text, HasText: true, Cols: term.Options.Cols, Rows: term.Options.Rows},
	}, nil
}

func (b *Terminals) ReadText(_ context.Context, id harness.TerminalID, _ string, _ int) (pty.ReadTextInfo, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	term, err := b.lookup(id)
	if err != nil {
		return pty.ReadTextInfo{}, err
	}
	return pty.ReadTextInfo{Text: strings.Join(term.screen, "\n") + string(term.line)}, nil
}

func (b *Terminals) WaitBlock(context.Context, harness.TerminalID, pty.WaitBlockParams) (pty.WaitBlockResult, error) {
	return pty.WaitBlockResult{}, errors.New("in-memory terminals record no command blocks")
}

func (t *Terminal) PaintScreen(text string) {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	t.screen = []string{text}
	t.emitLocked("\x1b[2J\x1b[H" + text)
}

func (t *Terminal) OnKill(fn func(syscall.Signal)) {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	t.onKill = fn
}

func (t *Terminal) OnSubmit(fn func(prompt string)) {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	t.onSubmit = fn
}

func (t *Terminal) Stall(alive bool, probeErr error) *Pause {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	hold, pause := t.owner.holds.arm("terminal " + string(t.Options.ID) + " stall")
	t.stall = &terminalStall{alive: alive, err: probeErr, hold: hold}
	return pause
}

func (t *Terminal) HoldRemoval() *Pause {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	hold, pause := t.owner.holds.arm("terminal " + string(t.Options.ID) + " removal")
	t.removal = hold
	return pause
}

func (t *Terminal) Submitted() []string {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	return append([]string(nil), t.submitted...)
}

func (t *Terminal) Inputs() []TerminalInput {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	return append([]TerminalInput(nil), t.inputs...)
}

func (t *Terminal) Pasted() []string {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	return append([]string(nil), t.pasted...)
}

func (t *Terminal) paintLocked(text string) {
	t.screen = append(t.screen, text, terminalComposer)
	t.emitLocked("\r\n" + text + "\r\n" + terminalComposer)
}

func (t *Terminal) emitLocked(text string) {
	for _, events := range t.streams {
		select {
		case events <- ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindOutput, Data: []byte(text)}:
		default:
		}
	}
}

func (t *Terminal) Heartbeat(claim, detail string) {
	t.observe(pty.SourceHeartbeat, claim, detail)
}

func (t *Terminal) HeartbeatReadAt(claim, detail string, readAt time.Time) {
	t.report(pty.Observation{Source: pty.SourceHeartbeat, Claim: claim, Detail: detail, At: readAt})
}

func (t *Terminal) ProgramStatusReadAt(claim string, readAt time.Time) {
	t.report(pty.Observation{Source: pty.SourceProgramStatus, Claim: claim, At: readAt})
}

func (t *Terminal) ProgramStatus(claim string) {
	t.observe(pty.SourceProgramStatus, claim, "")
}

func (t *Terminal) WorkerReportsItsProcessRunning() {
	t.observe(pty.SourceWorkerInfo, "working", "watch subscribe replay")
}

func (t *Terminal) observe(source pty.Source, claim, detail string) {
	t.report(pty.Observation{Source: source, Claim: claim, Detail: detail, At: t.owner.stamp()})
}

func (t *Terminal) report(signal pty.Observation) {
	t.owner.mu.Lock()
	t.lastSignal = &signal
	report := t.owner.onState
	t.owner.mu.Unlock()
	if report != nil {
		report(t.Options.ID, signal)
	}
}

func (t *Terminal) HoldExitDelivery() *Pause {
	t.owner.mu.Lock()
	defer t.owner.mu.Unlock()
	hold, pause := t.owner.holds.arm("terminal " + string(t.Options.ID) + " exit delivery")
	t.exitHold = hold
	return pause
}

func (t *Terminal) Exit(code int) {
	t.exit(code, "")
}

func (t *Terminal) ExitBySignal(sig syscall.Signal) {
	t.exit(-1, sig.String())
}

func (t *Terminal) exit(code int, signal string) {
	t.owner.mu.Lock()
	if !t.running {
		t.owner.mu.Unlock()
		return
	}
	t.running = false
	t.unloadModLocked()
	report := t.owner.onExit
	hold := t.exitHold
	info := ptybackend.ExitInfo{ID: t.Options.ID, ExitCode: code, Signal: signal, LifecycleID: t.Options.LifecycleID}
	for _, events := range t.streams {
		select {
		case events <- ptybackend.OutputEvent{Kind: ptybackend.OutputEventKindExit}:
		default:
		}
	}
	t.owner.mu.Unlock()
	if report != nil {
		if hold != "" {
			t.owner.holds.arrive(hold, func() { report(info) })
		} else {
			report(info)
		}
	}
}

type terminalStream struct {
	owner  *Terminals
	term   *Terminal
	events chan ptybackend.OutputEvent
	once   sync.Once
}

func (s *terminalStream) Events() <-chan ptybackend.OutputEvent { return s.events }

func (s *terminalStream) Close() error {
	s.once.Do(func() {
		s.owner.mu.Lock()
		defer s.owner.mu.Unlock()
		for i, events := range s.term.streams {
			if events == s.events {
				s.term.streams = append(s.term.streams[:i], s.term.streams[i+1:]...)
				close(events)
				return
			}
		}
	})
	return nil
}
